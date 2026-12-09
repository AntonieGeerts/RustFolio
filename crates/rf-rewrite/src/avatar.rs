//! Avatars: `get_avatar_url()`, `is_avatar_comment_type()`, `get_avatar_data()`
//! (link-template.php) and the pluggable `get_avatar()` (pluggable.php).

use rf_core::hooks::apply_filters;
use rf_core::php::{is_numeric, to_php_string, truthy, value_intval};
use rf_core::util::wp_parse_args;
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_url};
use rf_models::{Comment, Post, User};
use sha2::{Digest, Sha256};

/// The `$id_or_email` argument of the avatar functions.
#[derive(Clone, Debug)]
pub enum AvatarSubject {
    /// A user ID (numeric).
    Id(u64),
    /// An email address or a `{hash}@sha256.gravatar.com` / `@md5.gravatar.com` string.
    Email(String),
    /// A `WP_User`.
    User(User),
    /// A `WP_Post` (its author).
    Post(Post),
    /// A `WP_Comment`.
    Comment(Comment),
}

impl AvatarSubject {
    /// The PHP value passed to the filters.
    pub fn to_value(&self) -> Value {
        match self {
            AvatarSubject::Id(i) => json!(i),
            AvatarSubject::Email(s) => json!(s),
            AvatarSubject::User(u) => serde_json::to_value(u).unwrap_or(Value::Null),
            AvatarSubject::Post(p) => p.to_value(),
            AvatarSubject::Comment(c) => rf_models::comments::comment_to_value(c),
        }
    }
}

/// `get_avatar_url( $id_or_email, $args )` (`false` → `None`).
pub fn get_avatar_url(ctx: &Ctx, id_or_email: &AvatarSubject, args: &Value) -> Option<String> {
    let d = get_avatar_data(ctx, id_or_email, args);
    match d.get("url") {
        Some(v) if truthy(v) => Some(to_php_string(v)),
        _ => None,
    }
}

/// `is_avatar_comment_type( $comment_type )`.
pub fn is_avatar_comment_type(ctx: &Ctx, comment_type: &str) -> bool {
    let allowed = apply_filters(ctx, "get_avatar_comment_types", json!(["comment", "note"]), &[]);
    match allowed {
        Value::Array(a) => a.iter().any(|v| v.as_str() == Some(comment_type)),
        Value::Object(m) => m.values().any(|v| v.as_str() == Some(comment_type)),
        Value::String(s) => s == comment_type,
        _ => false,
    }
}

fn opt(ctx: &Ctx, name: &str) -> Value {
    rf_core::options::get_option(ctx, name)
}

/// `get_avatar_data( $id_or_email, $args )`: the processed args array including `url`
/// and `found_avatar`.
pub fn get_avatar_data(ctx: &Ctx, id_or_email: &AvatarSubject, args: &Value) -> Value {
    let avatar_default = {
        let v = opt(ctx, "avatar_default");
        if v.is_null() || v == Value::Bool(false) { json!("mystery") } else { v }
    };
    let defaults = json!({
        "size": 96,
        "height": null,
        "width": null,
        "default": avatar_default.clone(),
        "force_default": false,
        "rating": opt(ctx, "avatar_rating"),
        "scheme": null,
        "processed_args": null,
        "extra_attr": "",
    });
    let mut a: Map<String, Value> = match wp_parse_args(args, &defaults) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let num = |v: Option<&Value>| v.is_some_and(|v| is_numeric(&to_php_string(v)) && !matches!(v, Value::Bool(_) | Value::Null));
    let size = if num(a.get("size")) {
        let s = value_intval(&a["size"]).unsigned_abs();
        if s == 0 { 96 } else { s }
    } else {
        96
    };
    a.insert("size".into(), json!(size));
    for k in ["height", "width"] {
        let v = if num(a.get(k)) {
            let s = value_intval(&a[k]).unsigned_abs();
            if s == 0 { size } else { s }
        } else {
            size
        };
        a.insert(k.into(), json!(v));
    }
    if !a.get("default").is_some_and(truthy) {
        a.insert("default".into(), avatar_default);
    }
    let def = to_php_string(&a["default"]);
    match def.as_str() {
        "mm" | "mystery" | "mysteryman" => {
            a.insert("default".into(), json!("mm"));
        }
        "gravatar_default" => {
            a.insert("default".into(), json!(false));
        }
        _ => {}
    }
    let fd = a.get("force_default").is_some_and(truthy);
    a.insert("force_default".into(), json!(fd));
    let rating = a.get("rating").map(to_php_string).unwrap_or_default().to_lowercase();
    a.insert("rating".into(), json!(rating));
    a.insert("found_avatar".into(), json!(false));
    let subj = id_or_email.to_value();
    let mut a = match apply_filters(ctx, "pre_get_avatar_data", Value::Object(a), std::slice::from_ref(&subj)) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if a.get("url").is_some_and(|v| !v.is_null()) {
        return apply_filters(ctx, "get_avatar_data", Value::Object(a), &[subj]);
    }

    let mut email_hash = String::new();
    let mut user: Option<User> = None;
    let mut email = String::new();
    match id_or_email {
        AvatarSubject::Id(id) => {
            user = crate::links::ok_or_log(rf_models::users::get_user_by(ctx, "id", &id.to_string()));
        }
        AvatarSubject::Email(s) => {
            if s.contains("@sha256.gravatar.com") || s.contains("@md5.gravatar.com") {
                email_hash = s.split('@').next().unwrap_or("").to_string();
            } else if is_numeric(s) {
                let id = rf_core::php::intval(s).unsigned_abs();
                user = crate::links::ok_or_log(rf_models::users::get_user_by(ctx, "id", &id.to_string()));
            } else {
                email = s.clone();
            }
        }
        AvatarSubject::User(u) => user = Some(u.clone()),
        AvatarSubject::Post(p) => {
            user = crate::links::ok_or_log(rf_models::users::get_user_by(ctx, "id", &p.post_author.to_string()));
        }
        AvatarSubject::Comment(c) => {
            let ct = if c.comment_type.is_empty() { "comment" } else { c.comment_type.as_str() };
            if !is_avatar_comment_type(ctx, ct) {
                a.insert("url".into(), json!(false));
                return apply_filters(ctx, "get_avatar_data", Value::Object(a), &[subj]);
            }
            if c.user_id > 0 {
                user = crate::links::ok_or_log(rf_models::users::get_user_by(ctx, "id", &c.user_id.to_string()));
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
            email_hash = hex::encode(Sha256::digest(email.trim().to_lowercase().as_bytes()));
        }
    }
    if !email_hash.is_empty() {
        a.insert("found_avatar".into(), json!(true));
    }
    let mut url_args: Vec<(String, Value)> = vec![
        ("s".into(), a.get("size").cloned().unwrap_or(json!(96))),
        ("d".into(), a.get("default").cloned().unwrap_or(Value::Null)),
        ("f".into(), if a.get("force_default").is_some_and(truthy) { json!("y") } else { json!(false) }),
        ("r".into(), a.get("rating").cloned().unwrap_or(Value::Null)),
    ];
    if a.get("default").map(to_php_string).as_deref() == Some("initials") {
        let mut name = String::new();
        if let Some(u) = &user {
            let first = to_php_string(&rf_models::users::get_user_meta(ctx, u.id, "first_name", true));
            let last = to_php_string(&rf_models::users::get_user_meta(ctx, u.id, "last_name", true));
            if !u.display_name.is_empty() {
                name = u.display_name.clone();
            } else if !first.is_empty() && !last.is_empty() {
                let f = rf_l10n::_x(ctx, "%1$s %2$s", "Display name based on first name and last name", "default");
                name = crate::nav::php_sprintf_strs(&f, &[first, last]);
            } else {
                name = u.user_login.clone();
            }
        } else if let AvatarSubject::Comment(c) = id_or_email {
            name = c.comment_author.clone();
        } else if let AvatarSubject::Email(s) = id_or_email
            && let Some(p) = s.find('@') {
                name = s[..p].replace(['.', '_', '-'], " ");
            }
        if !name.is_empty() {
            static CJK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
                regex::Regex::new(r"\p{Han}|\p{Hiragana}|\p{Katakana}|\p{Hangul}").expect("static regex")
            });
            let initials: String = if !name.contains(' ') || CJK.is_match(&name) {
                name.chars().take(2).collect()
            } else {
                // `mb_substr( $name, strrpos( $name, ' ' ) + 1, 1 )`: WordPress passes the
                // *byte* offset of the last space as a *character* offset.
                let first: String = name.chars().take(1).collect();
                let last_start = name.rfind(' ').map(|p| p + 1).unwrap_or(0);
                let last: String = name.chars().skip(last_start).take(1).collect();
                first + &last
            };
            url_args.push(("initials".into(), json!(initials)));
        }
    }
    let filtered: Vec<(String, String)> = url_args
        .into_iter()
        .filter(|(_, v)| truthy(v))
        .map(|(k, v)| (k, rf_core::util::rawurlencode(&to_php_string(&v))))
        .collect();
    let pairs: Vec<(&str, Option<&str>)> = filtered.iter().map(|(k, v)| (k.as_str(), Some(v.as_str()))).collect();
    let url = rf_core::util::add_query_arg(&pairs, &format!("https://secure.gravatar.com/avatar/{email_hash}"));
    let url = apply_filters(ctx, "get_avatar_url", json!(url), &[subj.clone(), Value::Object(a.clone())]);
    a.insert("url".into(), url);
    apply_filters(ctx, "get_avatar_data", Value::Object(a), &[subj])
}

/// `get_avatar( $id_or_email, $size, $default_value, $alt, $args )` (`false` → `None`).
pub fn get_avatar(ctx: &Ctx, id_or_email: &AvatarSubject, size: i64, default_value: &str, alt: &str, args: &Value) -> Option<String> {
    let avatar_default = {
        let v = opt(ctx, "avatar_default");
        if v.is_null() || v == Value::Bool(false) { json!("mystery") } else { v }
    };
    let defaults = json!({
        "size": 96,
        "height": null,
        "width": null,
        "default": avatar_default,
        "force_default": false,
        "rating": opt(ctx, "avatar_rating"),
        "scheme": null,
        "alt": "",
        "class": null,
        "force_display": false,
        "loading": null,
        "fetchpriority": null,
        "decoding": null,
        "extra_attr": "",
    });
    let mut a: Map<String, Value> = match args {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    a.insert("size".into(), json!(size));
    a.insert("default".into(), json!(default_value));
    a.insert("alt".into(), json!(alt));
    let mut a: Map<String, Value> = match wp_parse_args(&Value::Object(a), &defaults) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if !a.get("height").is_some_and(truthy) {
        let s = a["size"].clone();
        a.insert("height".into(), s);
    }
    if !a.get("width").is_some_and(truthy) {
        let s = a["size"].clone();
        a.insert("width".into(), s);
    }
    let lo = crate::query::loading_optimization_attributes(ctx, "img", &Value::Object(a.clone()), "get_avatar");
    for (k, v) in lo {
        a.insert(k, v);
    }
    let subj = id_or_email.to_value();
    let filter_out = |ctx: &Ctx, avatar: Value, a: &Map<String, Value>| -> Value {
        apply_filters(
            ctx,
            "get_avatar",
            avatar,
            &[
                subj.clone(),
                a.get("size").cloned().unwrap_or(Value::Null),
                a.get("default").cloned().unwrap_or(Value::Null),
                a.get("alt").cloned().unwrap_or(Value::Null),
                Value::Object(a.clone()),
            ],
        )
    };
    let pre = apply_filters(ctx, "pre_get_avatar", Value::Null, &[subj.clone(), Value::Object(a.clone())]);
    if !pre.is_null() {
        let v = filter_out(ctx, pre, &a);
        return if truthy(&v) { Some(to_php_string(&v)) } else { None };
    }
    if !a.get("force_display").is_some_and(truthy) && !truthy(&opt(ctx, "show_avatars")) {
        return None;
    }
    let mut a2 = a.clone();
    a2.insert("size".into(), json!(value_intval(&a["size"]) * 2));
    let url2x = get_avatar_url(ctx, id_or_email, &Value::Object(a2)).unwrap_or_default();
    let a = match get_avatar_data(ctx, id_or_email, &Value::Object(a)) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let url = a.get("url").cloned().unwrap_or(Value::Bool(false));
    if !truthy(&url) {
        return None;
    }
    let url = to_php_string(&url);
    let mut class: Vec<String> = vec!["avatar".into(), format!("avatar-{}", value_intval(&a["size"])), "photo".into()];
    if !a.get("found_avatar").is_some_and(truthy) || a.get("force_default").is_some_and(truthy) {
        class.push("avatar-default".into());
    }
    match a.get("class") {
        Some(Value::Array(c)) => class.extend(c.iter().map(to_php_string)),
        Some(v) if truthy(v) => class.push(to_php_string(v)),
        _ => {}
    }
    let mut extra = a.get("extra_attr").map(to_php_string).unwrap_or_default();
    for (key, allowed) in [
        ("loading", &["lazy", "eager"][..]),
        ("fetchpriority", &["high", "low", "auto"][..]),
        ("decoding", &["async", "sync", "auto"][..]),
    ] {
        let val = a.get(key).and_then(|v| v.as_str()).unwrap_or("");
        if allowed.contains(&val) && !crate::preg::preg_test(&format!(r"\b{key}\s*="), &extra) {
            if !extra.is_empty() {
                extra.push(' ');
            }
            extra.push_str(&format!("{key}='{val}'"));
        }
    }
    let avatar = format!(
        "<img alt='{}' src='{}' srcset='{} 2x' class='{}' height='{}' width='{}' {extra}/>",
        esc_attr(ctx, &a.get("alt").map(to_php_string).unwrap_or_default()),
        esc_url(ctx, &url),
        esc_url(ctx, &url2x),
        esc_attr(ctx, &class.join(" ")),
        value_intval(a.get("height").unwrap_or(&Value::Null)),
        value_intval(a.get("width").unwrap_or(&Value::Null)),
    );
    let v = filter_out(ctx, json!(avatar), &a);
    if truthy(&v) { Some(to_php_string(&v)) } else { None }
}

/// `get_avatar()` output as the plain string PHP would echo (empty for `false`).
pub fn get_avatar_html(ctx: &Ctx, id_or_email: &AvatarSubject, size: i64) -> String {
    get_avatar(ctx, id_or_email, size, "", "", &Value::Null).unwrap_or_default()
}
