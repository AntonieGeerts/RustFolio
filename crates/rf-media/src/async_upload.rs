//! `wp-admin/async-upload.php` (the plupload / media-new.php upload endpoint) and
//! `wp_ajax_upload_attachment()` (wp-admin/includes/ajax-actions.php).
//!
//! The admin bootstrap (`wp-admin/admin.php`) belongs to rf-admin; it is reached through
//! the [`AsyncUploadBridges::admin_bootstrap`] slot (fallback: `auth_redirect()` +
//! `admin_init`). The legacy `fetch=1|2` responses use `get_media_item()` from rf-admin
//! through [`AsyncUploadBridges::get_media_item`] (fallback: empty output).

use crate::php;
use crate::upload::{FileUpload, UploadOverrides, media_handle_upload};
use rf_auth::DieArgs;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, RfError, RfResult, Response, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_l10n::{__, _x};
use std::sync::Arc;

/// Slots for the parts of async-upload.php owned by rf-admin.
#[derive(Default, Clone)]
pub struct AsyncUploadBridges {
    /// `require wp-admin/admin.php` (authentication, `admin_init`, ...). `Err` halts.
    pub admin_bootstrap: Option<Arc<dyn Fn(&Ctx) -> RfResult<()> + Send + Sync>>,
    /// `get_media_item( $id, $args )` for `fetch=1` / `fetch=2`.
    pub get_media_item: Option<Arc<dyn Fn(&Ctx, u64, &Value) -> String + Send + Sync>>,
}

/// `wp_get_admin_notice( $message, $args )` (rf-formatting's shared implementation).
pub fn wp_get_admin_notice(ctx: &Ctx, message: &str, args: &Value) -> String {
    rf_formatting::notices::wp_get_admin_notice(ctx, message, args)
}

/// `wp_admin_notice( $message, $args )` (rf-formatting's shared implementation).
pub fn wp_admin_notice(ctx: &Ctx, message: &str, args: &Value) {
    rf_formatting::notices::wp_admin_notice(ctx, message, args)
}

fn respond(ctx: &Ctx, r: RfResult<Response>) -> RfResult<Response> {
    let mut resp = match r {
        Ok(r) => r,
        Err(RfError::Halt(r)) => *r,
        Err(e) => return Err(e),
    };
    while ctx.ob_level() > 1 {
        ctx.ob_end_flush();
    }
    let pending = ctx.take_output();
    if !pending.is_empty() {
        let mut body = pending.into_bytes();
        body.extend_from_slice(&resp.body);
        resp.body = body;
    }
    Ok(ctx.finalize(resp))
}

fn die_empty(ctx: &Ctx) -> RfError {
    rf_auth::wp_die(ctx, "", "", DieArgs::default())
}

fn bootstrap(ctx: &Ctx) -> RfResult<()> {
    match ctx.reg::<AsyncUploadBridges>().and_then(|b| b.admin_bootstrap.clone()) {
        Some(f) => f(ctx),
        None => {
            if !rf_auth::request::wp_doing_ajax(ctx) {
                rf_auth::authenticate::auth_redirect(ctx)?;
            }
            do_action(ctx, "admin_init", &[]);
            Ok(())
        }
    }
}

fn upload_name(ctx: &Ctx) -> String {
    ctx.req.file("async-upload").map(|f| f.name.clone()).unwrap_or_default()
}

/// `wp_ajax_upload_attachment()`: echoes the JSON and halts with `wp_die()`.
pub fn wp_ajax_upload_attachment(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "media-form", None, true)?;
    let fail = |ctx: &Ctx, message: String| -> RfError {
        ctx.echo(&rf_core::util::wp_json_encode(&json!({
            "success": false,
            "data": {"message": message, "filename": esc_html(ctx, &upload_name(ctx))},
        })));
        die_empty(ctx)
    };
    if !rf_models::capabilities::current_user_can(ctx, "upload_files", &[]) {
        return Err(fail(ctx, __(ctx, "Sorry, you are not allowed to upload files.", "default")));
    }
    let post_id = match ctx.req.param("post_id") {
        Some(p) => {
            if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(p)]) {
                return Err(fail(ctx, __(ctx, "Sorry, you are not allowed to attach files to this post.", "default")));
            }
            rf_core::php::intval(p).max(0) as u64
        }
        None => 0,
    };
    // _wp_get_allowed_postdata( _wp_translate_postdata( false, $_REQUEST['post_data'] ) ):
    // the attachment-relevant subset (title, excerpt, content, context, theme, ...).
    let mut post_data: Map<String, Value> = Map::new();
    if let Some(Value::Object(pd)) = ctx.req.param_value("post_data").cloned() {
        for (k, v) in pd {
            if !matches!(k.as_str(), "ID" | "post_ID" | "post_type" | "post_status" | "post_author" | "user_ID" | "action" | "_wpnonce") {
                post_data.insert(k, Value::String(rf_formatting::phpfn::stripslashes(&to_php_string(&v))));
            }
        }
    }
    let context = post_data.get("context").map(to_php_string);
    if let Some(c) = context.as_deref()
        && (c == "custom-header" || c == "custom-background")
    {
        let ok = match ctx.req.file("async-upload") {
            Some(f) => {
                let tmp = std::env::temp_dir().join(format!("rf-media-check-{}", php::uniqid("")));
                let _ = std::fs::write(&tmp, &f.data);
                let ft = crate::upload::wp_check_filetype_and_ext(ctx, &tmp.to_string_lossy(), &f.name, None);
                let _ = std::fs::remove_file(&tmp);
                ft.type_.as_deref().is_some_and(|t| t.starts_with("image/"))
            }
            None => false,
        };
        if !ok {
            return Err(fail(ctx, __(ctx, "The uploaded file is not a valid image. Please try again.", "default")));
        }
    }
    let mut file = FileUpload::from_request(ctx, "async-upload").unwrap_or_default();
    let id = match media_handle_upload(ctx, &mut file, post_id, &post_data, &UploadOverrides::no_form_test())? {
        Ok(id) => id,
        Err(e) => return Err(fail(ctx, e.get_error_message().to_string())),
    };
    if let (Some(c), Some(theme)) = (context.as_deref(), post_data.get("theme")) {
        let key = match c {
            "custom-background" => Some("_wp_attachment_is_custom_background"),
            "custom-header" => Some("_wp_attachment_is_custom_header"),
            _ => None,
        };
        if let Some(k) = key {
            rf_models::meta::update_post_meta(ctx, id, k, theme.clone(), &Value::Null)?;
        }
    }
    let Some(att) = crate::js::wp_prepare_attachment_for_js(ctx, id)? else { return Err(die_empty(ctx)) };
    ctx.echo(&rf_core::util::wp_json_encode(&json!({"success": true, "data": att})));
    Err(die_empty(ctx))
}

fn fetch3(ctx: &Ctx, id: u64) -> RfResult<()> {
    let post = rf_models::posts::get_post(ctx, id)?;
    let mut o = String::from("\t\t\t<div class=\"media-item-wrapper\">\n\t\t\t\t<div class=\"attachment-details\">\n\t\t\t\t\t");
    if let Some((u, ..)) = rf_models::attachments::wp_get_attachment_image_src_icon(ctx, id, &rf_models::attachments::ImageSize::Named("thumbnail".into()), true)? {
        o.push_str(&format!("<img class=\"pinkynail\" src=\"{}\" alt=\"\" />", esc_url(ctx, &u)));
    }
    let file = rf_models::attachments::get_attached_file(ctx, id, false)?.unwrap_or_default();
    let file_url = rf_models::attachments::wp_get_attachment_url(ctx, id)?.unwrap_or_default();
    let title = post.as_ref().map(|p| p.post_title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| php::wp_basename(&file, ""));
    o.push_str("\t\t\t\t\t<div class=\"filename new\">\n\t\t\t\t\t\t<span class=\"media-list-title word-wrap-break-word\"><strong>");
    o.push_str(&esc_html(ctx, &rf_formatting::text::wp_html_excerpt(&title, 60, Some("&hellip;"))));
    o.push_str("</strong></span>\n\t\t\t\t\t\t<span class=\"media-list-subtitle word-wrap-break-word\">");
    o.push_str(&esc_html(ctx, &php::wp_basename(&file, "")));
    o.push_str("</span>\n\t\t\t\t\t\t<div class=\"attachment-tools\">\n\t\t\t\t\t\t\t");
    if rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(id)]) {
        o.push_str(&format!(
            "<a class=\"edit-attachment\" href=\"{}\">{}</a>",
            esc_url(ctx, &crate::bridges::get_edit_post_link(ctx, id, "display").unwrap_or_default()),
            _x(ctx, "Edit", "media item", "default")
        ));
    } else {
        o.push_str(&format!("<span class=\"edit-attachment\">{}</span>", _x(ctx, "Success", "media item", "default")));
    }
    o.push_str("\t\t\t\t\t\t\t<span class=\"media-item-copy-container copy-to-clipboard-container edit-attachment\">\n\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-small copy-attachment-url\"\n\t\t\t\t\t\t\t\t\tdata-clipboard-text=\"");
    o.push_str(&esc_url(ctx, &file_url));
    o.push_str("\"\n\t\t\t\t\t\t\t\t>");
    o.push_str(&__(ctx, "Copy URL to clipboard", "default"));
    o.push_str("</button>\n\t\t\t\t\t\t\t\t<span class=\"success hidden\" aria-hidden=\"true\">");
    o.push_str(&__(ctx, "Copied!", "default"));
    o.push_str("</span>\n\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t");
    ctx.echo(&o);
    Ok(())
}

fn inner(ctx: &Ctx) -> RfResult<Response> {
    let is_ajax_upload = ctx.req.param("action") == Some("upload-attachment");
    rf_auth::request::update_request_flags(ctx, |f| {
        if is_ajax_upload {
            f.doing_ajax = Some(true);
        }
        f.is_admin = Some(true);
    });
    {
        let mut env = ctx.env_mut();
        env.is_admin = true;
        env.pagenow = "async-upload.php".into();
        if is_ajax_upload {
            env.doing_ajax = true;
        }
    }
    bootstrap(ctx)?;
    ctx.header("Content-Type", &format!("text/plain; charset={}", rf_core::options::get_option_str(ctx, "blog_charset")));
    if is_ajax_upload {
        ctx.header("X-Content-Type-Options", "nosniff");
        rf_auth::redirect::nocache_headers(ctx);
        wp_ajax_upload_attachment(ctx)?;
        ctx.echo("0");
        return Ok(Response::new(200));
    }
    if !rf_models::capabilities::current_user_can(ctx, "upload_files", &[]) {
        return Err(rf_auth::wp_die(ctx, __(ctx, "Sorry, you are not allowed to upload files.", "default"), "", DieArgs::default()));
    }
    let att_id = ctx.req.param("attachment_id").map(rf_core::php::intval).unwrap_or(0);
    let fetch = ctx.req.param("fetch").unwrap_or("");
    if att_id != 0 && !fetch.is_empty() && fetch != "0" {
        let id = att_id as u64;
        let post = rf_models::posts::get_post(ctx, id)?;
        if post.as_ref().map(|p| p.post_type.as_str()) != Some("attachment") {
            return Err(rf_auth::wp_die(ctx, __(ctx, "Invalid post type.", "default"), "", DieArgs::default()));
        }
        match fetch {
            "3" => fetch3(ctx, id)?,
            f => {
                let args = if f == "2" { json!({"send": false, "delete": true}) } else { json!({}) };
                if let Some(cb) = ctx.reg::<AsyncUploadBridges>().and_then(|b| b.get_media_item.clone()) {
                    let html = cb(ctx, id, &args);
                    ctx.echo(&html);
                }
            }
        }
        return Ok(Response::new(200));
    }
    rf_auth::nonces::check_admin_referer(ctx, "media-form", "_wpnonce")?;
    let mut post_id = 0u64;
    if let Some(p) = ctx.req.param("post_id") {
        post_id = rf_core::php::intval(p).unsigned_abs();
        let exists = rf_models::posts::get_post(ctx, post_id)?.is_some();
        if !exists || !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post_id)]) {
            post_id = 0;
        }
    }
    let mut file = FileUpload::from_request(ctx, "async-upload").unwrap_or_default();
    match media_handle_upload(ctx, &mut file, post_id, &Map::new(), &UploadOverrides::no_form_test())? {
        Err(e) => {
            let button_id = php::uniqid("dismiss-");
            let desc_id = php::uniqid("error-description-");
            let name = upload_name(ctx);
            let button = format!(
                "<button type=\"button\" id=\"{}\" class=\"dismiss button-link\" aria-describedby=\"{}\">{}</button>",
                esc_attr(ctx, &button_id),
                esc_attr(ctx, &desc_id),
                __(ctx, "Dismiss", "default")
            );
            let message = format!(
                "{button} <strong>{}</strong><br />{}",
                php::sprintf(&__(ctx, "&#8220;%s&#8221; has failed to upload.", "default"), &[&esc_html(ctx, &name)]),
                esc_html(ctx, e.get_error_message())
            );
            wp_admin_notice(ctx, &message, &json!({"id": desc_id, "additional_classes": ["error-div", "error"], "paragraph_wrap": false}));
            let speak = php::sprintf(&__(ctx, "%s has failed to upload.", "default"), &[&name]);
            let enc = rf_core::util::php_json_encode(&json!(speak), rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() });
            ctx.echo(&format!(
                "<script>_.delay(function() {{wp.a11y.speak({enc});}}, 1500);jQuery( 'button#{button_id}' ).on( 'click', function() {{jQuery(this).parents('div.media-item').slideUp(200, function(){{jQuery(this).remove();wp.a11y.speak( wp.i18n.__( 'Error dismissed.' ) );jQuery( '#plupload-browse-button' ).trigger( 'focus' );}})}});</script>\n"
            ));
        }
        Ok(id) => {
            if ctx.req.param("short").is_some_and(|s| !s.is_empty() && s != "0") {
                ctx.echo(&id.to_string());
            } else {
                let ty = ctx.req.param("type").unwrap_or("").to_string();
                let v = apply_filters(ctx, &format!("async_upload_{ty}"), json!(id), &[]);
                ctx.echo(&to_php_string(&v));
            }
        }
    }
    Ok(Response::new(200))
}

/// The `wp-admin/async-upload.php` route handler.
pub fn async_upload_php(ctx: &Ctx) -> RfResult<Response> {
    let r = inner(ctx);
    respond(ctx, r)
}
