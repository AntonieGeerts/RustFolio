//! Global admin hooks of wp-admin/includes/admin-filters.php that belong to post editing:
//! the post-lock / autosave heartbeat filters of wp-admin/includes/misc.php
//! (`wp_check_locked_posts()`, `wp_refresh_post_lock()`, `heartbeat_autosave()` +
//! `wp_autosave()`, `wp_refresh_post_nonces()`, `wp_refresh_metabox_loader_nonces()`),
//! `WP_Privacy_Policy_Content::notice()` on `admin_notices`, and the position of
//! `_wp_footer_scripts` on `admin_print_footer_scripts` (after the script-module printers
//! added by `WP_Script_Modules::add_hooks()`, as admin-filters.php is loaded after
//! `after_setup_theme`).

use crate::util::*;
use rf_core::hooks::Hooks;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, WpError, json};

/// A filter `$response` (PHP `array()`) as an assoc array.
fn assoc(v: Value) -> Value {
    match v {
        Value::Array(a) if a.is_empty() => Value::Object(Map::new()),
        Value::Array(a) => Value::Object(a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect()),
        Value::Null => Value::Object(Map::new()),
        v => v,
    }
}

fn absint(v: Option<&Value>) -> u64 {
    rf_core::php::absint(v.unwrap_or(&Value::Null))
}

fn avatar_url(ctx: &Ctx, uid: u64, size: i64) -> Value {
    rf_rewrite::avatar::get_avatar_url(ctx, &rf_rewrite::avatar::AvatarSubject::Id(uid), &json!({"size": size})).map(Value::String).unwrap_or(json!(false))
}

/// `wp_check_locked_posts( $response, $data, $screen_id )`.
pub fn wp_check_locked_posts(ctx: &Ctx, response: Value, data: &Value) -> Value {
    let mut checked = Map::new();
    let keys: Vec<Value> = match data.get("wp-check-locked-posts") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        _ => Vec::new(),
    };
    for key in keys {
        let key = to_php_string(&key);
        let post_id = rf_core::php::absint(&json!(key.get(5..).unwrap_or("")));
        if post_id == 0 {
            continue;
        }
        let Some(uid) = rf_models::posts::extras::wp_check_post_lock(ctx, post_id).ok().flatten() else { continue };
        if let Some(user) = rf_models::users::get_userdata(ctx, uid).ok().flatten()
            && can_id(ctx, "edit_post", post_id)
        {
            let mut send = json!({
                "name": user.display_name,
                "text": sprintf(&__(ctx, "%s is currently editing"), &[&user.display_name]),
            });
            if truthy(&rf_core::options::get_option(ctx, "show_avatars")) {
                send["avatar_src"] = avatar_url(ctx, user.id, 18);
                send["avatar_src_2x"] = avatar_url(ctx, user.id, 36);
            }
            checked.insert(key, send);
        }
    }
    if checked.is_empty() {
        return response;
    }
    let mut r = assoc(response);
    r["wp-check-locked-posts"] = Value::Object(checked);
    r
}

/// `wp_refresh_post_lock( $response, $data, $screen_id )`.
pub fn wp_refresh_post_lock(ctx: &Ctx, response: Value, data: &Value) -> Value {
    let Some(received) = data.get("wp-refresh-post-lock") else { return response };
    let post_id = absint(received.get("post_id"));
    if post_id == 0 || !can_id(ctx, "edit_post", post_id) {
        return response;
    }
    let mut send = Map::new();
    let user = match rf_models::posts::extras::wp_check_post_lock(ctx, post_id).ok().flatten() {
        Some(uid) => rf_models::users::get_userdata(ctx, uid).ok().flatten(),
        None => None,
    };
    if let Some(user) = user {
        let mut error = json!({
            "name": user.display_name,
            "text": sprintf(&__(ctx, "%s has taken over and is currently editing."), &[&user.display_name]),
        });
        if truthy(&rf_core::options::get_option(ctx, "show_avatars")) {
            error["avatar_src"] = avatar_url(ctx, user.id, 64);
            error["avatar_src_2x"] = avatar_url(ctx, user.id, 128);
        }
        send.insert("lock_error".into(), error);
    } else if let Some((t, u)) = crate::post_helpers::wp_set_post_lock(ctx, post_id) {
        send.insert("new_lock".into(), json!(format!("{t}:{u}")));
    }
    let mut r = assoc(response);
    r["wp-refresh-post-lock"] = if send.is_empty() { json!([]) } else { Value::Object(send) };
    r
}

/// `wp_refresh_post_nonces( $response, $data, $screen_id )`.
pub fn wp_refresh_post_nonces(ctx: &Ctx, response: Value, data: &Value) -> Value {
    let Some(received) = data.get("wp-refresh-post-nonces") else { return response };
    let mut r = assoc(response);
    r["wp-refresh-post-nonces"] = json!({"check": 1});
    let post_id = absint(received.get("post_id"));
    if post_id == 0 || !can_id(ctx, "edit_post", post_id) {
        return r;
    }
    r["wp-refresh-post-nonces"] = json!({"replace": {
        "getpermalinknonce": wp_create_nonce(ctx, "getpermalink"),
        "samplepermalinknonce": wp_create_nonce(ctx, "samplepermalink"),
        "closedpostboxesnonce": wp_create_nonce(ctx, "closedpostboxes"),
        "_ajax_linking_nonce": wp_create_nonce(ctx, "internal-linking"),
        "_wpnonce": wp_create_nonce(ctx, &format!("update-post_{post_id}")),
    }});
    r
}

/// `wp_refresh_metabox_loader_nonces( $response, $data )`.
pub fn wp_refresh_metabox_loader_nonces(ctx: &Ctx, response: Value, data: &Value) -> Value {
    let Some(received) = data.get("wp-refresh-metabox-loader-nonces").filter(|v| truthy(v)) else { return response };
    let post_id = value_intval(received.get("post_id").unwrap_or(&Value::Null));
    if post_id == 0 || !can_id(ctx, "edit_post", post_id.max(0) as u64) {
        return response;
    }
    let mut r = assoc(response);
    r["wp-refresh-metabox-loader-nonces"] = json!({"replace": {
        "metabox_loader_nonce": wp_create_nonce(ctx, "meta-box-loader"),
        "_wpnonce": wp_create_nonce(ctx, &format!("update-post_{post_id}")),
    }});
    r
}

/// `wp_autosave( $post_data )` → the saved post / autosave ID (0 = nothing saved).
pub fn wp_autosave(ctx: &Ctx, post_data: &Value) -> rf_core::RfResult<Result<u64, WpError>> {
    ctx.define("DOING_AUTOSAVE", json!(true));
    let mut data: Map<String, Value> = post_data.as_object().cloned().unwrap_or_default();
    let post_id = value_intval(data.get("post_id").unwrap_or(&Value::Null));
    data.insert("ID".into(), json!(post_id));
    data.insert("post_ID".into(), json!(post_id));
    let nonce = vs(data.get("_wpnonce"));
    if rf_auth::nonces::wp_verify_nonce(ctx, &nonce, &format!("update-post_{post_id}")).is_none() {
        return Ok(Err(WpError::new("invalid_nonce", __(ctx, "Error while saving."))));
    }
    let post = get_post(ctx, post_id.max(0) as u64);
    let pid = post.as_ref().map(|p| p.id).unwrap_or(0);
    if !can_id(ctx, "edit_post", pid) {
        return Ok(Err(WpError::new("edit_posts", __(ctx, "Sorry, you are not allowed to edit this item."))));
    }
    let status = post.as_ref().map(|p| p.post_status.clone()).unwrap_or_default();
    if status == "auto-draft" {
        data.insert("post_status".into(), json!("draft"));
    }
    if vs(data.get("post_type")) != "page" && data.get("catslist").is_some_and(truthy) {
        let cats: Vec<Value> = vs(data.get("catslist")).split(',').map(|s| json!(s)).collect();
        data.insert("post_category".into(), Value::Array(cats));
    }
    let author = post.as_ref().map(|p| p.post_author).unwrap_or(0);
    if rf_models::posts::extras::wp_check_post_lock(ctx, pid)?.is_none() && current_user_id(ctx) == author && (status == "auto-draft" || status == "draft") {
        Ok(Ok(crate::post_edit::edit_post(ctx, data)?))
    } else {
        crate::post_screen::wp_create_post_autosave(ctx, data)
    }
}

/// `heartbeat_autosave( $response, $data )`.
pub fn heartbeat_autosave(ctx: &Ctx, response: Value, data: &Value) -> Value {
    let Some(autosave) = data.get("wp_autosave").filter(|v| truthy(v)) else { return response };
    let result = match wp_autosave(ctx, autosave) {
        Ok(Err(err)) => json!({"success": false, "message": err.get_error_message()}),
        Ok(Ok(0)) => json!({"success": false, "message": __(ctx, "Error while saving.")}),
        Err(err) => {
            tracing::warn!("heartbeat_autosave: {err:?}");
            json!({"success": false, "message": __(ctx, "Error while saving.")})
        }
        Ok(Ok(_)) => {
            let format = __(ctx, "g:i:s a");
            json!({"success": true, "message": sprintf(&__(ctx, "Draft saved at %s."), &[&rf_l10n::date_i18n(ctx, &format, None, false)])})
        }
    };
    let mut r = assoc(response);
    r["wp_autosave"] = result;
    r
}

/// `WP_Privacy_Policy_Content::notice()` (`admin_notices`).
pub fn privacy_policy_notice(ctx: &Ctx) {
    let Some(post) = rf_query::state::global_post(ctx) else { return };
    if !can(ctx, "manage_privacy_options") {
        return;
    }
    let policy_page_id = value_intval(&rf_core::options::get_option(ctx, "wp_page_for_privacy_policy"));
    if policy_page_id != 0 && get_post(ctx, policy_page_id.max(0) as u64).is_none() {
        if let Err(err) = rf_core::options::update_option(ctx, "wp_page_for_privacy_policy", json!(0), None) {
            tracing::warn!("privacy policy notice: {err:?}");
        }
        return;
    }
    let Some(screen) = rf_admin::screen::get_current_screen(ctx) else { return };
    let (base, block_editor) = {
        let s = screen.borrow();
        (s.base.clone(), s.is_block_editor)
    };
    if base != "post" || policy_page_id != post.id as i64 {
        return;
    }
    let mut message = __(ctx, "Need help putting together your new Privacy Policy page? Check out the guide for recommendations on what content to include, along with policies suggested by your plugins and theme.");
    let url = esc_url(ctx, &admin_url(ctx, "options-privacy.php?tab=policyguide"));
    let label = __(ctx, "View Privacy Policy Guide.");
    if block_editor {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-notices");
        let action = rf_core::util::php_json_encode(&json!({"url": url, "label": label}), rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() });
        rf_assets::scripts::wp_add_inline_script(
            ctx,
            "wp-notices",
            &format!("wp.data.dispatch( \"core/notices\" ).createWarningNotice( \"{message}\", {{ actions: [ {action} ], isDismissible: false }} )"),
            "after",
        );
    } else {
        message.push_str(&format!(" <a href=\"{url}\" target=\"_blank\">{label} <span class=\"screen-reader-text\">{}</span></a>", __(ctx, "(opens in a new tab)")));
        rf_admin::template::wp_admin_notice(
            ctx,
            &message,
            &rf_admin::template::NoticeArgs { kind: "warning".into(), additional_classes: vec!["inline".into(), "wp-pp-notice".into()], ..Default::default() },
        );
    }
}

/// Installs the hooks of this module (boot time).
pub fn register_hooks(h: &mut Hooks) {
    h.add_filter("heartbeat_received", "wp_check_locked_posts", 10, |ctx, v, a| wp_check_locked_posts(ctx, v, a.first().unwrap_or(&Value::Null)));
    h.add_filter("heartbeat_received", "wp_refresh_post_lock", 10, |ctx, v, a| wp_refresh_post_lock(ctx, v, a.first().unwrap_or(&Value::Null)));
    h.add_filter("heartbeat_received", "heartbeat_autosave", 500, |ctx, v, a| heartbeat_autosave(ctx, v, a.first().unwrap_or(&Value::Null)));
    // admin-filters.php order: wp_refresh_post_nonces, wp_refresh_metabox_loader_nonces,
    // then wp_refresh_heartbeat_nonces (rf-admin, re-appended after ours).
    let heartbeat_nonces = h.get_callback("wp_refresh_nonces", "wp_refresh_heartbeat_nonces");
    if let Some((prio, _)) = &heartbeat_nonces {
        h.remove_filter("wp_refresh_nonces", "wp_refresh_heartbeat_nonces", Some(*prio));
    }
    h.add_filter("wp_refresh_nonces", "wp_refresh_post_nonces", 10, |ctx, v, a| wp_refresh_post_nonces(ctx, v, a.first().unwrap_or(&Value::Null)));
    h.add_filter("wp_refresh_nonces", "wp_refresh_metabox_loader_nonces", 10, |ctx, v, a| wp_refresh_metabox_loader_nonces(ctx, v, a.first().unwrap_or(&Value::Null)));
    if let Some((prio, cb)) = heartbeat_nonces {
        h.add_filter_arc("wp_refresh_nonces", "wp_refresh_heartbeat_nonces", prio, cb);
    }
    h.add_action("admin_notices", "WP_Privacy_Policy_Content::notice", 10, |ctx, _| privacy_policy_notice(ctx));
    // `_wp_footer_scripts` is added by admin-filters.php, i.e. after the script-module
    // printers `WP_Script_Modules::add_hooks()` adds on `after_setup_theme`.
    h.add_action("after_setup_theme", "rf_admin_content::footer_scripts_order", 11, |ctx, _| {
        if !ctx.is_admin() {
            return;
        }
        if let Some((prio, cb)) = rf_core::hooks::get_callback(ctx, "admin_print_footer_scripts", "_wp_footer_scripts") {
            rf_core::hooks::remove_filter(ctx, "admin_print_footer_scripts", "_wp_footer_scripts", Some(prio));
            rf_core::hooks::add_filter_arc(ctx, "admin_print_footer_scripts", "_wp_footer_scripts", prio, cb);
        }
    });
}
