//! `wp-admin/post.php` (the action switch) and `wp-admin/post-new.php`, the block editor
//! screen (`edit-form-blocks.php`, `the_block_editor_meta_boxes()`), the post meta box
//! registration (`register_and_do_post_meta_boxes()`), `redirect_post()`,
//! `post_preview()` and `wp_create_post_autosave()`.

use crate::block_editor::{BlockEditorContext, block_editor_rest_api_preload, get_block_editor_server_block_settings, json_hex_tag};
use crate::edit_screen::post_map;
use crate::util::*;
use rf_admin::bootstrap::{admin_bootstrap, check_admin_referer, die, die_status, finish, redirect_exit};
use rf_admin::header::{admin_footer, admin_header};
use rf_admin::template::{MetaBoxCallback, add_meta_box};
use rf_assets::scripts::{wp_add_inline_script, wp_enqueue_script_handle};
use rf_core::hooks::{add_filter, apply_filters, apply_filters_bool, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Map, Response, RfResult, Value, WpError, json};
use rf_models::types::Post;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn pto_label(ctx: &Ctx, post_type: &str, key: &str) -> String {
    rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.labels.get(key).cloned()).unwrap_or_default()
}

fn pto_cap(ctx: &Ctx, post_type: &str, key: &str) -> String {
    rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.cap.get(key).cloned()).unwrap_or_else(|| key.to_string())
}

/// Sets the `$post` global (query state and the admin bar / admin title globals).
fn set_post_globals(ctx: &Ctx, post: &Post) {
    rf_query::state::set_global_post(ctx, Some(post.clone()));
    let g = ctx.st::<rf_admin::admin_bar::EditMenuGlobals>();
    let mut g = g.borrow_mut();
    g.current_post = post.id;
    g.post_id = post.id;
}

/// `use_block_editor_for_post( $post )` (including the meta-box-loader request).
pub fn use_block_editor_for_post(ctx: &Ctx, post: &Post) -> RfResult<bool> {
    if ctx.is_admin() && get_isset(ctx, "meta-box-loader") {
        check_admin_referer(ctx, "meta-box-loader", "meta-box-loader-nonce")?;
        return Ok(false);
    }
    let v = rf_models::posts::use_block_editor_for_post_type(ctx, &post.post_type);
    Ok(apply_filters_bool(ctx, "use_block_editor_for_post", v, &[post.to_value()]))
}

/// `post.php`.
pub fn post_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    rf_admin::state::set_parent_file(ctx, "edit.php");
    rf_admin::state::set_submenu_file(ctx, "edit.php");
    let mut action = req(ctx, "action").filter(|a| !a.is_empty() && a != "0").map(|a| sanitize_text_field(ctx, &a)).unwrap_or_default();
    let post_id: i64 = if get_isset(ctx, "post") && post_isset(ctx, "post_ID") && rf_core::php::intval(&get(ctx, "post").unwrap_or_default()) != rf_core::php::intval(&post(ctx, "post_ID").unwrap_or_default()) {
        return Err(die_status(ctx, &__(ctx, "A post ID mismatch has been detected."), 400));
    } else if get_isset(ctx, "post") {
        rf_core::php::intval(&get(ctx, "post").unwrap_or_default())
    } else if post_isset(ctx, "post_ID") {
        rf_core::php::intval(&post(ctx, "post_ID").unwrap_or_default())
    } else {
        0
    };
    let mut the_post = if post_id > 0 { get_post(ctx, post_id as u64) } else { None };
    let post_type = the_post.as_ref().map(|p| p.post_type.clone()).unwrap_or_default();
    let pto = rf_models::post_types::get_post_type_object(ctx, &post_type).cloned();
    if let Some(p) = &the_post {
        set_post_globals(ctx, p);
    }
    if post_isset(ctx, "post_type") && the_post.is_some() && post(ctx, "post_type").as_deref() != Some(post_type.as_str()) {
        return Err(die_status(ctx, &__(ctx, "A post type mismatch has been detected."), 400));
    }
    if post_isset(ctx, "deletepost") {
        action = "delete".into();
    } else if post(ctx, "wp-preview").as_deref() == Some("dopreview") {
        action = "preview".into();
    }
    let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
    let sendback = if referer.is_empty() || referer.contains("post.php") || referer.contains("post-new.php") {
        if post_type == "attachment" {
            admin_url(ctx, "upload.php")
        } else {
            let s = admin_url(ctx, "edit.php");
            if post_type.is_empty() { s } else { add_query_arg(&[("post_type", Some(&post_type))], &s) }
        }
    } else {
        rf_core::util::remove_query_arg(&["trashed", "untrashed", "deleted", "ids"], &referer)
    };
    let pid = post_id.max(0) as u64;
    match action.as_str() {
        "postajaxpost" | "post" => {
            check_admin_referer(ctx, &format!("add-{post_type}"), "_wpnonce")?;
            let id = if action == "postajaxpost" {
                crate::post_edit::edit_post(ctx, post_map(ctx))?
            } else {
                crate::post_edit::write_post(ctx, post_map(ctx))?
            };
            Err(redirect_post(ctx, id))
        }
        "post-quickdraft-save" => post_quickdraft_save(ctx),
        "edit" => {
            if post_id == 0 {
                return Err(redirect_exit(ctx, &admin_url(ctx, "post.php")));
            }
            let Some(p) = the_post.take() else {
                return Err(die_status(ctx, &__(ctx, "You attempted to edit an item that does not exist. Perhaps it was deleted?"), 404));
            };
            let Some(pto) = pto else { return Err(die_status(ctx, &__(ctx, "Invalid post type."), 400)) };
            let typenow = rf_admin::state::typenow(ctx);
            if !rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and").contains(&typenow) {
                return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to edit posts in this post type."), 403));
            }
            if !can_id(ctx, "edit_post", pid) {
                return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to edit this item."), 403));
            }
            if p.post_status == "trash" {
                return Err(die_status(ctx, &__(ctx, "You cannot edit this item because it is in the Trash. Please restore it and try again."), 409));
            }
            if req_nonempty(ctx, "get-post-lock") && get(ctx, "get-post-lock").is_some_and(|v| !v.is_empty() && v != "0") {
                check_admin_referer(ctx, &format!("lock-post_{pid}"), "_wpnonce")?;
                crate::post_helpers::wp_set_post_lock(ctx, pid);
                return Err(redirect_exit(ctx, &get_edit_post_link(ctx, pid, "url").unwrap_or_default()));
            }
            let (parent_file, submenu_file) = match post_type.as_str() {
                "post" => ("edit.php".to_string(), "edit.php".to_string()),
                "attachment" => ("upload.php".to_string(), "upload.php".to_string()),
                _ => {
                    let parent = match &pto.show_in_menu {
                        Value::String(s) if !s.is_empty() => s.clone(),
                        _ => format!("edit.php?post_type={post_type}"),
                    };
                    (parent, format!("edit.php?post_type={post_type}"))
                }
            };
            rf_admin::state::set_parent_file(ctx, &parent_file);
            rf_admin::state::set_submenu_file(ctx, &submenu_file);
            let title = pto.labels.get("edit_item").cloned().unwrap_or_default();
            rf_admin::state::set_title(ctx, &title);
            if apply_filters(ctx, "replace_editor", json!(false), &[p.to_value()]) == json!(true) {
                admin_footer(ctx);
                return Ok(finish(ctx));
            }
            if use_block_editor_for_post(ctx, &p)? {
                edit_form_blocks(ctx, &p, &title)?;
            } else {
                let mut active_post_lock = None;
                if rf_models::posts::extras::wp_check_post_lock(ctx, p.id)?.is_none() {
                    active_post_lock = crate::post_helpers::wp_set_post_lock(ctx, p.id);
                    if post_type != "attachment" {
                        wp_enqueue_script_handle(ctx, "autosave");
                    }
                }
                let p = rf_models::posts::sanitize_post(ctx, &p, "edit");
                set_post_globals(ctx, &p);
                if rf_models::post_types::post_type_supports(ctx, &post_type, "comments") {
                    wp_enqueue_script_handle(ctx, "admin-comments");
                    rf_admin::comments_screen::enqueue_comment_hotkeys_js(ctx);
                }
                let post_new_file = match post_type.as_str() {
                    "post" => "post-new.php".to_string(),
                    "attachment" => "media-new.php".to_string(),
                    pt => format!("post-new.php?post_type={pt}"),
                };
                crate::edit_form_advanced::edit_form_advanced(ctx, &p, &title, "edit", Some(&post_new_file), active_post_lock)?;
            }
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "editattachment" | "editpost" => {
            check_admin_referer(ctx, &format!("update-post_{pid}"), "_wpnonce")?;
            let mut data = post_map(ctx);
            if action == "editattachment" {
                data.remove("guid");
                data.insert("post_type".into(), json!("attachment"));
                let mut meta = rf_models::attachments::wp_get_attachment_metadata(ctx, pid, true)?.unwrap_or_default();
                meta.insert("thumb".into(), json!(basename(&post(ctx, "thumb").unwrap_or_default(), "")));
                rf_models::attachments::wp_update_attachment_metadata(ctx, pid, Value::Object(meta))?;
            }
            let id = crate::post_edit::edit_post(ctx, data)?;
            if ctx.req.cookie("wp-saving-post") == Some(format!("{id}-check").as_str()) {
                let cc = rf_auth::constants::cookie_constants(ctx);
                let secure = rf_core::links::is_ssl(ctx);
                ctx.set_cookie("wp-saving-post", &format!("{id}-saved"), ctx.time() + 86400, &cc.admin_cookie_path, &cc.cookie_domain, secure, false);
            }
            Err(redirect_post(ctx, id))
        }
        "trash" => {
            check_admin_referer(ctx, &format!("trash-post_{pid}"), "_wpnonce")?;
            if the_post.is_none() {
                return Err(die_status(ctx, &__(ctx, "The item you are trying to move to the Trash no longer exists."), 410));
            }
            if pto.is_none() {
                return Err(die_status(ctx, &__(ctx, "Invalid post type."), 400));
            }
            if !can_id(ctx, "delete_post", pid) {
                return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to move this item to the Trash."), 403));
            }
            if let Some(uid) = rf_models::posts::extras::wp_check_post_lock(ctx, pid)? {
                let name = rf_models::users::get_userdata(ctx, uid)?.map(|u| u.display_name).unwrap_or_default();
                return Err(die_status(ctx, &sprintf(&__(ctx, "You cannot move this item to the Trash. %s is currently editing."), &[&name]), 409));
            }
            if rf_models::posts::delete::wp_trash_post(ctx, pid)?.is_none() {
                return Err(die_status(ctx, &__(ctx, "Error in moving the item to Trash."), 500));
            }
            Err(redirect_exit(ctx, &add_query_arg(&[("trashed", Some("1")), ("ids", Some(&pid.to_string()))], &sendback)))
        }
        "untrash" => {
            check_admin_referer(ctx, &format!("untrash-post_{pid}"), "_wpnonce")?;
            if the_post.is_none() {
                return Err(die_status(ctx, &__(ctx, "The item you are trying to restore from the Trash no longer exists."), 410));
            }
            if pto.is_none() {
                return Err(die_status(ctx, &__(ctx, "Invalid post type."), 400));
            }
            if !can_id(ctx, "delete_post", pid) {
                return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to restore this item from the Trash."), 403));
            }
            if rf_models::posts::delete::wp_untrash_post(ctx, pid)?.is_none() {
                return Err(die_status(ctx, &__(ctx, "Error in restoring the item from Trash."), 500));
            }
            Err(redirect_exit(ctx, &add_query_arg(&[("untrashed", Some("1")), ("ids", Some(&pid.to_string()))], &sendback)))
        }
        "delete" => {
            check_admin_referer(ctx, &format!("delete-post_{pid}"), "_wpnonce")?;
            let Some(p) = the_post else { return Err(die_status(ctx, &__(ctx, "This item has already been deleted."), 410)) };
            if pto.is_none() {
                return Err(die_status(ctx, &__(ctx, "Invalid post type."), 400));
            }
            if !can_id(ctx, "delete_post", pid) {
                return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to delete this item."), 403));
            }
            if p.post_type == "attachment" {
                let media_trash = ctx.constant("MEDIA_TRASH").is_some_and(|v| truthy(&v));
                if rf_models::attachments::wp_delete_attachment(ctx, pid, !media_trash)?.is_none() {
                    return Err(die_status(ctx, &__(ctx, "Error in deleting the attachment."), 500));
                }
            } else if rf_models::posts::delete::wp_delete_post(ctx, pid, true)?.is_none() {
                return Err(die_status(ctx, &__(ctx, "Error in deleting the item."), 500));
            }
            Err(redirect_exit(ctx, &add_query_arg(&[("deleted", Some("1"))], &sendback)))
        }
        "preview" => {
            check_admin_referer(ctx, &format!("update-post_{pid}"), "_wpnonce")?;
            let url = post_preview(ctx)?;
            Err(redirect_exit(ctx, &url))
        }
        "toggle-custom-fields" => {
            check_admin_referer(ctx, "toggle-custom-fields", "toggle-custom-fields-nonce")?;
            let uid = current_user_id(ctx);
            if uid != 0 {
                let enabled = truthy(&rf_models::users::get_user_meta(ctx, uid, "enable_custom_fields", true));
                rf_models::users::update_user_meta(ctx, uid, "enable_custom_fields", json!(!enabled))?;
            }
            Err(redirect_exit(ctx, &referer))
        }
        _ => {
            do_action(ctx, &format!("post_action_{action}"), &[json!(post_id)]);
            Err(redirect_exit(ctx, &admin_url(ctx, "edit.php")))
        }
    }
}

/// post.php's `post-quickdraft-save` action (the dashboard Quick Draft form).
fn post_quickdraft_save(ctx: &Ctx) -> RfResult<Response> {
    let nonce = req(ctx, "_wpnonce").unwrap_or_default();
    let mut error_msg = None;
    if rf_auth::nonces::wp_verify_nonce(ctx, &nonce, "add-post").is_none() {
        error_msg = Some(__(ctx, "Unable to submit this form, please refresh and try again."));
    }
    if !can(ctx, &pto_cap(ctx, "post", "create_posts")) {
        return Ok(finish(ctx));
    }
    if let Some(m) = error_msg {
        rf_admin::dashboard::wp_dashboard_quick_press(ctx, Some(&m), "error");
        return Ok(finish(ctx));
    }
    let p = get_post(ctx, rf_core::php::intval(&req(ctx, "post_ID").unwrap_or_default()).max(0) as u64);
    let post_type = p.as_ref().map(|p| p.post_type.clone()).unwrap_or_default();
    check_admin_referer(ctx, &format!("add-{post_type}"), "_wpnonce")?;
    let mut data = post_map(ctx);
    data.insert("comment_status".into(), json!(rf_models::posts::insert::get_default_comment_status(ctx, &post_type, "comment")));
    data.insert("ping_status".into(), json!(rf_models::posts::insert::get_default_comment_status(ctx, &post_type, "pingback")));
    let php_trim = |s: String| s.trim_matches([' ', '\n', '\r', '\t', '\x0B', '\0']).to_string();
    let title = php_trim(post(ctx, "post_title").unwrap_or_default());
    let content = php_trim(post(ctx, "content").unwrap_or_default());
    if !truthy(&json!(title)) && !truthy(&json!(content)) {
        rf_admin::dashboard::wp_dashboard_quick_press(ctx, Some(&__(ctx, "Cannot create a draft post with empty title and content.")), "error");
        return Ok(finish(ctx));
    }
    if rf_models::posts::use_block_editor_for_post_type(ctx, &post_type) && truthy(&json!(content)) && !content.contains("<!-- wp:paragraph -->") {
        let wrapped = content.replace("\r\n", "<br />").replace(['\r', '\n'], "<br />");
        data.insert("content".into(), json!(format!("<!-- wp:paragraph -->{wrapped}<!-- /wp:paragraph -->")));
    }
    crate::post_edit::edit_post(ctx, data)?;
    rf_admin::dashboard::wp_dashboard_quick_press(ctx, Some(&__(ctx, "Draft created successfully.")), "success");
    Ok(finish(ctx))
}

/// `post-new.php`.
pub fn post_new_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let post_type = match get(ctx, "post_type") {
        None => "post".to_string(),
        Some(pt) if rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and").contains(&pt) => pt,
        Some(_) => return Err(die(ctx, &__(ctx, "Invalid post type."))),
    };
    let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post_type).cloned() else {
        return Err(die(ctx, &__(ctx, "Invalid post type.")));
    };
    if post_type == "post" {
        rf_admin::state::set_parent_file(ctx, "edit.php");
        rf_admin::state::set_submenu_file(ctx, "post-new.php");
    } else if post_type == "attachment" {
        return Err(redirect_exit(ctx, &admin_url(ctx, "media-new.php")));
    } else {
        rf_admin::state::set_submenu_file(ctx, &format!("post-new.php?post_type={post_type}"));
        match &pto.show_in_menu {
            Value::String(s) if !s.is_empty() => {
                rf_admin::state::set_parent_file(ctx, s);
                rf_admin::state::set_submenu_file(ctx, &format!("edit.php?post_type={post_type}"));
            }
            _ => rf_admin::state::set_parent_file(ctx, &format!("edit.php?post_type={post_type}")),
        }
    }
    let title = pto.labels.get("add_new_item").cloned().unwrap_or_default();
    rf_admin::state::set_title(ctx, &title);
    if !can(ctx, &pto_cap(ctx, &post_type, "edit_posts")) || !can(ctx, &pto_cap(ctx, &post_type, "create_posts")) {
        let m = format!(
            "<h1>{}</h1><p>{}</p>",
            __(ctx, "You need a higher level of permission."),
            __(ctx, "Sorry, you are not allowed to create posts as this user.")
        );
        return Err(die_status(ctx, &m, 403));
    }
    let p = match rf_models::posts::extras::get_default_post_to_edit(ctx, &post_type, true)? {
        Ok(d) => d.post,
        Err(err) => return Err(die(ctx, err.get_error_message())),
    };
    set_post_globals(ctx, &p);
    if apply_filters(ctx, "replace_editor", json!(false), &[p.to_value()]) != json!(true) {
        if use_block_editor_for_post(ctx, &p)? {
            edit_form_blocks(ctx, &p, &title)?;
        } else {
            wp_enqueue_script_handle(ctx, "autosave");
            crate::edit_form_advanced::edit_form_advanced(ctx, &p, &title, "", None, None)?;
        }
    } else if let Some(s) = rf_admin::screen::get_current_screen(ctx) {
        s.borrow_mut().set_block_editor(false);
    }
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `redirect_post( $post_id )` → the redirect error to return.
pub fn redirect_post(ctx: &Ctx, post_id: u64) -> rf_core::RfError {
    let edit = get_edit_post_link(ctx, post_id, "url").unwrap_or_default();
    let location = if post_isset(ctx, "save") || post_isset(ctx, "publish") {
        let status = get_post(ctx, post_id).map(|p| p.post_status).unwrap_or_default();
        let message = match status.as_str() {
            "pending" => 8,
            "future" => 9,
            "draft" => 10,
            _ if post_isset(ctx, "publish") => 6,
            _ => 1,
        };
        add_query_arg(&[("message", Some(&message.to_string()))], &edit)
    } else if post(ctx, "addmeta").is_some_and(|v| truthy(&json!(v))) || post(ctx, "deletemeta").is_some_and(|v| truthy(&json!(v))) {
        let m = if post(ctx, "addmeta").is_some_and(|v| truthy(&json!(v))) { "2" } else { "3" };
        let l = add_query_arg(&[("message", Some(m))], &rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default());
        format!("{}#postcustom", l.split('#').next().unwrap_or_default())
    } else {
        add_query_arg(&[("message", Some("4"))], &edit)
    };
    let location = apply_filters_str(ctx, "redirect_post_location", location, &[json!(post_id)]);
    redirect_exit(ctx, &location)
}

fn normalize_whitespace(s: &str) -> String {
    let s = s.replace('\r', "\n");
    let re = regex::Regex::new(r"\n+").expect("regex");
    let s = re.replace_all(s.trim(), "\n").into_owned();
    regex::Regex::new(r"[ \t]+").expect("regex").replace_all(&s, " ").into_owned()
}

/// `wp_create_post_autosave( $post_data )` → revision ID (0 = autosave unchanged and deleted).
pub fn wp_create_post_autosave(ctx: &Ctx, data: Map<String, Value>) -> RfResult<Result<u64, WpError>> {
    let post_id = value_intval(data.get("post_ID").unwrap_or(&Value::Null)).max(0) as u64;
    let data = match crate::post_edit::wp_translate_postdata(ctx, true, data)? {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    let data = crate::post_edit::wp_get_allowed_postdata(data);
    let author = current_user_id(ctx);
    if let Some(old) = rf_models::revisions::wp_get_post_autosave(ctx, post_id, author)? {
        let mut new = rf_models::revisions::_wp_post_revision_data(ctx, &data, true);
        new.insert("ID".into(), json!(old.id));
        new.insert("post_author".into(), json!(author));
        let Some(post) = get_post(ctx, post_id) else { return Ok(Ok(0)) };
        let pv = post.to_value();
        let fields = rf_models::revisions::_wp_post_revision_fields(ctx, &pv);
        let different = new.iter().any(|(k, v)| {
            fields.contains_key(k) && normalize_whitespace(&to_php_string(v)) != normalize_whitespace(&vs(pv.get(k)))
        });
        if !different {
            rf_models::revisions::wp_delete_post_revision(ctx, old.id)?;
            return Ok(Ok(0));
        }
        do_action(ctx, "wp_creating_autosave", &[Value::Object(new.clone()), json!(true)]);
        return rf_models::posts::insert::wp_update_post(ctx, &Value::Object(new), false);
    }
    let rev = rf_models::revisions::_wp_put_post_revision_array(ctx, &Value::Object(data), true)?;
    if let Ok(id) = rev
        && id != 0 {
            let p = get_post(ctx, id).map(|p| p.to_value()).unwrap_or(Value::Null);
            do_action(ctx, "wp_creating_autosave", &[p, json!(false)]);
        }
    Ok(rev)
}

/// `post_preview()`.
pub fn post_preview(ctx: &Ctx) -> RfResult<String> {
    let post_id = rf_core::php::intval(&post(ctx, "post_ID").unwrap_or_default()).max(0) as u64;
    let Some(p) = get_post(ctx, post_id) else { return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this post."))) };
    if !can_id(ctx, "edit_post", p.id) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this post.")));
    }
    let mut data = post_map(ctx);
    data.insert("ID".into(), json!(post_id));
    let mut is_autosave = false;
    let saved = if rf_models::posts::extras::wp_check_post_lock(ctx, p.id)?.is_none()
        && current_user_id(ctx) == p.post_author
        && (p.post_status == "draft" || p.post_status == "auto-draft")
    {
        Ok(crate::post_edit::edit_post(ctx, data)?)
    } else {
        is_autosave = true;
        if data.get("post_status").map(to_php_string).as_deref() == Some("auto-draft") {
            data.insert("post_status".into(), json!("draft"));
        }
        wp_create_post_autosave(ctx, data)?
    };
    let saved = match saved {
        Ok(id) => id,
        Err(err) => return Err(die(ctx, err.get_error_message())),
    };
    let mut args: Vec<(String, String)> = Vec::new();
    if is_autosave && saved != 0 {
        args.push(("preview_id".into(), p.id.to_string()));
        args.push(("preview_nonce".into(), wp_create_nonce(ctx, &format!("post_preview_{}", p.id))));
        if post_isset(ctx, "post_format") {
            let f = post(ctx, "post_format").unwrap_or_default();
            args.push(("post_format".into(), if f.is_empty() || f == "0" { "standard".into() } else { sanitize_key(ctx, &f) }));
        }
        if post_isset(ctx, "_thumbnail_id") {
            let t = rf_core::php::intval(&post(ctx, "_thumbnail_id").unwrap_or_default());
            args.push(("_thumbnail_id".into(), if t <= 0 { "-1".into() } else { t.to_string() }));
        }
    }
    let refs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok(rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Post(&p), &refs, "").unwrap_or_default())
}

// ---------------------------------------------------------------------------------------
// Meta boxes.
// ---------------------------------------------------------------------------------------

/// The callbacks of the core post meta boxes. Boxes without a ported callback render an
/// empty `.inside`.
fn core_box_callback(id: &str) -> Option<MetaBoxCallback> {
    crate::meta_boxes::meta_box_callback(id)
}

fn add_core_box(ctx: &Ctx, id: &str, title: &str, context: &str, priority: &str, args: Value) {
    add_meta_box(ctx, id, Some(title), core_box_callback(id), None, context, priority, args);
}

/// `register_and_do_post_meta_boxes( $post )`.
pub fn register_and_do_post_meta_boxes(ctx: &Ctx, post: &Post) -> RfResult<()> {
    let post_type = post.post_type.clone();
    let supports = |f: &str| rf_models::post_types::post_type_supports(ctx, &post_type, f);
    let theme_supports = |pt: &str| rf_theme::supports::current_theme_supports(ctx, "post-thumbnails", &[json!(pt)]);
    let mut thumbnail_support = theme_supports(&post_type) && supports("thumbnail");
    if !thumbnail_support && post_type == "attachment" && !post.post_mime_type.is_empty() {
        for kind in ["audio", "video"] {
            if rf_models::attachments::wp_attachment_is(ctx, kind, post.id)? {
                let sub = format!("attachment:{kind}");
                thumbnail_support = rf_models::post_types::post_type_supports(ctx, &sub, "thumbnail") || theme_supports(&sub);
                break;
            }
        }
    }
    let bc = json!({"__back_compat_meta_box": true});
    let mut publish_args = bc.clone();
    if supports("revisions") && post.post_status != "auto-draft"
        && let Ok((latest, count)) = rf_models::revisions::wp_get_latest_revision_id_and_total_count(ctx, post.id)?
            && count > 1 {
                publish_args = json!({"revisions_count": count, "revision_id": latest, "__back_compat_meta_box": true});
                add_core_box(ctx, "revisionsdiv", &__(ctx, "Revisions"), "normal", "core", bc.clone());
            }
    if post_type == "attachment" {
        wp_enqueue_script_handle(ctx, "image-edit");
        rf_assets::styles::wp_enqueue_style_handle(ctx, "imgareaselect");
        add_core_box(ctx, "submitdiv", &__(ctx, "Save"), "side", "core", bc.clone());
        rf_core::hooks::add_action(ctx, "edit_form_after_title", "edit_form_image_editor", 10, |ctx, args| {
            let id = args.first().and_then(|v| v.get("ID")).map(value_intval).unwrap_or(0).max(0) as u64;
            let p = ctx.st::<crate::meta_boxes::ClassicState>().borrow().post.clone().filter(|p| p.id == id).or_else(|| get_post(ctx, id));
            if let Some(p) = p
                && let Err(err) = crate::edit_form_advanced::edit_form_image_editor(ctx, &p)
            {
                tracing::warn!("edit_form_image_editor: {err:?}");
            }
        });
        if rf_models::attachments::wp_attachment_is(ctx, "audio", post.id)? {
            add_core_box(ctx, "attachment-id3", &__(ctx, "Metadata"), "normal", "core", bc.clone());
        }
    } else {
        add_core_box(ctx, "submitdiv", &__(ctx, "Publish"), "side", "core", publish_args);
    }
    if rf_theme::supports::current_theme_supports(ctx, "post-formats", &[]) && supports("post-formats") {
        add_core_box(ctx, "formatdiv", &_x(ctx, "Format", "post format"), "side", "core", bc.clone());
    }
    let object_types: Vec<String> = if post_type == "attachment" {
        let mut v = vec!["attachment".to_string()];
        if let Some((major, _)) = post.post_mime_type.split_once('/') {
            v.push(format!("attachment:{major}"));
            v.push(format!("attachment:{}", post.post_mime_type));
        } else if !post.post_mime_type.is_empty() {
            v.push(format!("attachment:{}", post.post_mime_type));
        }
        v
    } else {
        vec![post_type.clone()]
    };
    let ot: Vec<&str> = object_types.iter().map(String::as_str).collect();
    for tax in rf_models::taxonomies::get_object_taxonomies_objects(ctx, &ot) {
        if !tax.show_ui || tax.meta_box_cb == json!(false) {
            continue;
        }
        let id = if tax.hierarchical { format!("{}div", tax.name) } else { format!("tagsdiv-{}", tax.name) };
        let label = tax.labels.get("name").cloned().unwrap_or_default();
        let cb_id = if tax.hierarchical { "categorydiv" } else { "tagsdiv" };
        add_meta_box(
            ctx,
            &id,
            Some(&label),
            core_box_callback(cb_id),
            None,
            "side",
            "core",
            json!({"taxonomy": tax.name, "__back_compat_meta_box": true}),
        );
    }
    if supports("page-attributes") || !crate::post_helpers::get_page_templates(ctx, Some(post), &post_type).is_empty() {
        add_core_box(ctx, "pageparentdiv", &pto_label(ctx, &post_type, "attributes"), "side", "core", bc.clone());
    }
    if thumbnail_support && can(ctx, "upload_files") {
        add_core_box(ctx, "postimagediv", &esc_html(ctx, &pto_label(ctx, &post_type, "featured_image")), "side", "low", bc.clone());
    }
    if supports("excerpt") {
        add_core_box(ctx, "postexcerpt", &__(ctx, "Excerpt"), "normal", "core", bc.clone());
    }
    if supports("trackbacks") {
        add_core_box(ctx, "trackbacksdiv", &__(ctx, "Send Trackbacks"), "normal", "core", bc.clone());
    }
    if supports("custom-fields") {
        let enabled = truthy(&rf_models::users::get_user_meta(ctx, current_user_id(ctx), "enable_custom_fields", true));
        add_core_box(
            ctx,
            "postcustom",
            &__(ctx, "Custom Fields"),
            "normal",
            "core",
            json!({"__back_compat_meta_box": !enabled, "__block_editor_compatible_meta_box": true}),
        );
    }
    if rf_core::hooks::has_action(ctx, "dbx_post_advanced") {
        do_action(ctx, "dbx_post_advanced", &[post.to_value()]);
    }
    if rf_models::comments::comments_open(ctx, post.id)? || rf_models::comments::pings_open(ctx, post.id)? || supports("comments") {
        add_core_box(ctx, "commentstatusdiv", &__(ctx, "Discussion"), "normal", "core", bc.clone());
    }
    let mut statuses = rf_models::post_types::get_post_stati(ctx, &json!({"public": true}), "and");
    if statuses.is_empty() {
        statuses.push("publish".into());
    }
    statuses.push("private".into());
    let status = rf_models::posts::get_post_status(ctx, post.id).ok().flatten().unwrap_or_default();
    if statuses.contains(&status)
        && (rf_models::comments::comments_open(ctx, post.id)? || rf_models::comments::pings_open(ctx, post.id)? || post.comment_count > 0 || supports("comments"))
    {
        add_core_box(ctx, "commentsdiv", &__(ctx, "Comments"), "normal", "core", bc.clone());
    }
    if !(status == "pending" && !can(ctx, &pto_cap(ctx, &post_type, "publish_posts"))) {
        add_core_box(ctx, "slugdiv", &__(ctx, "Slug"), "normal", "core", bc.clone());
    }
    if supports("author") && can(ctx, &pto_cap(ctx, &post_type, "edit_others_posts")) {
        add_core_box(ctx, "authordiv", &__(ctx, "Author"), "normal", "core", bc);
    }
    let pv = post.to_value();
    do_action(ctx, "add_meta_boxes", &[json!(post_type), pv.clone()]);
    do_action(ctx, &format!("add_meta_boxes_{post_type}"), std::slice::from_ref(&pv));
    for c in ["normal", "advanced", "side"] {
        do_action(ctx, "do_meta_boxes", &[json!(post_type), json!(c), pv.clone()]);
    }
    Ok(())
}

/// `the_block_editor_meta_box_post_form_hidden_fields( $post )`.
pub fn the_block_editor_meta_box_post_form_hidden_fields(ctx: &Ctx, post: &Post) {
    let mut form_extra = String::new();
    if post.post_status == "auto-draft" {
        form_extra.push_str("<input type='hidden' id='auto_draft' name='auto_draft' value='1' />");
    }
    form_extra.push_str(&format!("<input type='hidden' id='post_ID' name='post_ID' value='{}' />", post.id));
    let referer = rf_auth::nonces::wp_get_referer(ctx);
    e(ctx, &wp_nonce_field(ctx, &format!("update-post_{}", post.id), "_wpnonce", true));
    let pv = post.to_value();
    let classic = ctx.capture(|| {
        do_action(ctx, "edit_form_after_title", std::slice::from_ref(&pv));
        do_action(ctx, "edit_form_advanced", std::slice::from_ref(&pv));
    });
    let hidden = regex::Regex::new(r#"\stype=['"]hidden['"]\s"#).expect("regex");
    let tag = regex::Regex::new(r"<[^>]*>").expect("regex");
    for m in tag.find_iter(&classic) {
        let el = m.as_str();
        if el.starts_with("<input ") && hidden.is_match(el) {
            e(ctx, el);
        }
    }
    e(ctx, &format!(
        "\t<input type=\"hidden\" id=\"user-id\" name=\"user_ID\" value=\"{}\" />\n\t<input type=\"hidden\" id=\"hiddenaction\" name=\"action\" value=\"editpost\" />\n\t<input type=\"hidden\" id=\"originalaction\" name=\"originalaction\" value=\"editpost\" />\n\t<input type=\"hidden\" id=\"post_type\" name=\"post_type\" value=\"{}\" />\n\t<input type=\"hidden\" id=\"original_post_status\" name=\"original_post_status\" value=\"{}\" />\n\t<input type=\"hidden\" id=\"referredby\" name=\"referredby\" value=\"{}\" />\n\n\t",
        current_user_id(ctx),
        esc_attr(ctx, &post.post_type),
        esc_attr(ctx, &post.post_status),
        referer.map(|r| esc_url(ctx, &r)).unwrap_or_default()
    ));
    if rf_models::posts::get_post_status(ctx, post.id).ok().flatten().as_deref() != Some("draft") {
        e(ctx, &rf_auth::nonces::wp_original_referer_field(ctx, "previous"));
    }
    e(ctx, &form_extra);
    e(ctx, &wp_nonce_field(ctx, "meta-box-order", "meta-box-order-nonce", false));
    e(ctx, &wp_nonce_field(ctx, "closedpostboxes", "closedpostboxesnonce", false));
    e(ctx, &wp_nonce_field(ctx, "samplepermalink", "samplepermalinknonce", false));
    do_action(ctx, "block_editor_meta_box_hidden_fields", &[pv]);
}

/// `the_block_editor_meta_boxes()`.
pub fn the_block_editor_meta_boxes(ctx: &Ctx, post: &Post) {
    use rf_admin::template::MetaBoxes;
    let screen = rf_admin::screen::get_current_screen(ctx);
    let screen_id = screen.as_ref().map(|s| s.borrow().id.clone()).unwrap_or_default();
    let original = ctx.st::<MetaBoxes>().borrow().pages.clone();
    if rf_core::hooks::has_filter(ctx, "filter_block_editor_meta_boxes") {
        // The filter sees and returns `$wp_meta_boxes` as box ids → titles (callbacks stay).
        let as_value = |pages: &indexmap::IndexMap<String, rf_admin::template::ContextBoxes>| -> Value {
            let mut out = Map::new();
            for (page, ctxs) in pages {
                let mut cm = Map::new();
                for (c, prios) in ctxs {
                    let mut pm = Map::new();
                    for (p, boxes) in prios {
                        let mut bm = Map::new();
                        for (id, b) in boxes {
                            bm.insert(id.clone(), b.as_ref().map(|b| json!({"id": b.id, "title": b.title, "args": b.args})).unwrap_or(json!(false)));
                        }
                        pm.insert(p.clone(), Value::Object(bm));
                    }
                    cm.insert(c.clone(), Value::Object(pm));
                }
                out.insert(page.clone(), Value::Object(cm));
            }
            Value::Object(out)
        };
        let filtered = apply_filters(ctx, "filter_block_editor_meta_boxes", as_value(&original), &[]);
        let st = ctx.st::<MetaBoxes>();
        let mut st = st.borrow_mut();
        for (page, ctxs) in st.pages.iter_mut() {
            for (c, prios) in ctxs.iter_mut() {
                for (p, boxes) in prios.iter_mut() {
                    boxes.retain(|id, _| filtered.pointer(&format!("/{page}/{c}/{p}/{id}")).is_some());
                }
            }
        }
    }
    let locations = ["side", "normal", "advanced"];
    e(ctx, "\t<form class=\"metabox-base-form\">\n\t");
    the_block_editor_meta_box_post_form_hidden_fields(ctx, post);
    e(ctx, &format!(
        "\t</form>\n\t<form id=\"toggle-custom-fields-form\" method=\"post\" action=\"{}\">\n\t\t{}\t\t<input type=\"hidden\" name=\"action\" value=\"toggle-custom-fields\" />\n\t</form>\n\t",
        esc_url(ctx, &admin_url(ctx, "post.php")),
        wp_nonce_field(ctx, "toggle-custom-fields", "toggle-custom-fields-nonce", true)
    ));
    let pv = post.to_value();
    for loc in locations {
        e(ctx, &format!(
            "\t\t<form class=\"metabox-location-{}\" onsubmit=\"return false;\">\n\t\t\t<div id=\"poststuff\" class=\"sidebar-open\">\n\t\t\t\t<div id=\"postbox-container-2\" class=\"postbox-container\">\n\t\t\t\t\t",
            esc_attr(ctx, loc)
        ));
        rf_admin::template::do_meta_boxes(ctx, screen.as_ref(), loc, &pv);
        e(ctx, "\t\t\t\t</div>\n\t\t\t</div>\n\t\t</form>\n\t");
    }
    e(ctx, "\t");
    let mut per_location = Map::new();
    let boxes = ctx.st::<MetaBoxes>().borrow().pages.get(&screen_id).cloned().unwrap_or_default();
    for loc in locations {
        let mut list = Vec::new();
        if let Some(prios) = boxes.get(loc) {
            for prio in ["high", "sorted", "core", "default", "low"] {
                let Some(bs) = prios.get(prio) else { continue };
                for b in bs.values().flatten() {
                    if b.title.is_empty() || b.args.get("__back_compat_meta_box").is_some_and(truthy) {
                        continue;
                    }
                    list.push(json!({"id": b.id, "title": b.title}));
                }
            }
        }
        per_location.insert(loc.into(), Value::Array(list));
    }
    let script = format!(
        "window._wpLoadBlockEditor.then( function() {{\n\t\twp.data.dispatch( 'core/edit-post' ).setAvailableMetaBoxesPerLocation( {} );\n\t}} );",
        json_hex_tag(&Value::Object(per_location))
    );
    wp_add_inline_script(ctx, "wp-edit-post", &script, "after");
    if rf_assets::scripts::wp_script_is(ctx, "wp-edit-post", "done") {
        e(ctx, &format!("<script>\n{}\n</script>\n", script.trim()));
    }
    if truthy(&rf_models::users::get_user_meta(ctx, current_user_id(ctx), "enable_custom_fields", true)) {
        let script = format!(
            "( function( $ ) {{\n\t\t\tif ( $('#postcustom').length ) {{\n\t\t\t\t$( '#the-list' ).wpList( {{\n\t\t\t\t\taddBefore: function( s ) {{\n\t\t\t\t\t\ts.data += '&post_id={}';\n\t\t\t\t\t\treturn s;\n\t\t\t\t\t}},\n\t\t\t\t\taddAfter: function() {{\n\t\t\t\t\t\t$('table#list-table').show();\n\t\t\t\t\t}}\n\t\t\t\t}});\n\t\t\t}}\n\t\t}} )( jQuery );",
            post.id
        );
        wp_enqueue_script_handle(ctx, "wp-lists");
        wp_add_inline_script(ctx, "wp-lists", &script, "after");
    }
    wp_add_inline_script(ctx, "heartbeat", HEARTBEAT_NONCES_JS, "after");
    ctx.st::<MetaBoxes>().borrow_mut().pages = original;
}

const HEARTBEAT_NONCES_JS: &str = "( function( $ ) {
		var check, timeout;

		function schedule() {
			check = false;
			window.clearTimeout( timeout );
			timeout = window.setTimeout( function() { check = true; }, 300000 );
		}

		$( document ).on( 'heartbeat-send.wp-refresh-nonces', function( e, data ) {
			var post_id, $authCheck = $( '#wp-auth-check-wrap' );

			if ( check || ( $authCheck.length && ! $authCheck.hasClass( 'hidden' ) ) ) {
				if ( ( post_id = $( '#post_ID' ).val() ) && $( '#_wpnonce' ).val() ) {
					data['wp-refresh-metabox-loader-nonces'] = {
						post_id: post_id
					};
				}
			}
		}).on( 'heartbeat-tick.wp-refresh-nonces', function( e, data ) {
			var nonces = data['wp-refresh-metabox-loader-nonces'];

			if ( nonces ) {
				if ( nonces.replace ) {
					if ( nonces.replace.metabox_loader_nonce && window._wpMetaBoxUrl && wp.url ) {
						window._wpMetaBoxUrl= wp.url.addQueryArgs( window._wpMetaBoxUrl, { 'meta-box-loader-nonce': nonces.replace.metabox_loader_nonce } );
					}

					if ( nonces.replace._wpnonce ) {
						$( '#_wpnonce' ).val( nonces.replace._wpnonce );
					}
				}
			}
		}).ready( function() {
			schedule();
		});
	} )( jQuery );";

// ---------------------------------------------------------------------------------------
// edit-form-blocks.php
// ---------------------------------------------------------------------------------------

/// `edit-form-blocks.php` up to and including the page body (the caller prints the footer).
pub fn edit_form_blocks(ctx: &Ctx, post: &Post, title: &str) -> RfResult<()> {
    let ectx = BlockEditorContext::for_post(post);
    let screen = rf_admin::screen::get_current_screen(ctx);
    if let Some(s) = &screen {
        s.borrow_mut().set_block_editor(true);
    }
    add_filter(ctx, "admin_body_class", "edit-form-blocks::is-fullscreen-mode", 10, |_, v, _| {
        json!(format!("{} is-fullscreen-mode", to_php_string(&v)))
    });
    rf_core::hooks::remove_filter(ctx, "admin_print_scripts", "print_emoji_detection_script", None);
    add_filter(ctx, "screen_options_show_screen", "__return_false", 10, |_, _, _| json!(false));
    wp_enqueue_script_handle(ctx, "heartbeat");
    wp_enqueue_script_handle(ctx, "wp-edit-post");
    let post_type = post.post_type.clone();
    let rest_path = rf_rest::api::rest_get_route_for_post_obj(ctx, post);
    let active_theme = rf_core::bloginfo::get_stylesheet(ctx);
    let gs_context = if can(ctx, "edit_theme_options") { "edit" } else { "view" };
    let mut lookup = if post_type == "page" { "page".to_string() } else { format!("single-{post_type}") };
    if !post.post_name.is_empty() {
        lookup.push('-');
        lookup.push_str(&post.post_name);
    }
    let items = |pt: &str| rf_rest::api::rest_get_route_for_post_type_items(ctx, pt);
    let gs_id = rf_themejson::resolver::get_user_global_styles_post_id(ctx).unwrap_or(0);
    let mut paths = vec![
        json!("/wp/v2/types?context=view"),
        json!("/wp/v2/taxonomies?context=view"),
        json!(add_query_arg(&[("context", Some("edit"))], &rest_path)),
        json!(format!("/wp/v2/types/{post_type}?context=edit")),
        json!("/wp/v2/users/me"),
        json!([items("attachment"), "OPTIONS"]),
        json!([items("page"), "OPTIONS"]),
        json!([items("wp_block"), "OPTIONS"]),
        json!([items("wp_template"), "OPTIONS"]),
        json!(format!("{rest_path}/autosaves?context=edit")),
        json!("/wp/v2/settings"),
        json!(["/wp/v2/settings", "OPTIONS"]),
        json!(format!("/wp/v2/global-styles/themes/{active_theme}?context=view")),
        json!(format!("/wp/v2/global-styles/themes/{active_theme}/variations?context=view")),
        json!("/wp/v2/themes?context=edit&status=active"),
        json!([format!("/wp/v2/global-styles/{gs_id}"), "OPTIONS"]),
        json!(format!("/wp/v2/global-styles/{gs_id}?context={gs_context}")),
        json!("/wp/v2/block-patterns/categories"),
        json!("/?_fields=description,gmt_offset,home,image_max_bit_depth,image_sizes,image_size_threshold,image_strip_meta,name,site_icon,site_icon_url,site_logo,timezone_string,url,page_for_posts,page_on_front,show_on_front"),
        json!(add_query_arg(&[("slug", Some(&lookup))], "/wp/v2/templates/lookup")),
        json!("/wp/v2/templates/lookup?slug=front-page"),
        json!("/wp/v2/taxonomies?context=edit"),
        json!([items(&post_type), "OPTIONS"]),
    ];
    if rf_models::post_types::post_type_supports(ctx, &post_type, "author") && post.post_author > 0 {
        paths.push(json!(format!("/wp/v2/users/{}?context=view&_fields=id,name", post.post_author)));
    }
    block_editor_rest_api_preload(ctx, paths, &ectx)?;
    wp_add_inline_script(
        ctx,
        "wp-blocks",
        &format!("wp.blocks.setCategories( {} );", json_hex_tag(&crate::block_editor::get_block_categories(ctx, &ectx))),
        "after",
    );
    let mut initial_edits = Map::new();
    let is_new_post = post.post_status == "auto-draft";
    if is_new_post {
        let supports = |f: &str| rf_models::post_types::post_type_supports(ctx, &post_type, f);
        if supports("title") {
            initial_edits.insert("title".into(), json!(post.post_title));
        }
        if supports("editor") {
            initial_edits.insert("content".into(), json!(post.post_content));
        }
        if supports("excerpt") {
            initial_edits.insert("excerpt".into(), json!(post.post_excerpt));
        }
    }
    wp_add_inline_script(
        ctx,
        "wp-blocks",
        &format!("wp.blocks.unstable__bootstrapServerSideBlockDefinitions({});", json_hex_tag(&get_block_editor_server_block_settings(ctx))),
        "after",
    );
    let sources = rf_blocks::bindings::get_all_registered_block_bindings_sources(ctx);
    if !sources.is_empty() {
        let list: Vec<Value> = sources
            .iter()
            .map(|s| json!({"name": s.name, "label": s.label, "usesContext": s.uses_context.clone().map(|u| json!(u)).unwrap_or(Value::Null)}))
            .collect();
        wp_add_inline_script(
            ctx,
            "wp-blocks",
            &format!("for ( const source of {} ) {{ wp.blocks.registerBlockBindingsSource( source ); }}", json_hex_tag(&Value::Array(list))),
            "after",
        );
    }
    let nonce = wp_create_nonce(ctx, "meta-box-loader");
    let meta_box_url = add_query_arg(
        &[
            ("post", Some(&post.id.to_string())),
            ("action", Some("edit")),
            ("meta-box-loader", Some("1")),
            ("meta-box-loader-nonce", Some(&nonce)),
        ],
        &admin_url(ctx, "post.php"),
    );
    wp_add_inline_script(ctx, "wp-editor", &format!("var _wpMetaBoxUrl = {};", json_hex_tag(&json!(meta_box_url))), "before");
    wp_add_inline_script(ctx, "heartbeat", "jQuery( function() {\n\t\twp.heartbeat.interval( 10 );\n\t} );", "after");
    let templates = rf_theme::wp_get_theme(ctx, "", "").get_page_templates(ctx, Some(post), &post_type);
    let available_templates = if templates.is_empty() {
        json!([])
    } else {
        let mut m = Map::new();
        m.insert(
            String::new(),
            json!(apply_filters_str(ctx, "default_page_template_title", __(ctx, "Default template"), &[json!("rest-api")])),
        );
        for (k, v) in templates {
            m.insert(k, json!(v));
        }
        Value::Object(m)
    };
    let lock_details = if let Some(uid) = rf_models::posts::extras::wp_check_post_lock(ctx, post.id)? {
        let locked = apply_filters_bool(ctx, "show_post_locked_dialog", true, &[post.to_value(), json!(uid)]);
        let mut user_details = Value::Null;
        if locked {
            let name = rf_models::users::get_userdata(ctx, uid)?.map(|u| u.display_name).unwrap_or_default();
            let mut d = json!({"name": name});
            if truthy(&rf_core::options::get_option(ctx, "show_avatars")) {
                let url = rf_rewrite::avatar::get_avatar_url(ctx, &rf_rewrite::avatar::AvatarSubject::Id(uid), &json!({"size": 128}));
                d["avatar"] = url.map(Value::String).unwrap_or(json!(false));
            }
            user_details = d;
        }
        json!({"isLocked": locked, "user": user_details})
    } else {
        let active = crate::post_helpers::wp_set_post_lock(ctx, post.id).map(|(t, u)| json!(esc_attr(ctx, &format!("{t}:{u}")))).unwrap_or(json!(false));
        json!({"isLocked": false, "activePostLock": active})
    };
    let body_placeholder = apply_filters_str(ctx, "write_your_story", __(ctx, "Type / to choose a block"), &[post.to_value()]);
    let autosave_interval = ctx.constant("AUTOSAVE_INTERVAL").map(|v| value_intval(&v)).unwrap_or(60);
    let mut settings = Map::new();
    settings.insert("availableTemplates".into(), available_templates);
    settings.insert("disablePostFormats".into(), json!(!rf_theme::supports::current_theme_supports(ctx, "post-formats", &[])));
    settings.insert("titlePlaceholder".into(), json!(apply_filters_str(ctx, "enter_title_here", __(ctx, "Add title"), &[post.to_value()])));
    settings.insert("bodyPlaceholder".into(), json!(body_placeholder));
    settings.insert("autosaveInterval".into(), json!(autosave_interval));
    settings.insert("richEditingEnabled".into(), json!(rf_models::posts::user_can_richedit(ctx)));
    settings.insert("postLock".into(), lock_details);
    settings.insert(
        "postLockUtils".into(),
        json!({
            "nonce": wp_create_nonce(ctx, &format!("lock-post_{}", post.id)),
            "unlockNonce": wp_create_nonce(ctx, &format!("update-post_{}", post.id)),
            "ajaxUrl": admin_url(ctx, "admin-ajax.php"),
        }),
    );
    settings.insert("supportsLayout".into(), json!(rf_themejson::theme_env::wp_theme_has_theme_json(ctx)));
    let supports_template_mode = rf_theme::supports::current_theme_supports(ctx, "block-templates", &[]);
    settings.insert("supportsTemplateMode".into(), json!(supports_template_mode));
    settings.insert(
        "enableCustomFields".into(),
        json!(truthy(&rf_models::users::get_user_meta(ctx, current_user_id(ctx), "enable_custom_fields", true))),
    );
    let patterns: Vec<Value> = rf_blocks::patterns::get_all_registered_block_patterns(ctx, true).into_iter().map(Value::Object).collect();
    let cats: Vec<Value> = rf_blocks::patterns::get_all_registered_block_pattern_categories(ctx, true).into_iter().map(Value::Object).collect();
    settings.insert("__experimentalAdditionalBlockPatterns".into(), Value::Array(patterns));
    settings.insert("__experimentalAdditionalBlockPatternCategories".into(), Value::Array(cats));
    if let Some(autosave) = rf_models::revisions::wp_get_post_autosave(ctx, post.id, 0)? {
        let ts = |d: &str| rf_l10n::mysql2date(ctx, "U", d, false).map(|s| rf_core::php::intval(&s)).unwrap_or(0);
        if ts(&autosave.post_modified_gmt) > ts(&post.post_modified_gmt) {
            settings.insert("autosave".into(), json!({"editLink": get_edit_post_link(ctx, autosave.id, "display")}));
        } else {
            rf_models::revisions::wp_delete_post_revision(ctx, autosave.id)?;
        }
    }
    let pto = rf_models::post_types::get_post_type_object(ctx, &post_type).cloned();
    if let Some(pto) = &pto
        && truthy(&pto.template) {
            settings.insert("template".into(), pto.template.clone());
            settings.insert("templateLock".into(), if truthy(&pto.template_lock) { pto.template_lock.clone() } else { json!(false) });
        }
    if is_new_post && !settings.contains_key("template") && post_type == "post"
        && let Some(fmt) = rf_models::posts::formats::get_post_format(ctx, post.id)?
            && ["audio", "gallery", "image", "quote", "video"].contains(&fmt.as_str()) {
                settings.insert("template".into(), json!([[format!("core/{fmt}")]]));
            }
    if rf_theme::wp_is_block_theme(ctx) && supports_template_mode {
        settings.insert("defaultTemplatePartAreas".into(), Value::Array(rf_theme::block_templates::get_allowed_block_template_part_areas(ctx)));
    }
    rf_media::js::wp_enqueue_media(ctx, Some(post.id))?;
    rf_assets::default_packages::wp_tinymce_inline_scripts(ctx);
    crate::block_editor::wp_enqueue_editor(ctx);
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-edit-post");
    do_action(ctx, "enqueue_block_editor_assets", &[]);
    register_and_do_post_meta_boxes(ctx, post)?;
    let screen_id = screen.as_ref().map(|s| s.borrow().id.clone()).unwrap_or_default();
    let has_postcustom = rf_admin::template::meta_boxes_for(ctx, &screen_id)
        .and_then(|b| b.get("normal").and_then(|n| n.get("core")).and_then(|c| c.get("postcustom")).map(|b| b.is_some()))
        .unwrap_or(false);
    if !has_postcustom {
        settings.shift_remove("enableCustomFields");
    }
    let settings = crate::block_editor::get_block_editor_settings(ctx, settings, &ectx);
    let script = format!(
        "( function() {{\n\twindow._wpLoadBlockEditor = new Promise( function( resolve ) {{\n\t\twp.domReady( function() {{\n\t\t\tresolve( wp.editPost.initializeEditor( 'editor', \"{}\", {}, {}, {} ) );\n\t\t}} );\n\t}} );\n}} )();",
        post_type,
        post.id,
        json_hex_tag(&Value::Object(settings)),
        json_hex_tag(&Value::Object(initial_edits))
    );
    wp_add_inline_script(ctx, "wp-edit-post", &script, "after");
    if value_intval(&rf_core::options::get_option(ctx, "page_for_posts")) == post.id as i64 {
        rf_core::hooks::add_action(ctx, "admin_enqueue_scripts", "_wp_block_editor_posts_page_notice", 10, |ctx, _| {
            wp_block_editor_posts_page_notice(ctx);
        });
    }
    admin_header(ctx)?;
    e(ctx, &format!(
        "\n<div class=\"block-editor\">\n\t<h1 class=\"screen-reader-text hide-if-no-js\">{t}</h1>\n\t<div id=\"editor\" class=\"block-editor__container hide-if-no-js\"></div>\n\t<div id=\"metaboxes\" class=\"hidden\">\n\t\t",
        t = esc_html(ctx, title)
    ));
    the_block_editor_meta_boxes(ctx, post);
    e(ctx, &format!("\t</div>\n\n\t\t<div class=\"wrap hide-if-js block-editor-no-js\">\n\t\t<h1 class=\"wp-heading-inline\">{}</h1>\n\t\t", esc_html(ctx, title)));
    let installed = ctx.cfg().web_root.join("wp-content/plugins/classic-editor/classic-editor.php").exists();
    let message = if installed {
        let url = wp_nonce_url(ctx, "plugins.php?action=activate&amp;plugin=classic-editor/classic-editor.php", "activate-plugin_classic-editor/classic-editor.php");
        sprintf(
            &__(ctx, "The block editor requires JavaScript. Please enable JavaScript in your browser settings, or activate the <a href=\"%s\">Classic Editor plugin</a>."),
            &[&esc_url(ctx, &url)],
        )
    } else {
        let url = wp_nonce_url(ctx, &self_admin_url(ctx, "update.php?action=install-plugin&plugin=classic-editor"), "install-plugin_classic-editor");
        sprintf(
            &__(ctx, "The block editor requires JavaScript. Please enable JavaScript in your browser settings, or install the <a href=\"%s\">Classic Editor plugin</a>."),
            &[&esc_url(ctx, &url)],
        )
    };
    let message = apply_filters_str(ctx, "block_editor_no_javascript_message", message, &[post.to_value(), json!(installed)]);
    rf_admin::template::wp_admin_notice(ctx, &message, &rf_admin::template::NoticeArgs { kind: "error".into(), ..Default::default() });
    e(ctx, "\t</div>\n</div>\n");
    Ok(())
}

/// `_wp_block_editor_posts_page_notice()`.
fn wp_block_editor_posts_page_notice(ctx: &Ctx) {
    let msg = __(ctx, "You are currently editing the page that shows your latest posts.");
    wp_add_inline_script(
        ctx,
        "wp-notices",
        &format!("wp.data.dispatch( \"core/notices\" ).createWarningNotice( \"{msg}\", {{ isDismissible: false }} )"),
        "after",
    );
}

// ---------------------------------------------------------------------------------------
// Sample permalinks.
// ---------------------------------------------------------------------------------------

fn untrailingslashit(s: &str) -> String {
    s.trim_end_matches(['/', '\\']).to_string()
}

/// `get_sample_permalink( $post, $title, $name )` → `[ permalink, post_name ]`.
pub fn get_sample_permalink(ctx: &Ctx, post_id: u64, title: Option<&str>, name: Option<&str>) -> RfResult<(String, String)> {
    let Some(mut p) = get_post(ctx, post_id) else { return Ok((String::new(), String::new())) };
    let hierarchical = rf_models::post_types::get_post_type_object(ctx, &p.post_type).is_some_and(|t| t.hierarchical);
    if ["auto-draft", "draft", "pending", "future"].contains(&p.post_status.as_str()) {
        p.post_status = "publish".into();
        let base = if p.post_name.is_empty() { p.post_title.clone() } else { p.post_name.clone() };
        p.post_name = rf_formatting::sanitize::sanitize_title(ctx, &base, &p.id.to_string(), "save");
    }
    if let Some(n) = name {
        let base = if n.is_empty() { title.unwrap_or_default().to_string() } else { n.to_string() };
        p.post_name = rf_formatting::sanitize::sanitize_title(ctx, &base, &p.id.to_string(), "save");
    }
    p.post_name = rf_models::posts::insert::wp_unique_post_slug(ctx, &p.post_name, p.id, &p.post_status, &p.post_type, p.post_parent)?;
    let mut permalink = rf_rewrite::links::get_permalink(ctx, rf_rewrite::links::PostArg::Post(&p), true).unwrap_or_default();
    permalink = permalink.replace(&format!("%{}%", p.post_type), "%pagename%");
    if hierarchical {
        let mut uri = rf_models::posts::query::get_page_uri(ctx, p.id)?.unwrap_or_default();
        if !uri.is_empty() {
            uri = untrailingslashit(&uri);
            uri = match uri.rfind('/') {
                Some(i) => uri[..=i].to_string(),
                None => String::new(),
            };
            uri = untrailingslashit(&uri);
        }
        let mut uri = apply_filters_str(ctx, "editable_slug", uri, &[p.to_value()]);
        if !uri.is_empty() {
            uri.push('/');
        }
        permalink = permalink.replace("%pagename%", &format!("{uri}%pagename%"));
    }
    let slug = apply_filters_str(ctx, "editable_slug", p.post_name.clone(), &[p.to_value()]);
    let original = get_post(ctx, post_id).unwrap_or(p);
    let v = apply_filters(
        ctx,
        "get_sample_permalink",
        json!([permalink, slug]),
        &[json!(post_id), title.map(|t| json!(t)).unwrap_or(Value::Null), name.map(|n| json!(n)).unwrap_or(Value::Null), original.to_value()],
    );
    Ok((vs(v.get(0)), vs(v.get(1))))
}

/// `get_sample_permalink_html( $post, $new_title, $new_slug )`.
pub fn get_sample_permalink_html(ctx: &Ctx, post_id: u64, new_title: Option<&str>, new_slug: Option<&str>) -> RfResult<String> {
    let Some(p) = get_post(ctx, post_id) else { return Ok(String::new()) };
    let (permalink, post_name) = get_sample_permalink(ctx, p.id, new_title, new_slug)?;
    let mut view_link: Option<String> = None;
    let mut preview_target = String::new();
    if can_id(ctx, "read_post", p.id) {
        if p.post_status == "draft" || p.post_name.is_empty() {
            view_link = Some(rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Post(&p), &[], "").unwrap_or_default());
            preview_target = format!(" target='wp-preview-{}'", p.id);
        } else if p.post_status == "publish" || p.post_type == "attachment" {
            view_link = Some(get_permalink(ctx, p.id));
        } else {
            view_link = Some(permalink.replace("%pagename%", &p.post_name).replace("%postname%", &p.post_name));
        }
    }
    let mut out = format!("<strong>{}</strong>\n", __(ctx, "Permalink:"));
    if !permalink.contains("%postname%") && !permalink.contains("%pagename%") {
        match &view_link {
            Some(l) => {
                let display = rf_core::util::urldecode(l);
                out.push_str(&format!("<a id=\"sample-permalink\" href=\"{}\"{preview_target}>{}</a>\n", esc_url(ctx, l), esc_html(ctx, &display)));
            }
            None => out.push_str(&format!("<span id=\"sample-permalink\">{permalink}</span>\n")),
        }
        if !truthy(&rf_core::options::get_option(ctx, "permalink_structure"))
            && can(ctx, "manage_options")
            && !(opt(ctx, "show_on_front") == "page" && value_intval(&rf_core::options::get_option(ctx, "page_on_front")) == p.id as i64)
        {
            out.push_str(&format!(
                "<span id=\"change-permalinks\"><a href=\"options-permalink.php\" class=\"button button-small\">{}</a></span>\n",
                __(ctx, "Change Permalink Structure")
            ));
        }
    } else {
        let chars: Vec<char> = post_name.chars().collect();
        let abridged = if chars.len() > 34 {
            format!("{}&hellip;{}", chars[..16].iter().collect::<String>(), chars[chars.len() - 16..].iter().collect::<String>())
        } else {
            post_name.clone()
        };
        let name_html = format!("<span id=\"editable-post-name\">{}</span>", esc_html(ctx, &abridged));
        let display = esc_html(ctx, &rf_core::util::urldecode(&permalink)).replace("%pagename%", &name_html).replace("%postname%", &name_html);
        out.push_str(&format!(
            "<span id=\"sample-permalink\"><a href=\"{}\"{preview_target}>{display}</a></span>\n",
            esc_url(ctx, view_link.as_deref().unwrap_or(""))
        ));
        out.push_str("&lrm;");
        out.push_str(&format!(
            "<span id=\"edit-slug-buttons\"><button type=\"button\" class=\"edit-slug button button-small hide-if-no-js\" aria-label=\"{}\">{}</button></span>\n",
            __(ctx, "Edit permalink"),
            __(ctx, "Edit")
        ));
        out.push_str(&format!("<span id=\"editable-post-name-full\">{}</span>\n", esc_html(ctx, &post_name)));
    }
    Ok(apply_filters_str(
        ctx,
        "get_sample_permalink_html",
        out,
        &[json!(p.id), new_title.map(|t| json!(t)).unwrap_or(Value::Null), new_slug.map(|t| json!(t)).unwrap_or(Value::Null), p.to_value()],
    ))
}

/// `wp_ajax_sample_permalink()`.
pub fn wp_ajax_sample_permalink(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "samplepermalink", Some("samplepermalinknonce"), true)?;
    let ajax_die = |ctx: &Ctx, m: &str| rf_auth::die::wp_die(ctx, m, "", rf_auth::die::DieArgs::default());
    let post_id = post(ctx, "post_id").map(|v| rf_core::php::intval(&v)).unwrap_or(0);
    if post_id == 0 {
        return Err(ajax_die(ctx, ""));
    }
    if !can_id(ctx, "edit_post", post_id.max(0) as u64) {
        return Err(ajax_die(ctx, "-1"));
    }
    let title = post(ctx, "new_title").unwrap_or_default();
    let slug = post(ctx, "new_slug");
    let html = get_sample_permalink_html(ctx, post_id.max(0) as u64, Some(&title), slug.as_deref())?;
    Err(ajax_die(ctx, &html))
}
