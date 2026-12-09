//! Capabilities API (wp-includes/capabilities.php, `WP_User::has_cap()`). OWNER: people agent.
//!
//! `map_meta_cap()` is a complete port of every `switch` case (single site:
//! `is_multisite()` is always false). Object arguments (`...$args`) are passed as
//! [`Value`]s: an ID (number or numeric string) or an object carrying `ID` /
//! `comment_ID` / `term_id`.

use crate::types::{Post, User};
use crate::users::util::{as_str_list, vs};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::options::get_option;
use rf_core::php::{is_numeric, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Value, json};
use serde_json::Map;

/// `(int) $arg` for an object argument (ID, numeric string, or object with an ID property).
pub fn arg_id(v: &Value) -> i64 {
    match v {
        Value::Object(m) => {
            for k in ["ID", "id", "comment_ID", "term_id"] {
                if let Some(x) = m.get(k) {
                    return value_intval(x);
                }
            }
            1
        }
        other => value_intval(other),
    }
}

fn arg_isset(args: &[Value], i: usize) -> bool {
    args.get(i).is_some_and(|v| !v.is_null())
}

fn opt_int(ctx: &Ctx, name: &str) -> i64 {
    value_intval(&get_option(ctx, name))
}

fn post_of(ctx: &Ctx, arg: &Value) -> Option<Post> {
    let id = arg_id(arg);
    if id <= 0 {
        return None;
    }
    crate::posts::get_post(ctx, id as u64).ok().flatten()
}

/// `wp_is_file_mod_allowed( $context )`.
pub fn wp_is_file_mod_allowed(ctx: &Ctx, context: &str) -> bool {
    let disallowed = constant_true(ctx, "DISALLOW_FILE_MODS");
    truthy(&apply_filters(ctx, "file_mod_allowed", json!(!disallowed), &[json!(context)]))
}

fn constant_true(ctx: &Ctx, name: &str) -> bool {
    ctx.constant_bool(name, false)
}

/// `get_post_status( $post )` (the attachment `inherit` resolution).
pub fn get_post_status(ctx: &Ctx, post: &Post) -> String {
    let mut status = post.post_status.clone();
    if post.post_type == "attachment" && status == "inherit" {
        let parent = if post.post_parent == 0 || post.post_parent == post.id {
            None
        } else {
            crate::posts::get_post(ctx, post.post_parent).ok().flatten()
        };
        match parent {
            None => status = "publish".into(),
            Some(p) => {
                let ps = get_post_status(ctx, &p);
                if ps == "trash" {
                    let s = crate::meta::get_post_meta(ctx, p.id, "_wp_trash_meta_status", true).map(|v| vs(&v)).unwrap_or_default();
                    status = if s.is_empty() { "publish".into() } else { s };
                } else {
                    status = ps;
                }
            }
        }
    } else if post.post_type == "attachment" {
        let stati = crate::post_types::get_post_stati(ctx, &json!({"internal": false}), "and");
        if !stati.contains(&status) {
            status = "publish".into();
        }
    }
    vs(&apply_filters(ctx, "get_post_status", json!(status), &[post.to_value()]))
}

fn ptcap(pt: &crate::types::PostType, key: &str) -> String {
    pt.cap.get(key).cloned().unwrap_or_default()
}

/// Shared body of the `edit_post` / `delete_post` cases.
fn map_post_cap(ctx: &Ctx, cap: &mut String, user_id: u64, args: &[Value], kind: &str) -> Vec<String> {
    let mut caps = Vec::new();
    if !arg_isset(args, 0) {
        return vec!["do_not_allow".into()];
    }
    let Some(mut post) = post_of(ctx, &args[0]) else {
        return vec!["do_not_allow".into()];
    };
    if post.post_type == "revision" {
        if kind == "delete" {
            return vec!["do_not_allow".into()];
        }
        match crate::posts::get_post(ctx, post.post_parent).ok().flatten() {
            Some(p) if post.post_parent > 0 => post = p,
            _ => return vec!["do_not_allow".into()],
        }
    }
    if kind == "delete" && (opt_int(ctx, "page_for_posts") == post.id as i64 || opt_int(ctx, "page_on_front") == post.id as i64) {
        return vec!["manage_options".into()];
    }
    let Some(pt) = crate::post_types::get_post_type_object(ctx, &post.post_type) else {
        return vec!["edit_others_posts".into()];
    };
    if !pt.map_meta_cap {
        let mapped = ptcap(pt, cap);
        caps.push(mapped.clone());
        if *cap == format!("{kind}_post") {
            *cap = mapped;
        }
        return caps;
    }
    let c = |k: &str| ptcap(pt, &format!("{kind}_{k}"));
    let published = ["publish", "future"].contains(&post.post_status.as_str());
    if post.post_author > 0 && user_id == post.post_author {
        if published {
            caps.push(c("published_posts"));
        } else if post.post_status == "trash" {
            let status = crate::meta::get_post_meta(ctx, post.id, "_wp_trash_meta_status", true).map(|v| vs(&v)).unwrap_or_default();
            if status == "publish" || status == "future" {
                caps.push(c("published_posts"));
            } else {
                caps.push(c("posts"));
            }
        } else {
            caps.push(c("posts"));
        }
    } else {
        caps.push(c("others_posts"));
        if published {
            caps.push(c("published_posts"));
        } else if post.post_status == "private" {
            caps.push(c("private_posts"));
        }
    }
    // Setting the privacy policy page requires `manage_privacy_options`.
    if opt_int(ctx, "wp_page_for_privacy_policy") == post.id as i64 {
        caps.extend(map_meta_cap(ctx, "manage_privacy_options", user_id, &[]));
    }
    caps
}

/// `map_meta_cap( $cap, $user_id, ...$args )`: the primitive capabilities required.
pub fn map_meta_cap(ctx: &Ctx, cap: &str, user_id: u64, args: &[Value]) -> Vec<String> {
    let mut cap = cap.to_string();
    let mut caps: Vec<String> = Vec::new();
    let uid = user_id as i64;
    match cap.as_str() {
        "remove_user" => {
            if arg_isset(args, 0) && uid == arg_id(&args[0]) && !is_super_admin(ctx, user_id) {
                caps.push("do_not_allow".into());
            } else {
                caps.push("remove_users".into());
            }
        }
        "promote_user" | "add_users" => caps.push("promote_users".into()),
        "edit_user" | "edit_users" => {
            if user_id < 1 {
                caps.push("do_not_allow".into());
            } else if cap == "edit_user" && arg_isset(args, 0) && uid == arg_id(&args[0]) {
                // Users may edit themselves.
            } else {
                caps.push("edit_users".into());
            }
        }
        "delete_post" | "delete_page" => caps = map_post_cap(ctx, &mut cap, user_id, args, "delete"),
        "edit_post" | "edit_page" => caps = map_post_cap(ctx, &mut cap, user_id, args, "edit"),
        "read_post" | "read_page" => 'b: {
            if !arg_isset(args, 0) {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let Some(mut post) = post_of(ctx, &args[0]) else {
                caps.push("do_not_allow".into());
                break 'b;
            };
            if post.post_type == "revision" {
                match crate::posts::get_post(ctx, post.post_parent).ok().flatten() {
                    Some(p) if post.post_parent > 0 => post = p,
                    _ => {
                        caps.push("do_not_allow".into());
                        break 'b;
                    }
                }
            }
            let Some(pt) = crate::post_types::get_post_type_object(ctx, &post.post_type) else {
                caps.push("edit_others_posts".into());
                break 'b;
            };
            if !pt.map_meta_cap {
                let mapped = ptcap(pt, &cap);
                caps.push(mapped.clone());
                if cap == "read_post" {
                    cap = mapped;
                }
                break 'b;
            }
            let status = get_post_status(ctx, &post);
            let Some(so) = crate::post_types::get_post_status_object(ctx, &status) else {
                caps.push("edit_others_posts".into());
                break 'b;
            };
            if so.public {
                caps.push(ptcap(pt, "read"));
                break 'b;
            }
            if post.post_author > 0 && user_id == post.post_author {
                caps.push(ptcap(pt, "read"));
            } else if so.private {
                caps.push(ptcap(pt, "read_private_posts"));
            } else {
                caps = map_meta_cap(ctx, "edit_post", user_id, &[json!(post.id)]);
            }
        }
        "publish_post" => 'b: {
            if !arg_isset(args, 0) {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let Some(post) = post_of(ctx, &args[0]) else {
                caps.push("do_not_allow".into());
                break 'b;
            };
            match crate::post_types::get_post_type_object(ctx, &post.post_type) {
                None => caps.push("edit_others_posts".into()),
                Some(pt) => caps.push(ptcap(pt, "publish_posts")),
            }
        }
        "edit_post_meta" | "delete_post_meta" | "add_post_meta" | "edit_comment_meta" | "delete_comment_meta" | "add_comment_meta"
        | "edit_term_meta" | "delete_term_meta" | "add_term_meta" | "edit_user_meta" | "delete_user_meta" | "add_user_meta" => 'b: {
            let object_type = cap.split('_').nth(1).unwrap_or("").to_string();
            if !arg_isset(args, 0) {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let object_id = arg_id(&args[0]);
            let subtype = if object_id > 0 { crate::meta::get_object_subtype(ctx, &object_type, object_id as u64) } else { String::new() };
            if subtype.is_empty() {
                caps.push("do_not_allow".into());
                break 'b;
            }
            caps = map_meta_cap(ctx, &format!("edit_{object_type}"), user_id, &[json!(object_id)]);
            let meta_key = args.get(1).cloned().unwrap_or(Value::Bool(false));
            if truthy(&meta_key) {
                let mk = vs(&meta_key);
                let mut allowed = json!(!crate::meta::is_protected_meta(ctx, &mk, &object_type));
                let fargs = [json!(mk), json!(object_id), json!(user_id), json!(cap), json!(caps)];
                let specific = format!("auth_{object_type}_meta_{mk}_for_{subtype}");
                if has_filter(ctx, &specific) {
                    allowed = apply_filters(ctx, &specific, allowed, &fargs);
                } else {
                    allowed = apply_filters(ctx, &format!("auth_{object_type}_meta_{mk}"), allowed, &fargs);
                }
                // Deprecated `auth_{$object_type}_{$object_subtype}_meta_{$meta_key}`.
                allowed = apply_filters(ctx, &format!("auth_{object_type}_{subtype}_meta_{mk}"), allowed, &fargs);
                if !truthy(&allowed) {
                    caps.push(cap.clone());
                }
            }
        }
        "edit_comment" => 'b: {
            if !arg_isset(args, 0) {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let id = arg_id(&args[0]);
            let comment = if id > 0 { crate::comments::get_comment(ctx, id as u64).ok().flatten() } else { None };
            let Some(comment) = comment else {
                caps.push("do_not_allow".into());
                break 'b;
            };
            let post = crate::posts::get_post(ctx, comment.comment_post_id).ok().flatten().filter(|_| comment.comment_post_id > 0);
            // Orphaned comments fall back to `edit_posts`.
            caps = match post {
                Some(p) => map_meta_cap(ctx, "edit_post", user_id, &[json!(p.id)]),
                None => map_meta_cap(ctx, "edit_posts", user_id, &[]),
            };
        }
        "unfiltered_upload" => {
            if constant_true(ctx, "ALLOW_UNFILTERED_UPLOADS") {
                caps.push(cap.clone());
            } else {
                caps.push("do_not_allow".into());
            }
        }
        "edit_css" | "unfiltered_html" => {
            if constant_true(ctx, "DISALLOW_UNFILTERED_HTML") {
                caps.push("do_not_allow".into());
            } else {
                caps.push("unfiltered_html".into());
            }
        }
        "edit_files" | "edit_plugins" | "edit_themes" => {
            if constant_true(ctx, "DISALLOW_FILE_EDIT") || !wp_is_file_mod_allowed(ctx, "capability_edit_themes") {
                caps.push("do_not_allow".into());
            } else {
                caps.push(cap.clone());
            }
        }
        "update_plugins" | "delete_plugins" | "install_plugins" | "upload_plugins" | "update_themes" | "delete_themes"
        | "install_themes" | "upload_themes" | "update_core" => {
            if !wp_is_file_mod_allowed(ctx, "capability_update_core") {
                caps.push("do_not_allow".into());
            } else if cap == "upload_themes" {
                caps.push("install_themes".into());
            } else if cap == "upload_plugins" {
                caps.push("install_plugins".into());
            } else {
                caps.push(cap.clone());
            }
        }
        "install_languages" | "update_languages" => {
            if !wp_is_file_mod_allowed(ctx, "can_install_language_pack") {
                caps.push("do_not_allow".into());
            } else {
                caps.push("install_languages".into());
            }
        }
        "activate_plugins" | "deactivate_plugins" | "activate_plugin" | "deactivate_plugin" => caps.push("activate_plugins".into()),
        "resume_plugin" => caps.push("resume_plugins".into()),
        "resume_theme" => caps.push("resume_themes".into()),
        "delete_user" | "delete_users" => caps.push("delete_users".into()),
        "create_users" => caps.push(cap.clone()),
        "manage_links" => {
            if truthy(&get_option(ctx, "link_manager_enabled")) {
                caps.push(cap.clone());
            } else {
                caps.push("do_not_allow".into());
            }
        }
        "customize" => caps.push("edit_theme_options".into()),
        "delete_site" => caps.push("do_not_allow".into()),
        "edit_term" | "delete_term" | "assign_term" => 'b: {
            if !arg_isset(args, 0) {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let term_id = arg_id(&args[0]);
            let term = if term_id > 0 { crate::terms::get_term(ctx, term_id as u64, "").ok().flatten() } else { None };
            let Some(term) = term else {
                caps.push("do_not_allow".into());
                break 'b;
            };
            let Some(tax) = crate::taxonomies::get_taxonomy(ctx, &term.taxonomy) else {
                caps.push("do_not_allow".into());
                break 'b;
            };
            if cap == "delete_term"
                && (opt_int(ctx, &format!("default_{}", term.taxonomy)) == term.term_id as i64
                    || opt_int(ctx, &format!("default_term_{}", term.taxonomy)) == term.term_id as i64)
            {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let taxo_cap = format!("{cap}s");
            let mapped = tax.cap.get(&taxo_cap).cloned().unwrap_or_default();
            caps = map_meta_cap(ctx, &mapped, user_id, &[json!(term_id)]);
        }
        "manage_post_tags" | "edit_categories" | "edit_post_tags" | "delete_categories" | "delete_post_tags" => {
            caps.push("manage_categories".into())
        }
        "assign_categories" | "assign_post_tags" => caps.push("edit_posts".into()),
        "create_sites" | "delete_sites" | "manage_network" | "manage_sites" | "manage_network_users" | "manage_network_plugins"
        | "manage_network_themes" | "manage_network_options" | "upgrade_network" => caps.push(cap.clone()),
        "setup_network" => caps.push("manage_options".into()),
        "update_php" => caps.push("update_core".into()),
        "update_https" => {
            caps.push("manage_options".into());
            caps.push("update_core".into());
        }
        "export_others_personal_data" | "erase_others_personal_data" | "manage_privacy_options" => caps.push("manage_options".into()),
        "create_app_password" | "list_app_passwords" | "read_app_password" | "edit_app_password" | "delete_app_passwords"
        | "delete_app_password" => {
            caps = map_meta_cap(ctx, "edit_user", user_id, &[args.first().cloned().unwrap_or(Value::Null)]);
        }
        "edit_block_binding" => 'b: {
            let bec = args.first().cloned().unwrap_or(Value::Null);
            let object_id = bec.get("post").filter(|p| !p.is_null()).map(arg_id);
            let Some(object_id) = object_id else {
                if bec.get("name").and_then(Value::as_str) != Some("core/edit-site") {
                    caps.push("do_not_allow".into());
                    break 'b;
                }
                caps = map_meta_cap(ctx, "edit_theme_options", user_id, &[]);
                break 'b;
            };
            let subtype = if object_id > 0 { crate::meta::get_object_subtype(ctx, "post", object_id as u64) } else { String::new() };
            if subtype.is_empty() {
                caps.push("do_not_allow".into());
                break 'b;
            }
            let edit_post = crate::post_types::get_post_type_object(ctx, &subtype)
                .and_then(|pt| pt.cap.get("edit_post").cloned())
                .unwrap_or_else(|| "edit_post".into());
            caps = map_meta_cap(ctx, &edit_post, user_id, &[json!(object_id)]);
        }
        _ => {
            if let Some(mapped) = crate::post_types::post_type_meta_cap(ctx, &cap) {
                return map_meta_cap(ctx, &mapped, user_id, args);
            }
            const BLOCK_CAPS: [&str; 10] = [
                "edit_blocks",
                "edit_others_blocks",
                "publish_blocks",
                "read_private_blocks",
                "delete_blocks",
                "delete_private_blocks",
                "delete_published_blocks",
                "delete_others_blocks",
                "edit_private_blocks",
                "edit_published_blocks",
            ];
            if BLOCK_CAPS.contains(&cap.as_str()) {
                cap = cap.replace("_blocks", "_posts");
            }
            caps.push(cap.clone());
        }
    }
    let v = apply_filters(ctx, "map_meta_cap", json!(caps), &[json!(cap), json!(user_id), Value::Array(args.to_vec())]);
    as_str_list(&v)
}

fn caps_value(m: &IndexMap<String, bool>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), json!(*v))).collect::<Map<String, Value>>())
}

/// `WP_User::has_cap( $cap, ...$args )`.
pub fn user_has_cap(ctx: &Ctx, user: &User, cap: &str, args: &[Value]) -> bool {
    let cap = if is_numeric(cap) { format!("level_{cap}") } else { cap.to_string() };
    let caps = map_meta_cap(ctx, &cap, user.id, args);
    let mut fargs = vec![json!(cap), json!(user.id)];
    fargs.extend_from_slice(args);
    let user_v = user.to_value_ctx(ctx);
    let capabilities = apply_filters(ctx, "user_has_cap", caps_value(&user.allcaps), &[json!(caps), Value::Array(fargs), user_v]);
    let mut capabilities = match capabilities {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    capabilities.insert("exist".into(), json!(true));
    capabilities.shift_remove("do_not_allow");
    caps.iter().all(|c| capabilities.get(c).is_some_and(truthy))
}

/// `user_can( $user, $capability, ...$args )` by user ID (0 = anonymous).
pub fn user_can(ctx: &Ctx, user_id: u64, cap: &str, args: &[Value]) -> bool {
    let user = crate::users::get_userdata(ctx, user_id).ok().flatten().unwrap_or_default();
    user_has_cap(ctx, &user, cap, args)
}

/// `user_can( $user, ... )` with a `WP_User` object.
pub fn user_can_obj(ctx: &Ctx, user: &User, cap: &str, args: &[Value]) -> bool {
    user_has_cap(ctx, user, cap, args)
}

/// `current_user_can( $cap, ...$args )`.
pub fn current_user_can(ctx: &Ctx, cap: &str, args: &[Value]) -> bool {
    let user = crate::users::wp_get_current_user(ctx);
    user_has_cap(ctx, &user, cap, args)
}

/// `current_user_can_for_site( $site_id, $cap, ...$args )` (single site).
pub fn current_user_can_for_site(ctx: &Ctx, _site_id: u64, cap: &str, args: &[Value]) -> bool {
    current_user_can(ctx, cap, args)
}

/// `user_can_for_site( $user, $site_id, $cap, ...$args )` (single site).
pub fn user_can_for_site(ctx: &Ctx, user_id: u64, site_id: i64, cap: &str, args: &[Value]) -> bool {
    if site_id <= 0 {
        return false;
    }
    user_can(ctx, user_id, cap, args)
}

/// `author_can( $post, $capability, ...$args )`.
pub fn author_can(ctx: &Ctx, post_id: u64, cap: &str, args: &[Value]) -> bool {
    let Some(post) = crate::posts::get_post(ctx, post_id).ok().flatten() else {
        return false;
    };
    let Some(author) = crate::users::get_userdata(ctx, post.post_author).ok().flatten() else {
        return false;
    };
    user_has_cap(ctx, &author, cap, args)
}

/// `is_super_admin( $user_id )` (single site: users who can `delete_users`). `0` = current user.
pub fn is_super_admin(ctx: &Ctx, user_id: u64) -> bool {
    let user = if user_id == 0 {
        Some(crate::users::wp_get_current_user(ctx))
    } else {
        crate::users::get_userdata(ctx, user_id).ok().flatten()
    };
    match user {
        Some(u) if u.exists() => user_has_cap(ctx, &u, "delete_users", &[]),
        _ => false,
    }
}

/// `grant_super_admin()`: always false on single site.
pub fn grant_super_admin(_ctx: &Ctx, _user_id: u64) -> bool {
    false
}

/// `revoke_super_admin()`: always false on single site.
pub fn revoke_super_admin(_ctx: &Ctx, _user_id: u64) -> bool {
    false
}

fn cap_set(allcaps: &Value, k: &str) -> bool {
    allcaps.get(k).is_some_and(truthy)
}

/// `wp_maybe_grant_install_languages_cap( $allcaps )`.
pub fn wp_maybe_grant_install_languages_cap(mut allcaps: Value) -> Value {
    if (cap_set(&allcaps, "update_core") || cap_set(&allcaps, "install_plugins") || cap_set(&allcaps, "install_themes")) && allcaps.is_object() {
        allcaps["install_languages"] = json!(true);
    }
    allcaps
}

/// `wp_maybe_grant_resume_extensions_caps( $allcaps )`.
pub fn wp_maybe_grant_resume_extensions_caps(mut allcaps: Value) -> Value {
    if allcaps.is_object() {
        if cap_set(&allcaps, "activate_plugins") {
            allcaps["resume_plugins"] = json!(true);
        }
        if cap_set(&allcaps, "switch_themes") {
            allcaps["resume_themes"] = json!(true);
        }
    }
    allcaps
}

/// `wp_maybe_grant_site_health_caps( $allcaps, $caps, $args, $user )`.
pub fn wp_maybe_grant_site_health_caps(mut allcaps: Value) -> Value {
    if cap_set(&allcaps, "install_plugins") && allcaps.is_object() {
        allcaps["view_site_health_checks"] = json!(true);
    }
    allcaps
}

/// Default filters (default-filters.php): the `user_has_cap` grants at priority 1.
pub fn register(b: &mut AppBuilder) {
    b.hooks.add_filter("user_has_cap", "wp_maybe_grant_install_languages_cap", 1, |_ctx, v, _| wp_maybe_grant_install_languages_cap(v));
    b.hooks.add_filter("user_has_cap", "wp_maybe_grant_resume_extensions_caps", 1, |_ctx, v, _| wp_maybe_grant_resume_extensions_caps(v));
    b.hooks.add_filter("user_has_cap", "wp_maybe_grant_site_health_caps", 1, |_ctx, v, _| wp_maybe_grant_site_health_caps(v));
}
