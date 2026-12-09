//! Avatars: `get_avatar_data()`, `get_avatar_url()` (link-template.php), `get_avatar()`
//! (pluggable.php) and `wp_get_loading_optimization_attributes()` (media.php, through
//! [`crate::slots::AdminSlots::loading_optimization_attributes`]).

use crate::util::*;
use rf_core::hooks::{apply_filters, apply_filters_bool};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};
use rf_models::types::Comment;
use sha2::{Digest, Sha256};

/// The `$id_or_email` argument of the avatar functions.
#[derive(Clone, Debug)]
pub enum AvatarFor {
    /// A user ID.
    User(u64),
    /// An email address (or `hash@sha256.gravatar.com` / `hash@md5.gravatar.com`).
    Email(String),
    /// A comment.
    Comment(Box<Comment>),
}

impl AvatarFor {
    /// The value passed to the avatar filters (`$id_or_email`).
    pub fn to_value(&self) -> Value {
        match self {
            AvatarFor::User(id) => json!(id),
            AvatarFor::Email(e) => json!(e),
            AvatarFor::Comment(c) => json!({
                "comment_ID": c.comment_id.to_string(),
                "comment_post_ID": c.comment_post_id.to_string(),
                "comment_author": c.comment_author,
                "comment_author_email": c.comment_author_email,
                "user_id": c.user_id.to_string(),
                "comment_type": c.comment_type,
            }),
        }
    }
}

/// `wp_lazy_loading_enabled( $tag_name, $context )`.
pub fn wp_lazy_loading_enabled(ctx: &Ctx, tag_name: &str, context: &str) -> bool {
    let default = tag_name == "img" || tag_name == "iframe";
    apply_filters_bool(ctx, "wp_lazy_loading_enabled", default, &[json!(tag_name), json!(context)])
}

/// `wp_get_loading_optimization_attributes( $tag_name, $attr, $context )`.
///
/// Uses the [`crate::slots::AdminSlots::loading_optimization_attributes`] slot when filled
/// (rf-media); otherwise ports the branches that do not depend on the main query.
pub fn wp_get_loading_optimization_attributes(ctx: &Ctx, tag_name: &str, attr: &Value, context: &str) -> Value {
    if let Some(f) = crate::slots::slots(ctx).loading_optimization_attributes {
        return f(ctx, tag_name, attr, context);
    }
    let pre = apply_filters(
        ctx,
        "pre_wp_get_loading_optimization_attributes",
        Value::Bool(false),
        &[json!(tag_name), attr.clone(), json!(context)],
    );
    if pre.is_object() {
        return pre;
    }
    let mut attrs = rf_core::Map::new();
    let done = |ctx: &Ctx, attrs: rf_core::Map<String, Value>| {
        apply_filters(
            ctx,
            "wp_get_loading_optimization_attributes",
            Value::Object(attrs),
            &[json!(tag_name), attr.clone(), json!(context)],
        )
    };
    if context == "template" || (tag_name != "img" && tag_name != "iframe") {
        return done(ctx, attrs);
    }
    if tag_name == "img" {
        let d = attr.get("decoding").filter(|v| !v.is_null()).cloned().unwrap_or(json!("async"));
        attrs.insert("decoding".into(), d);
    }
    let has_wh = attr.get("width").is_some_and(|v| !v.is_null()) && attr.get("height").is_some_and(|v| !v.is_null());
    if !has_wh {
        return done(ctx, attrs);
    }
    let mut maybe_in_viewport: Option<bool> = None;
    if let Some(l) = attr.get("loading").filter(|v| !v.is_null()) {
        maybe_in_viewport = Some(to_php_string(l) != "lazy");
    }
    let fp = attr.get("fetchpriority").filter(|v| !v.is_null()).map(to_php_string);
    let is_low = fp.as_deref() == Some("low");
    match fp.as_deref() {
        Some("high") => {
            if maybe_in_viewport == Some(false) {
                attrs.insert("fetchpriority".into(), json!("high"));
            } else {
                maybe_in_viewport = Some(true);
            }
        }
        Some("low") => {
            maybe_in_viewport = Some(false);
            attrs.insert("fetchpriority".into(), json!("low"));
        }
        Some("auto") => {
            attrs.insert("fetchpriority".into(), json!("auto"));
        }
        _ => {}
    }
    if maybe_in_viewport == Some(true) {
        // wp_maybe_add_fetchpriority_high_attr() needs the media count state (rf-media);
        // without the slot, only explicitly non-lazy images reach here: leave as is.
    } else if !is_low && wp_lazy_loading_enabled(ctx, tag_name, context) {
        attrs.insert("loading".into(), json!("lazy"));
    }
    done(ctx, attrs)
}

fn avatar_default_opt(ctx: &Ctx) -> Value {
    match opt_value(ctx, "avatar_default") {
        Value::Null | Value::Bool(false) => json!("mystery"),
        v => v,
    }
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn is_numeric_value(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => s.trim().parse::<f64>().is_ok() && !s.trim().is_empty(),
        _ => false,
    }
}

/// `get_avatar_data( $id_or_email, $args )`. Returns the processed args with `url` and
/// `found_avatar`.
pub fn get_avatar_data(ctx: &Ctx, id_or_email: &AvatarFor, args: &Value) -> Value {
    if let Some(f) = ctx.reg::<crate::slots::AdminSlots>().and_then(|s| s.avatar_data.clone()) {
        return f(ctx, id_or_email, args);
    }
    let defaults = json!({
        "size": 96, "height": null, "width": null,
        "default": avatar_default_opt(ctx),
        "force_default": false,
        "rating": opt(ctx, "avatar_rating"),
        "scheme": null, "processed_args": null, "extra_attr": "",
    });
    let mut a = rf_core::util::wp_parse_args(args, &defaults);
    let size = if is_numeric_value(&a["size"]) {
        let s = rf_core::php::absint(&a["size"]);
        if s == 0 { 96 } else { s }
    } else {
        96
    };
    a["size"] = json!(size);
    for k in ["height", "width"] {
        let v = if is_numeric_value(&a[k]) {
            let s = rf_core::php::absint(&a[k]);
            if s == 0 { size } else { s }
        } else {
            size
        };
        a[k] = json!(v);
    }
    if !truthy(&a["default"]) {
        a["default"] = avatar_default_opt(ctx);
    }
    match to_php_string(&a["default"]).as_str() {
        "mm" | "mystery" | "mysteryman" => a["default"] = json!("mm"),
        "gravatar_default" => a["default"] = Value::Bool(false),
        _ => {}
    }
    a["force_default"] = Value::Bool(truthy(&a["force_default"]));
    a["rating"] = json!(to_php_string(&a["rating"]).to_lowercase());
    a["found_avatar"] = Value::Bool(false);
    let idv = id_or_email.to_value();
    a = apply_filters(ctx, "pre_get_avatar_data", a, std::slice::from_ref(&idv));
    if a.get("url").is_some() {
        return apply_filters(ctx, "get_avatar_data", a, &[idv]);
    }
    let mut email_hash = String::new();
    let mut user = None;
    let mut email = String::new();
    match id_or_email {
        AvatarFor::User(id) => user = rf_models::users::get_userdata(ctx, *id).ok().flatten(),
        AvatarFor::Email(s) => {
            if s.contains("@sha256.gravatar.com") || s.contains("@md5.gravatar.com") {
                email_hash = s.split('@').next().unwrap_or("").to_string();
            } else {
                email = s.clone();
            }
        }
        AvatarFor::Comment(c) => {
            let ctype = if c.comment_type.is_empty() { "comment".to_string() } else { c.comment_type.clone() };
            let types = apply_filters(ctx, "get_avatar_comment_types", json!(["comment"]), &[]);
            let allowed = value_to_strs(&types).contains(&ctype);
            if !allowed {
                a["url"] = Value::Bool(false);
                return apply_filters(ctx, "get_avatar_data", a, &[idv]);
            }
            if c.user_id != 0 {
                user = rf_models::users::get_userdata(ctx, c.user_id).ok().flatten();
            }
            if user.is_none() && !c.comment_author_email.is_empty() {
                email = c.comment_author_email.clone();
            }
        }
    }
    if email_hash.is_empty() {
        if let Some(u) = &user {
            email = u.user_email.clone();
        }
        if !email.is_empty() {
            email_hash = sha256_hex(&email.trim().to_lowercase());
        }
    }
    if !email_hash.is_empty() {
        a["found_avatar"] = Value::Bool(true);
    }
    let mut url_args: Vec<(String, String)> = Vec::new();
    url_args.push(("s".into(), to_php_string(&a["size"])));
    if truthy(&a["default"]) {
        url_args.push(("d".into(), to_php_string(&a["default"])));
    }
    if truthy(&a["force_default"]) {
        url_args.push(("f".into(), "y".into()));
    }
    if truthy(&a["rating"]) {
        url_args.push(("r".into(), to_php_string(&a["rating"])));
    }
    if to_php_string(&a["default"]) == "initials" {
        let mut name = String::new();
        if let Some(u) = &user {
            let first = s(&rf_models::users::get_user_meta(ctx, u.id, "first_name", true));
            let last = s(&rf_models::users::get_user_meta(ctx, u.id, "last_name", true));
            if !u.display_name.is_empty() {
                name = u.display_name.clone();
            } else if !first.is_empty() && !last.is_empty() {
                name = sprintf(&_x(ctx, "%1$s %2$s", "Display name based on first name and last name"), &[&first, &last]);
            } else {
                name = u.user_login.clone();
            }
        } else if let AvatarFor::Comment(c) = id_or_email {
            name = c.comment_author.clone();
        } else if let AvatarFor::Email(e) = id_or_email
            && let Some(p) = e.find('@')
        {
            name = e[..p].replace(['.', '_', '-'], " ");
        }
        if !name.is_empty() {
            let cjk = name.chars().any(|c| {
                matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x309F | 0x30A0..=0x30FF | 0xAC00..=0xD7AF | 0x1100..=0x11FF)
            });
            let initials: String = if !name.contains(' ') || cjk {
                name.chars().take(2).collect()
            } else {
                let first = name.chars().next().map(String::from).unwrap_or_default();
                let lastpos = name.rfind(' ').map(|p| p + 1).unwrap_or(0);
                let last = name[lastpos..].chars().next().map(String::from).unwrap_or_default();
                first + &last
            };
            url_args.push(("initials".into(), initials));
        }
    }
    let url = format!("https://secure.gravatar.com/avatar/{email_hash}");
    let enc: Vec<(String, String)> = url_args.into_iter().map(|(k, v)| (k, rf_core::util::rawurlencode(&v))).collect();
    let pairs: Vec<(&str, Option<&str>)> = enc.iter().map(|(k, v)| (k.as_str(), Some(v.as_str()))).collect();
    let url = rf_core::util::add_query_arg(&pairs, &url);
    let url = apply_filters(ctx, "get_avatar_url", json!(url), &[idv.clone(), a.clone()]);
    a["url"] = url;
    apply_filters(ctx, "get_avatar_data", a, &[idv])
}

fn value_to_strs(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(o) => o.values().map(to_php_string).collect(),
        _ => vec![],
    }
}

/// `get_avatar_url( $id_or_email, $args )`.
pub fn get_avatar_url(ctx: &Ctx, id_or_email: &AvatarFor, args: &Value) -> String {
    let d = get_avatar_data(ctx, id_or_email, args);
    match d.get("url") {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// `get_avatar( $id_or_email, $size, $default_value, $alt, $args )`. `None` = PHP `false`.
pub fn get_avatar(ctx: &Ctx, id_or_email: &AvatarFor, size: i64, default_value: &str, alt: &str, args: &Value) -> Option<String> {
    if let Some(f) = ctx.reg::<crate::slots::AdminSlots>().and_then(|s| s.avatar.clone()) {
        return f(ctx, id_or_email, size, default_value, alt, args);
    }
    let defaults = json!({
        "size": 96, "height": null, "width": null,
        "default": avatar_default_opt(ctx),
        "force_default": false, "rating": opt(ctx, "avatar_rating"), "scheme": null, "alt": "",
        "class": null, "force_display": false, "loading": null, "fetchpriority": null, "decoding": null,
        "extra_attr": "",
    });
    let mut a = if args.is_object() { args.clone() } else { json!({}) };
    a["size"] = json!(size);
    a["default"] = json!(default_value);
    a["alt"] = json!(alt);
    let mut a = rf_core::util::wp_parse_args(&a, &defaults);
    if !truthy(&a["height"]) {
        a["height"] = a["size"].clone();
    }
    if !truthy(&a["width"]) {
        a["width"] = a["size"].clone();
    }
    let lo = wp_get_loading_optimization_attributes(ctx, "img", &a, "get_avatar");
    if let Value::Object(m) = lo {
        for (k, v) in m {
            a[k.as_str()] = v;
        }
    }
    let idv = id_or_email.to_value();
    let pre = apply_filters(ctx, "pre_get_avatar", Value::Null, &[idv.clone(), a.clone()]);
    let filter_args = |a: &Value| vec![idv.clone(), a["size"].clone(), a["default"].clone(), a["alt"].clone(), a.clone()];
    if !pre.is_null() {
        let r = apply_filters(ctx, "get_avatar", pre, &filter_args(&a));
        return php_str_or_false(r);
    }
    if !truthy(&a["force_display"]) && !truthy(&opt_value(ctx, "show_avatars")) {
        return None;
    }
    let mut a2 = a.clone();
    a2["size"] = json!(rf_core::php::value_intval(&a["size"]) * 2);
    let url2x = get_avatar_url(ctx, id_or_email, &a2);
    let a = get_avatar_data(ctx, id_or_email, &a);
    let url = match a.get("url") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let size_i = rf_core::php::value_intval(&a["size"]);
    let mut class = vec!["avatar".to_string(), format!("avatar-{size_i}"), "photo".to_string()];
    if !truthy(&a["found_avatar"]) || truthy(&a["force_default"]) {
        class.push("avatar-default".into());
    }
    match &a["class"] {
        Value::Array(arr) => class.extend(arr.iter().map(to_php_string)),
        v if truthy(v) => class.push(to_php_string(v)),
        _ => {}
    }
    let mut extra = to_php_string(&a["extra_attr"]);
    let add_attr = |extra: &mut String, name: &str, allowed: &[&str], a: &Value| {
        let v = to_php_string(&a[name]);
        if !a[name].is_null() && allowed.contains(&v.as_str()) {
            let re = regex::Regex::new(&format!(r"\b{name}\s*=")).expect("regex");
            if !re.is_match(extra) {
                if !extra.is_empty() {
                    extra.push(' ');
                }
                extra.push_str(&format!("{name}='{v}'"));
            }
        }
    };
    add_attr(&mut extra, "loading", &["lazy", "eager"], &a);
    add_attr(&mut extra, "fetchpriority", &["high", "low", "auto"], &a);
    add_attr(&mut extra, "decoding", &["async", "sync", "auto"], &a);
    let avatar = format!(
        "<img alt='{}' src='{}' srcset='{} 2x' class='{}' height='{}' width='{}' {}/>",
        esc_attr(ctx, &to_php_string(&a["alt"])),
        esc_url(ctx, &url),
        esc_url(ctx, &url2x),
        esc_attr(ctx, &class.join(" ")),
        rf_core::php::value_intval(&a["height"]),
        rf_core::php::value_intval(&a["width"]),
        extra
    );
    let r = apply_filters(ctx, "get_avatar", json!(avatar), &filter_args(&a));
    php_str_or_false(r)
}

fn php_str_or_false(v: Value) -> Option<String> {
    match v {
        Value::Bool(false) | Value::Null => None,
        v => Some(to_php_string(&v)),
    }
}

/// Shorthand: `get_avatar( $user_id, $size )` as a string (`''` when avatars are off).
pub fn get_avatar_user(ctx: &Ctx, user_id: u64, size: i64) -> String {
    get_avatar(ctx, &AvatarFor::User(user_id), size, "", "", &Value::Null).unwrap_or_default()
}
