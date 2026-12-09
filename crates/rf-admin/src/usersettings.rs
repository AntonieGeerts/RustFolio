//! User interface settings stored in the `wp-settings-{$user_id}` cookie and the
//! `user-settings` user option (`wp-includes/option.php`: `wp_user_settings()`,
//! `get_user_setting()`, `set_user_setting()`, `delete_user_setting()`,
//! `get_all_user_settings()`, `wp_set_all_user_settings()`, `delete_all_user_settings()`).

use indexmap::IndexMap;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};

/// `$_updated_user_settings` plus the `$_COOKIE` value set by `wp_user_settings()`.
#[derive(Default)]
pub struct UserSettingsState {
    pub updated: Option<IndexMap<String, String>>,
    pub cookie_override: Option<String>,
}

fn strip(s: &str, keep_dash: bool) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '=' || *c == '&' || *c == '_' || (keep_dash && *c == '-')).collect()
}

fn parse(qs: &str) -> IndexMap<String, String> {
    let v = rf_core::http::parse_str(qs);
    match v {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, to_php_string(&v))).collect(),
        _ => IndexMap::new(),
    }
}

fn cookie(ctx: &Ctx, user_id: u64) -> Option<String> {
    let st = ctx.st::<UserSettingsState>();
    if let Some(c) = st.borrow().cookie_override.clone() {
        return Some(c);
    }
    ctx.req.cookie(&format!("wp-settings-{user_id}")).map(str::to_string)
}

/// `wp_user_settings()`: sync the settings cookie with the user option.
pub fn wp_user_settings(ctx: &Ctx) {
    if !ctx.is_admin() || ctx.env().doing_ajax {
        return;
    }
    let user_id = ctx.current_user_id();
    if user_id == 0 {
        return;
    }
    let settings = {
        let v = rf_models::users::get_user_option(ctx, "user-settings", user_id);
        if v == Value::Bool(false) { String::new() } else { to_php_string(&v) }
    };
    if let Some(c) = ctx.req.cookie(&format!("wp-settings-{user_id}")) {
        let c: String = c.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '=' || *c == '&' || *c == '_').collect();
        if c == settings {
            return;
        }
        let last_saved = rf_core::php::value_intval(&rf_models::users::get_user_option(ctx, "user-settings-time", user_id));
        let current = ctx
            .req
            .cookie(&format!("wp-settings-time-{user_id}"))
            .map(|t| rf_core::php::intval(&t.chars().filter(char::is_ascii_digit).collect::<String>()))
            .unwrap_or(0);
        if current > last_saved {
            let _ = rf_models::users::update_user_option(ctx, user_id, "user-settings", json!(c), false);
            let _ = rf_models::users::update_user_option(ctx, user_id, "user-settings-time", json!(ctx.time() - 5), false);
            return;
        }
    }
    let secure = rf_core::links::admin_url(ctx, "").starts_with("https:");
    let path = rf_auth::constants::cookie_constants(ctx).sitecookiepath.clone();
    let year = 365 * 24 * 3600;
    ctx.set_cookie(&format!("wp-settings-{user_id}"), &settings, ctx.time() + year, &path, "", secure, false);
    ctx.set_cookie(&format!("wp-settings-time-{user_id}"), &ctx.time().to_string(), ctx.time() + year, &path, "", secure, false);
    ctx.st::<UserSettingsState>().borrow_mut().cookie_override = Some(settings);
}

/// `get_all_user_settings()`.
pub fn get_all_user_settings(ctx: &Ctx) -> IndexMap<String, String> {
    let user_id = ctx.current_user_id();
    if user_id == 0 {
        return IndexMap::new();
    }
    if let Some(u) = ctx.st::<UserSettingsState>().borrow().updated.clone() {
        return u;
    }
    let mut settings = IndexMap::new();
    if let Some(c) = cookie(ctx, user_id) {
        let c = strip(&c, true);
        if c.find('=').is_some_and(|p| p > 0) {
            settings = parse(&c);
        }
    } else {
        let o = rf_models::users::get_user_option(ctx, "user-settings", user_id);
        if let Value::String(s) = o
            && !s.is_empty()
        {
            settings = parse(&s);
        }
    }
    ctx.st::<UserSettingsState>().borrow_mut().updated = Some(settings.clone());
    settings
}

/// `get_user_setting( $name, $default_value )`.
pub fn get_user_setting(ctx: &Ctx, name: &str, default: &str) -> String {
    get_all_user_settings(ctx).get(name).cloned().unwrap_or_else(|| default.to_string())
}

/// `get_user_setting( $name )` → `None` for `false`.
pub fn get_user_setting_opt(ctx: &Ctx, name: &str) -> Option<String> {
    get_all_user_settings(ctx).get(name).cloned()
}

/// `wp_set_all_user_settings( $user_settings )`.
pub fn wp_set_all_user_settings(ctx: &Ctx, settings: &IndexMap<String, String>) -> bool {
    let user_id = ctx.current_user_id();
    if user_id == 0 {
        return false;
    }
    let clean = |s: &str| -> String { s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect() };
    let mut out = String::new();
    for (name, value) in settings {
        let n = clean(name);
        let v = clean(value);
        if !n.is_empty() && n != "0" {
            out.push_str(&format!("{n}={v}&"));
        }
    }
    let out = out.trim_end_matches('&').to_string();
    ctx.st::<UserSettingsState>().borrow_mut().updated = Some(parse(&out));
    let _ = rf_models::users::update_user_option(ctx, user_id, "user-settings", json!(out), false);
    let _ = rf_models::users::update_user_option(ctx, user_id, "user-settings-time", json!(ctx.time()), false);
    true
}

/// `set_user_setting( $name, $value )`.
pub fn set_user_setting(ctx: &Ctx, name: &str, value: &str) -> bool {
    let mut all = get_all_user_settings(ctx);
    all.insert(name.to_string(), value.to_string());
    wp_set_all_user_settings(ctx, &all)
}

/// `delete_user_setting( $names )`.
pub fn delete_user_setting(ctx: &Ctx, names: &[&str]) -> bool {
    let mut all = get_all_user_settings(ctx);
    let mut deleted = false;
    for n in names {
        if all.shift_remove(*n).is_some() {
            deleted = true;
        }
    }
    if deleted { wp_set_all_user_settings(ctx, &all) } else { false }
}

/// `delete_all_user_settings()`.
pub fn delete_all_user_settings(ctx: &Ctx) {
    let user_id = ctx.current_user_id();
    if user_id == 0 {
        return;
    }
    let _ = rf_models::users::update_user_option(ctx, user_id, "user-settings", json!(""), false);
    let path = rf_auth::constants::cookie_constants(ctx).sitecookiepath.clone();
    ctx.set_cookie(&format!("wp-settings-{user_id}"), " ", ctx.time() - 365 * 24 * 3600, &path, "", false, false);
}
