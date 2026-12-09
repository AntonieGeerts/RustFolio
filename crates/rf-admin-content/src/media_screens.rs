//! `wp-admin/upload.php` (Media Library: grid mode, list mode with `WP_Media_List_Table`,
//! bulk actions) and `wp-admin/media-new.php` (`media_upload_form()`).

use crate::util::*;
use rf_admin::bootstrap::{admin_bootstrap, check_admin_referer, die, finish, redirect_exit};
use rf_admin::header::{admin_footer, admin_header};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{absint, to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg};
use rf_core::{Ctx, Map, Response, RfResult, Value, json};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn get_absint(ctx: &Ctx, k: &str) -> u64 {
    get(ctx, k).filter(|v| !v.is_empty() && v != "0").map(|v| absint(&json!(v))).unwrap_or(0)
}

fn strip_request_uri(ctx: &Ctx, keys: &[&str]) {
    let uri = remove_query_arg(keys, &rf_admin::state::request_uri(ctx));
    rf_admin::state::set_request_uri(ctx, &uri);
}

fn count_message(ctx: &Ctx, n: u64, one: &str, single: &str, plural: &str) -> String {
    if n == 1 { __(ctx, one) } else { sprintf(&_n(ctx, single, plural, n as i64), &[&number_format_i18n(ctx, n as i64)]) }
}

/// `wp_edit_attachments_query_vars( $q )`.
pub fn wp_edit_attachments_query_vars(ctx: &Ctx, mut q: Map<String, Value>) -> Map<String, Value> {
    let m = q.get("m").map(value_intval).unwrap_or(0);
    q.insert("m".into(), json!(m));
    let cat = q.get("cat").map(value_intval).unwrap_or(0);
    q.insert("cat".into(), json!(cat));
    q.insert("post_type".into(), json!("attachment"));
    let mut states = "inherit".to_string();
    let read_private = rf_models::post_types::get_post_type_object(ctx, "attachment").and_then(|p| p.cap.get("read_private_posts").cloned()).unwrap_or_default();
    if can(ctx, &read_private) {
        states.push_str(",private");
    }
    let filter = q.get("attachment-filter").map(to_php_string);
    q.insert("post_status".into(), json!(if filter.as_deref() == Some("trash") { "trash".to_string() } else { states }));
    let mut per_page = value_intval(&rf_models::users::get_user_option(ctx, "upload_per_page", current_user_id(ctx)));
    if per_page < 1 {
        per_page = 20;
    }
    q.insert("posts_per_page".into(), apply_filters(ctx, "upload_per_page", json!(per_page), &[]));
    let mime_types = rf_models::posts::counts::get_post_mime_types(ctx);
    let keys: Vec<String> = mime_types.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    if let Some(pmt) = q.get("post_mime_type") {
        let given: Vec<String> = match pmt {
            Value::Array(a) => a.iter().map(to_php_string).collect(),
            v => vec![to_php_string(v)],
        };
        if !given.iter().any(|g| keys.contains(g)) {
            q.shift_remove("post_mime_type");
        }
    }
    for t in &keys {
        if filter.as_deref() == Some(&format!("post_mime_type:{t}")) {
            q.insert("post_mime_type".into(), json!(t));
            break;
        }
    }
    if q.contains_key("detached") || filter.as_deref() == Some("detached") {
        q.insert("post_parent".into(), json!(0));
    }
    if q.contains_key("mine") || filter.as_deref() == Some("mine") {
        q.insert("author".into(), json!(current_user_id(ctx)));
    }
    if q.contains_key("s") {
        rf_core::hooks::add_filter(ctx, "wp_allow_query_attachment_by_filename", "__return_true", 10, |_, _, _| json!(true));
    }
    q
}

/// `upload.php`.
pub fn upload_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "upload_files") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to upload files.")));
    }
    let mut message = String::new();
    if get(ctx, "posted").is_some_and(|v| truthy(&json!(v))) {
        message = __(ctx, "Media file updated.");
        strip_request_uri(ctx, &["posted"]);
    }
    let attached = get_absint(ctx, "attached");
    if attached > 0 {
        message = count_message(ctx, attached, "Media file attached.", "%s media file attached.", "%s media files attached.");
        strip_request_uri(ctx, &["detach", "attached"]);
    }
    let detached = if attached > 0 { 0 } else { get_absint(ctx, "detach") };
    if detached > 0 {
        message = count_message(ctx, detached, "Media file detached.", "%s media file detached.", "%s media files detached.");
        strip_request_uri(ctx, &["detach", "attached"]);
    }
    let deleted = get_absint(ctx, "deleted");
    if deleted > 0 {
        message = count_message(ctx, deleted, "Media file permanently deleted.", "%s media file permanently deleted.", "%s media files permanently deleted.");
        strip_request_uri(ctx, &["deleted"]);
    }
    let ids = get(ctx, "ids").unwrap_or_default();
    let undo = || {
        format!(
            " <a href=\"{}\">{}</a>",
            esc_url(ctx, &wp_nonce_url(ctx, &format!("upload.php?doaction=undo&action=untrash&ids={ids}"), "bulk-media")),
            __(ctx, "Undo")
        )
    };
    let trashed = get_absint(ctx, "trashed");
    if trashed > 0 {
        message = count_message(ctx, trashed, "Media file moved to the Trash.", "%s media file moved to the Trash.", "%s media files moved to the Trash.");
        message.push_str(&undo());
        strip_request_uri(ctx, &["trashed"]);
    }
    let untrashed = get_absint(ctx, "untrashed");
    if untrashed > 0 {
        message = count_message(ctx, untrashed, "Media file restored from the Trash.", "%s media file restored from the Trash.", "%s media files restored from the Trash.");
        strip_request_uri(ctx, &["untrashed"]);
    }
    if let Some(m) = get(ctx, "message").filter(|m| !m.is_empty() && m != "0") {
        let text = match m.as_str() {
            "1" => Some(__(ctx, "Media file updated.")),
            "2" => Some(__(ctx, "Media file permanently deleted.")),
            "3" => Some(__(ctx, "Error saving media file.")),
            "4" => Some(format!("{}{}", __(ctx, "Media file moved to the Trash."), undo())),
            "5" => Some(__(ctx, "Media file restored from the Trash.")),
            _ => None,
        };
        if let Some(t) = text {
            message = t;
            strip_request_uri(ctx, &["message"]);
        }
    }
    let uid = current_user_id(ctx);
    let mode = match get(ctx, "mode") {
        Some(m) if m == "grid" || m == "list" => {
            rf_models::users::update_user_option(ctx, uid, "media_library_mode", json!(m), false)?;
            m
        }
        _ => {
            let v = rf_models::users::get_user_option(ctx, "media_library_mode", uid);
            if truthy(&v) { to_php_string(&v) } else { "grid".into() }
        }
    };
    rf_admin::state::set_parent_file(ctx, "upload.php");
    let title = __(ctx, "Media Library");
    rf_admin::state::set_title(ctx, &title);
    if mode == "grid" {
        return upload_grid(ctx, &title, &message);
    }
    crate::media_list::upload_list(ctx, &title, &message)
}

fn sidebar(ctx: &Ctx, doc: &str) -> String {
    format!(
        "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
        __(ctx, "For more information:"),
        __(ctx, doc),
        __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
    )
}

fn upload_grid(ctx: &Ctx, title: &str, message: &str) -> RfResult<Response> {
    rf_media::js::wp_enqueue_media(ctx, None)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-grid");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media");
    rf_core::hooks::add_filter(ctx, "removable_query_args", "upload.php::removable_query_args", 10, |_, _, _| json!(["error"]));
    let mut qs = ctx.req.get.as_object().cloned().unwrap_or_default();
    qs.shift_remove("s");
    let qv = wp_edit_attachments_query_vars(ctx, qs);
    let mut vars = Map::new();
    for (k, v) in qv {
        if !truthy(&v) || ["mode", "post_type", "post_status", "posts_per_page"].contains(&k.as_str()) {
            continue;
        }
        vars.insert(k, v);
    }
    let admin_path = url_path(&self_admin_url(ctx, ""));
    rf_assets::scripts::wp_localize_script(ctx, "media-grid", "_wpMediaGridSettings", json!({"adminUrl": admin_path, "queryVars": Value::Object(vars)}));
    if let Some(s) = get_current_screen(ctx) {
        let mut s = s.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "All the files you&#8217;ve uploaded are listed in the Media Library, with the most recent uploads listed first."),
            __(ctx, "You can view your media in a simple visual grid or a list with columns. Switch between these views using the icons to the left above the media."),
            __(ctx, "To delete media items, click the <strong>Bulk select</strong> button at the top of the screen. Select any items you wish to delete, then click the <strong>Delete permanently</strong> button. Clicking the <strong>Cancel</strong> button takes you back to viewing your media.")
        )));
        s.add_help_tab(ctx, HelpTab::new("attachment-details", &__(ctx, "Attachment Details"), &format!(
            "<p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "Clicking an item will display an Attachment Details dialog, which allows you to preview media and make quick edits. Any changes you make to the attachment details will be automatically saved."),
            __(ctx, "Use the buttons at the top of the dialog, or <code>alt</code>/<code>option</code> plus the left or right arrow keys on your keyboard, to navigate between media items quickly."),
            __(ctx, "You can also delete individual items and access the extended edit screen from the details dialog.")
        )));
        s.set_help_sidebar(&sidebar(ctx, "<a href=\"https://wordpress.org/documentation/article/media-library-screen/\">Documentation on Media Library</a>"));
    }
    admin_header(ctx)?;
    let search = req(ctx, "s").map(|s| esc_attr(ctx, &s)).unwrap_or_default();
    e(ctx, &format!(
        "\t<div class=\"wrap\" id=\"wp-media-grid\" data-search=\"{search}\">\n\t\t<h1 class=\"wp-heading-inline\">{}</h1>\n\n\t\t",
        esc_html(ctx, title)
    ));
    if can(ctx, "upload_files") {
        e(ctx, &format!(
            "\t\t\t<a href=\"{}\" class=\"page-title-action aria-button-if-js\">{}</a>\n\t\t\t",
            esc_url(ctx, &admin_url(ctx, "media-new.php")),
            esc_html__(ctx, "Add Media File")
        ));
    }
    e(ctx, "\n\t\t<hr class=\"wp-header-end\">\n\n\t\t");
    if !message.is_empty() {
        wp_admin_notice(ctx, message, &NoticeArgs { id: "message".into(), additional_classes: vec!["updated".into()], dismissible: true, ..Default::default() });
    }
    let js = sprintf(&__(ctx, "The grid view for the Media Library requires JavaScript. <a href=\"%s\">Switch to the list view</a>."), &["upload.php?mode=list"]);
    wp_admin_notice(ctx, &js, &NoticeArgs { additional_classes: vec!["error".into(), "hide-if-js".into()], ..Default::default() });
    e(ctx, "\t</div>\n\t");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// The bulk actions of the list mode. `Ok(None)` = no action requested.
pub fn upload_bulk_action(ctx: &Ctx, doaction: &str) -> RfResult<rf_core::RfError> {
    check_admin_referer(ctx, "bulk-media", "_wpnonce")?;
    let mut doaction = doaction.to_string();
    let mut post_ids: Vec<i64> = Vec::new();
    if doaction == "delete_all" {
        let sql = format!("SELECT ID FROM {}posts WHERE post_type='attachment' AND post_status = 'trash'", ctx.db().prefix);
        post_ids = ctx.db().get_col(&sql, ())?.iter().map(|s| rf_core::php::intval(s)).collect();
        doaction = "delete".into();
    } else if req_isset(ctx, "media") {
        post_ids = req_list(ctx, "media").iter().map(|s| rf_core::php::intval(s)).collect();
    } else if req_isset(ctx, "ids") {
        post_ids = req(ctx, "ids").unwrap_or_default().split(',').map(rf_core::php::intval).collect();
    }
    let mut location = "upload.php".to_string();
    if let Some(r) = rf_auth::nonces::wp_get_referer(ctx)
        && r.contains("upload.php") {
            location = remove_query_arg(&["trashed", "untrashed", "deleted", "message", "ids", "posted"], &r);
        }
    let ids: Vec<u64> = post_ids.iter().map(|i| (*i).max(0) as u64).collect();
    match doaction.as_str() {
        "detach" | "attach" => {
            let parent = if doaction == "detach" { req(ctx, "parent_post_id") } else { req(ctx, "found_post_id") };
            return wp_media_attach_action(ctx, &parent.unwrap_or_default(), &doaction);
        }
        "trash" if !ids.is_empty() => {
            for id in &ids {
                if !can_id(ctx, "delete_post", *id) {
                    return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to move this item to the Trash.")));
                }
                if rf_models::posts::delete::wp_trash_post(ctx, *id)?.is_none() {
                    return Err(die(ctx, &__(ctx, "Error in moving the item to Trash.")));
                }
            }
            let joined: Vec<String> = post_ids.iter().map(|i| i.to_string()).collect();
            location = add_query_arg(&[("trashed", Some(&ids.len().to_string())), ("ids", Some(&joined.join(",")))], &location);
        }
        "untrash" if !ids.is_empty() => {
            for id in &ids {
                if !can_id(ctx, "delete_post", *id) {
                    return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to restore this item from the Trash.")));
                }
                if rf_models::posts::delete::wp_untrash_post(ctx, *id)?.is_none() {
                    return Err(die(ctx, &__(ctx, "Error in restoring the item from Trash.")));
                }
            }
            location = add_query_arg(&[("untrashed", Some(&ids.len().to_string()))], &location);
        }
        "delete" if !ids.is_empty() => {
            for id in &ids {
                if !can_id(ctx, "delete_post", *id) {
                    return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to delete this item.")));
                }
                if rf_models::attachments::wp_delete_attachment(ctx, *id, false)?.is_none() {
                    return Err(die(ctx, &__(ctx, "Error in deleting the attachment.")));
                }
            }
            location = add_query_arg(&[("deleted", Some(&ids.len().to_string()))], &location);
        }
        "trash" | "untrash" | "delete" => {}
        _ => {
            let screen = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
            let v = apply_filters(ctx, &format!("handle_bulk_actions-{screen}"), json!(location), &[json!(doaction), json!(post_ids)]);
            location = to_php_string(&v);
        }
    }
    Ok(redirect_exit(ctx, &location))
}

/// `wp_media_attach_action( $parent_id, $action )` → the redirect.
pub fn wp_media_attach_action(ctx: &Ctx, parent_id: &str, action: &str) -> RfResult<rf_core::RfError> {
    let parent_id = rf_core::php::intval(parent_id);
    if parent_id <= 0 {
        return Ok(redirect_exit(ctx, &admin_url(ctx, "upload.php")));
    }
    let parent_id = parent_id as u64;
    if !can_id(ctx, "edit_post", parent_id) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this post.")));
    }
    let mut ids = Vec::new();
    for id in req_list(ctx, "media") {
        let id = absint(&json!(id));
        if can_id(ctx, "edit_post", id) {
            ids.push(id);
        }
    }
    let mut result = 0u64;
    if !ids.is_empty() {
        let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        let p = ctx.db().prefix.clone();
        let sql = if action == "attach" {
            format!("UPDATE {p}posts SET post_parent = {parent_id} WHERE post_type = 'attachment' AND ID IN ( {} )", list.join(","))
        } else {
            format!("UPDATE {p}posts SET post_parent = 0 WHERE post_type = 'attachment' AND ID IN ( {} )", list.join(","))
        };
        result = ctx.db().query(&sql, ())?;
        for id in &ids {
            do_action(ctx, "wp_media_attach_action", &[json!(action), json!(id), json!(if action == "attach" { parent_id } else { 0 })]);
            rf_models::posts::clean_post_cache(ctx, *id)?;
        }
    }
    let mut location = "upload.php".to_string();
    if let Some(r) = rf_auth::nonces::wp_get_referer(ctx)
        && r.contains("upload.php") {
            location = remove_query_arg(&["attached", "detach"], &r);
        }
    let key = if action == "attach" { "attached" } else { "detach" };
    location = add_query_arg(&[(key, Some(&result.to_string()))], &location);
    Ok(redirect_exit(ctx, &location))
}

/// `media_upload_form()`.
pub fn media_upload_form(ctx: &Ctx) {
    if !rf_media::js::_device_can_upload(ctx) {
        e(ctx, &format!(
            "<p>{}</p>",
            sprintf(&__(ctx, "The web browser on your device cannot be used to upload files. You may be able to use the <a href=\"%s\">native app for your device</a> instead."), &["https://apps.wordpress.org/"])
        ));
        return;
    }
    let post_id = req(ctx, "post_id").map(|v| rf_core::php::intval(&v)).unwrap_or(0);
    let max = rf_media::upload::wp_max_upload_size(ctx).max(0);
    e(ctx, "\t<div id=\"media-upload-notice\">\n\t\t</div>\n\t<div id=\"media-upload-error\">\n\t\t</div>\n\t");
    do_action(ctx, "pre-upload-ui", &[]);
    let params = json!({"post_id": post_id, "_wpnonce": wp_create_nonce(ctx, "media-form"), "type": "", "tab": "", "short": "1"});
    let params = apply_filters(ctx, "upload_post_params", params, &[]);
    let mut init = Map::new();
    init.insert("browse_button".into(), json!("plupload-browse-button"));
    init.insert("container".into(), json!("plupload-upload-ui"));
    init.insert("drop_element".into(), json!("drag-drop-area"));
    init.insert("file_data_name".into(), json!("async-upload"));
    init.insert("url".into(), json!(admin_url(ctx, "async-upload.php")));
    init.insert("filters".into(), json!({"max_file_size": format!("{max}b")}));
    init.insert("multipart_params".into(), params);
    if rf_core::hooks::apply_filters_bool(ctx, "wp_prevent_unsupported_mime_type_uploads", true, &[Value::Null]) {
        for (mime, key) in [("image/webp", "webp_upload_error"), ("image/avif", "avif_upload_error")] {
            let mut a = Map::new();
            a.insert("mime_type".into(), json!(mime));
            if !rf_media::editor::wp_image_editor_supports(ctx, &a) {
                init.insert(key.into(), json!(true));
            }
        }
    }
    let init = apply_filters(ctx, "plupload_init", Value::Object(init), &[]);
    let size = |k: &str, d: u64| {
        let v = absint(&rf_core::options::get_option(ctx, k));
        if v == 0 { d } else { v }
    };
    e(ctx, &format!(
        "\t<script>\n\t\tvar resize_height = {}, resize_width = {},\n\twpUploaderInit = {};\n\t</script>\n\n\t<div id=\"plupload-upload-ui\" class=\"hide-if-no-js\">\n\t",
        size("large_size_h", 1024),
        size("large_size_w", 1024),
        crate::block_editor::json_hex_tag(&init)
    ));
    do_action(ctx, "pre-plupload-upload-ui", &[]);
    e(ctx, &format!(
        "\t<div id=\"drag-drop-area\">\n\t\t<div class=\"drag-drop-inside\">\n\t\t<p class=\"drag-drop-info\">{}</p>\n\t\t<p>{}</p>\n\t\t<p class=\"drag-drop-buttons\"><input id=\"plupload-browse-button\" type=\"button\" value=\"{}\" class=\"button\" /></p>\n\t\t</div>\n\t</div>\n\t",
        __(ctx, "Drop files to upload"),
        _x(ctx, "or", "Uploader: Drop files here - or - Select Files"),
        esc_attr__(ctx, "Select Files")
    ));
    do_action(ctx, "post-plupload-upload-ui", &[]);
    e(ctx, "\t</div>\n\n\t<div id=\"html-upload-ui\" class=\"hide-if-js\">\n\t");
    do_action(ctx, "pre-html-upload-ui", &[]);
    e(ctx, &format!(
        "\t<p id=\"async-upload-wrap\">\n\t\t<label class=\"screen-reader-text\" for=\"async-upload\">\n\t\t\t{}\t\t</label>\n\t\t<input type=\"file\" name=\"async-upload\" id=\"async-upload\" />\n\t\t",
        _x(ctx, "Upload", "verb")
    ));
    rf_admin::template::submit_button(ctx, &_x(ctx, "Upload", "verb"), "primary", "html-upload", false, None);
    e(ctx, &format!("\t\t<a href=\"#\" onclick=\"try{{top.tb_remove();}}catch(e){{}}; return false;\">{}</a>\n\t</p>\n\t<div class=\"clear\"></div>\n\t", __(ctx, "Cancel")));
    do_action(ctx, "post-html-upload-ui", &[]);
    let size = rf_l10n::size_format(ctx, max as f64, 0).unwrap_or_default();
    e(ctx, &format!("\t</div>\n\n<p class=\"max-upload-size\">\n\t{}</p>\n\t", sprintf(&__(ctx, "Maximum upload file size: %s."), &[&esc_html(ctx, &size)])));
    do_action(ctx, "post-upload-ui", &[]);
}

/// `media-new.php`.
pub fn media_new_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "upload_files") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to upload files.")));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "plupload-handlers");
    let mut post_id = 0u64;
    if req_isset(ctx, "post_id") {
        post_id = absint(&json!(req(ctx, "post_id").unwrap_or_default()));
        if get_post(ctx, post_id).is_none() || !can_id(ctx, "edit_post", post_id) {
            post_id = 0;
        }
    }
    if ctx.req.is_post() && ctx.req.post.as_object().is_some_and(|m| !m.is_empty()) {
        // The browser uploader (`media_handle_upload()`) is served by async-upload.php.
        return Err(redirect_exit(ctx, &admin_url(ctx, "upload.php")));
    }
    let title = __(ctx, "Upload Media");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "upload.php");
    if let Some(s) = get_current_screen(ctx) {
        let mut s = s.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li></ul>",
            __(ctx, "You can upload media files here without creating a post first. This allows you to upload files to use with posts and pages later and/or to get a web link for a particular file that you can share. There are three options for uploading files:"),
            __(ctx, "<strong>Drag and drop</strong> your files into the area below. Multiple files are allowed."),
            __(ctx, "Clicking <strong>Select Files</strong> opens a navigation window showing you files in your operating system. Selecting <strong>Open</strong> after clicking on the file you want activates a progress bar on the uploader screen."),
            __(ctx, "Revert to the <strong>Browser Uploader</strong> by clicking the link below the drag and drop box.")
        )));
        s.set_help_sidebar(&sidebar(ctx, "<a href=\"https://wordpress.org/documentation/article/media-add-new-screen/\">Documentation on Uploading Media Files</a>"));
    }
    admin_header(ctx)?;
    let mut form_class = "wp-upload-form media-upload-form type-form validate".to_string();
    if truthy(&json!(rf_admin::usersettings::get_user_setting(ctx, "uploader", ""))) || get_isset(ctx, "browser-uploader") {
        form_class.push_str(" html-uploader");
    }
    e(ctx, &format!(
        "<div class=\"wrap\">\n\t<h1>{}</h1>\n\n\t<form enctype=\"multipart/form-data\" method=\"post\" action=\"{}\" class=\"{}\" id=\"file-form\">\n\n\t",
        esc_html(ctx, &title),
        esc_url(ctx, &admin_url(ctx, "media-new.php")),
        esc_attr(ctx, &form_class)
    ));
    media_upload_form(ctx);
    e(ctx, &format!(
        "\n\t<script>\n\tvar post_id = {post_id}, shortform = 3;\n\t</script>\n\t<input type=\"hidden\" name=\"post_id\" id=\"post_id\" value=\"{post_id}\" />\n\t{}\t<div id=\"media-items\" class=\"hide-if-no-js\"></div>\n\t</form>\n</div>\n\n",
        wp_nonce_field(ctx, "media-form", "_wpnonce", true)
    ));
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `media_upload_flash_bypass()` (`post-plupload-upload-ui`).
pub fn media_upload_flash_bypass(ctx: &Ctx) {
    e(ctx, &format!(
        "\t<p class=\"upload-flash-bypass\">\n\t{}\t</p>\n\t",
        sprintf(&__(ctx, "You are using the multi-file uploader. Problems? Try the <button %s>browser uploader</button> instead."), &["type=\"button\" class=\"button-link\""])
    ));
}

/// `media_upload_html_bypass()` (`post-html-upload-ui`).
pub fn media_upload_html_bypass(ctx: &Ctx) {
    e(ctx, &format!(
        "\t<p class=\"upload-html-bypass hide-if-no-js\">\n\t{}\t</p>\n\t",
        sprintf(
            &__(ctx, "You are using the browser&#8217;s built-in file uploader. The WordPress uploader includes multiple file selection and drag and drop capability. <button %s>Switch to the multi-file uploader</button>."),
            &["type=\"button\" class=\"button-link\""]
        )
    ));
}

/// `parse_url( $url, PHP_URL_PATH )` (empty when there is no path).
fn url_path(url: &str) -> String {
    let rest = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    match rest.find('/') {
        Some(i) if url.contains("://") => rest[i..].to_string(),
        Some(_) => rest.to_string(),
        None if url.contains("://") => String::new(),
        None => rest.to_string(),
    }
}
