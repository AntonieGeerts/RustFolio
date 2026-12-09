//! Users API (wp-includes/user.php, class-wp-user.php, pluggable `get_user_by()` /
//! `wp_set_current_user()`; wp-admin/includes/user.php `wp_delete_user()`). OWNER: people agent.
//!
//! A [`User`] (`WP_User`) carries its database row plus `roles`, `caps` and `allcaps`
//! resolved for the current site. Raw rows are cached per request in the object cache
//! (`users`, `userlogins`, `userslugs`, `useremail` groups) exactly like WordPress.

pub mod accents;
pub mod date_create;
pub mod date_query;
pub mod meta_query;
pub mod query;
pub mod util;

use crate::roles::{caps_to_value, wp_roles};
use crate::types::User;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, DbRow, RfResult, Value, WpError, json};
use serde_json::Map;
use util::{arg_s, arg_true, empty, isset, mb_strlen, mb_substr, sanitize_title, sanitize_user, vs};

pub use query::{UserQuery, UserQueryResult, get_users};

/// Columns of `wp_users` (the `WP_User->data` properties), in table order.
pub const USER_COLUMNS: [&str; 10] = [
    "ID",
    "user_login",
    "user_pass",
    "user_nicename",
    "user_email",
    "user_url",
    "user_registered",
    "user_activation_key",
    "user_status",
    "display_name",
];

impl User {
    /// Build from a cached `users` object-cache value (a row object).
    pub fn from_value(v: &Value) -> User {
        let s = |k: &str| v.get(k).map(to_php_string).unwrap_or_default();
        User {
            id: rf_core::php::absint(v.get("ID").unwrap_or(&Value::Null)),
            user_login: s("user_login"),
            user_pass: s("user_pass"),
            user_nicename: s("user_nicename"),
            user_email: s("user_email"),
            user_url: s("user_url"),
            user_registered: s("user_registered"),
            user_activation_key: s("user_activation_key"),
            user_status: rf_core::php::intval(&s("user_status")),
            display_name: s("display_name"),
            ..Default::default()
        }
    }

    /// The `WP_User->data` row as a PHP-like object (all values strings, as from `$wpdb`).
    pub fn data_value(&self) -> Value {
        json!({
            "ID": self.id.to_string(), "user_login": self.user_login, "user_pass": self.user_pass,
            "user_nicename": self.user_nicename, "user_email": self.user_email, "user_url": self.user_url,
            "user_registered": self.user_registered, "user_activation_key": self.user_activation_key,
            "user_status": self.user_status.to_string(), "display_name": self.display_name
        })
    }

    /// A PHP-like representation of the whole `WP_User` object (for hooks):
    /// `{data, ID, caps, cap_key, roles, allcaps, filter}`.
    pub fn to_value(&self) -> Value {
        json!({
            "data": self.data_value(),
            "ID": self.id,
            "caps": caps_to_value(&self.caps),
            "cap_key": "",
            "roles": self.roles,
            "allcaps": caps_to_value(&self.allcaps),
            "filter": Value::Null,
        })
    }

    /// `json_encode( $user )` / the `WP_User` object passed to hooks, exactly like PHP:
    /// `{data, ID, caps, cap_key, roles, allcaps, filter}` with `cap_key` =
    /// `{prefix}capabilities` (an anonymous user, ID 0, has `cap_key` null).
    pub fn to_value_ctx(&self, ctx: &Ctx) -> Value {
        let mut v = self.to_value();
        v["cap_key"] = if self.id > 0 { json!(cap_key(ctx)) } else { Value::Null };
        if self.id == 0 {
            v["data"] = json!({});
        }
        // Empty PHP arrays encode as `[]`.
        for k in ["caps", "allcaps"] {
            if v[k].as_object().is_some_and(|m| m.is_empty()) {
                v[k] = json!([]);
            }
        }
        v
    }

    /// `WP_User::to_array()` (the data row).
    pub fn to_array(&self) -> Value {
        self.data_value()
    }

    /// A column value by name (`$user->data->$key`), if `key` is a column.
    pub fn column(&self, key: &str) -> Option<String> {
        Some(match key {
            "ID" => self.id.to_string(),
            "user_login" => self.user_login.clone(),
            "user_pass" => self.user_pass.clone(),
            "user_nicename" => self.user_nicename.clone(),
            "user_email" => self.user_email.clone(),
            "user_url" => self.user_url.clone(),
            "user_registered" => self.user_registered.clone(),
            "user_activation_key" => self.user_activation_key.clone(),
            "user_status" => self.user_status.to_string(),
            "display_name" => self.display_name.clone(),
            _ => return None,
        })
    }
}

/// `is_user_member_of_blog( $user_id, $blog_id )` (single site: any existing user).
/// `user_id = 0` means the current user.
pub fn is_user_member_of_blog(ctx: &Ctx, user_id: u64, _blog_id: u64) -> RfResult<bool> {
    let user_id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    if user_id == 0 {
        return Ok(false);
    }
    Ok(get_userdata(ctx, user_id)?.is_some())
}

/// `wp_register_persisted_preferences_meta()` (user.php, hooked to `init` in PHP): registers
/// the `{prefix}persisted_preferences` user meta for the REST API. Not called by
/// [`crate::register`] (rf-rest registers the same key); call it at boot instead of a
/// crate-local copy.
pub fn wp_register_persisted_preferences_meta(b: &mut rf_core::AppBuilder) -> bool {
    let key = format!("{}persisted_preferences", b.cfg.table_prefix);
    crate::meta::register_meta(
        b,
        "user",
        &key,
        crate::meta::RegisterMetaArgs {
            r#type: "object".into(),
            single: true,
            show_in_rest: json!({
                "name": "persisted_preferences",
                "type": "object",
                "schema": {
                    "type": "object",
                    "context": ["edit"],
                    "properties": {
                        "_modified": {
                            "description": "The date and time the preferences were updated.",
                            "type": "string",
                            "format": "date-time",
                            "readonly": false
                        }
                    },
                    "additionalProperties": true
                }
            }),
            ..Default::default()
        },
    )
}

/// The capabilities meta key for the current site (`$wpdb->get_blog_prefix() . 'capabilities'`).
pub fn cap_key(ctx: &Ctx) -> String {
    format!("{}capabilities", ctx.db().prefix)
}

/// The user level meta key (`{prefix}user_level`).
pub fn user_level_key(ctx: &Ctx) -> String {
    format!("{}user_level", ctx.db().prefix)
}

fn back_compat_key(ctx: &Ctx, key: &str) -> String {
    let p = &ctx.db().prefix;
    match key {
        "user_firstname" => "first_name".into(),
        "user_lastname" => "last_name".into(),
        "user_description" => "description".into(),
        "user_level" => format!("{p}user_level"),
        k if k == format!("{p}usersettings") => format!("{p}user-settings"),
        k if k == format!("{p}usersettingstime") => format!("{p}user-settings-time"),
        k => k.to_string(),
    }
}

/// `WP_User::__get()` / `WP_User::get()`: a column, else user meta (single).
pub fn user_get(ctx: &Ctx, user: &User, key: &str) -> Value {
    if key == "id" {
        return json!(user.id);
    }
    if let Some(c) = user.column(key) {
        return Value::String(c);
    }
    let key = back_compat_key(ctx, key);
    get_user_meta_single(ctx, user.id, &key)
}

/// `WP_User::has_prop()` / `__isset()`.
pub fn user_has_prop(ctx: &Ctx, user: &User, key: &str) -> bool {
    if user.column(key).is_some() {
        return true;
    }
    let key = back_compat_key(ctx, key);
    crate::meta::metadata_exists(ctx, "user", user.id, &key).unwrap_or(false)
}

/// `WP_User::get_data_by( $field, $value )` — the raw row (cached).
pub fn get_data_by(ctx: &Ctx, field: &str, value: &str) -> RfResult<Option<User>> {
    let field = if field == "ID" { "id" } else { field };
    let value: String = if field == "id" {
        if !rf_core::php::is_numeric(value) {
            return Ok(None);
        }
        let n = rf_core::php::floatval(value) as i64;
        if n < 1 {
            return Ok(None);
        }
        n.to_string()
    } else {
        value.trim().to_string()
    };
    if value.is_empty() {
        return Ok(None);
    }
    let (cached_id, db_field, value) = match field {
        "id" => (Some(value.clone()), "ID", value),
        "slug" => (ctx.cache.borrow_mut().get(&value, "userslugs").map(|v| to_php_string(&v)), "user_nicename", value),
        "email" => (ctx.cache.borrow_mut().get(&value, "useremail").map(|v| to_php_string(&v)), "user_email", value),
        "login" => {
            let v = sanitize_user(ctx, &value, false);
            (ctx.cache.borrow_mut().get(&v, "userlogins").map(|v| to_php_string(&v)), "user_login", v)
        }
        _ => return Ok(None),
    };
    if let Some(id) = cached_id
        && let Some(u) = ctx.cache.borrow_mut().get(&id, "users")
            && u.is_object() {
                return Ok(Some(User::from_value(&u)));
            }
    let sql = format!("SELECT * FROM {} WHERE {db_field} = ? LIMIT 1", ctx.db().users());
    let Some(row) = ctx.db().get_row(&sql, (value.as_str(),))? else {
        return Ok(None);
    };
    let user = User::from_row(&row);
    update_user_caches(ctx, &row.to_value());
    Ok(Some(user))
}

/// `update_user_caches( $user )` (row object).
pub fn update_user_caches(ctx: &Ctx, row: &Value) {
    let id = row.get("ID").map(to_php_string).unwrap_or_default();
    if id.is_empty() || id == "0" {
        return;
    }
    let mut c = ctx.cache.borrow_mut();
    c.add(&id, row.clone(), "users");
    c.add(&row.get("user_login").map(to_php_string).unwrap_or_default(), json!(id), "userlogins");
    c.add(&row.get("user_nicename").map(to_php_string).unwrap_or_default(), json!(id), "userslugs");
    let email = row.get("user_email").map(to_php_string).unwrap_or_default();
    if !email.is_empty() {
        c.add(&email, json!(id), "useremail");
    }
}

/// `cache_users( $user_ids )` — prime user rows and meta for many users at once.
pub fn cache_users(ctx: &Ctx, ids: &[u64]) -> RfResult<()> {
    let missing: Vec<String> = {
        let c = ctx.cache.borrow();
        ids.iter().filter(|i| **i > 0 && !c.contains(&i.to_string(), "users")).map(u64::to_string).collect()
    };
    if !missing.is_empty() {
        let rows = ctx.db().get_results(&format!("SELECT * FROM {} WHERE ID IN ({})", ctx.db().users(), missing.join(",")), ())?;
        for r in rows {
            update_user_caches(ctx, &r.to_value());
        }
    }
    crate::meta::update_meta_cache(ctx, "user", ids).map(|_| ())
}

/// `WP_User::init()` + `for_site()`: resolve caps/roles/allcaps from the capabilities meta.
pub fn init_user_caps(ctx: &Ctx, user: &mut User) {
    let caps = if user.id > 0 { get_user_meta_single(ctx, user.id, &cap_key(ctx)) } else { Value::Null };
    user.caps = match &caps {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), truthy(v))).collect(),
        // A PHP list (e.g. a:1:{i:0;...}) has integer keys.
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), truthy(v))).collect(),
        _ => IndexMap::new(),
    };
    get_role_caps(ctx, user);
}

/// `WP_User::get_role_caps()`: recompute `roles` and `allcaps` from `caps`.
pub fn get_role_caps(ctx: &Ctx, user: &mut User) -> IndexMap<String, bool> {
    let roles = wp_roles(ctx);
    let roles = roles.borrow();
    user.roles = user.caps.keys().filter(|k| roles.is_role(k)).cloned().collect();
    let mut all: IndexMap<String, bool> = IndexMap::new();
    for r in &user.roles {
        if let Some(role) = roles.get_role(r) {
            for (k, v) in &role.capabilities {
                all.insert(k.clone(), *v);
            }
        }
    }
    for (k, v) in &user.caps {
        all.insert(k.clone(), *v);
    }
    user.allcaps = all.clone();
    all
}

/// `new WP_User( $id )`: load a user by ID (an anonymous user object with ID 0 if missing).
pub fn wp_user(ctx: &Ctx, id: u64) -> RfResult<User> {
    Ok(get_userdata(ctx, id)?.unwrap_or_default())
}

/// `get_user_by( $field, $value )` (`id`/`ID`, `slug`, `email`, `login`).
pub fn get_user_by(ctx: &Ctx, field: &str, value: &str) -> RfResult<Option<User>> {
    let Some(mut user) = get_data_by(ctx, field, value)? else {
        return Ok(None);
    };
    init_user_caps(ctx, &mut user);
    Ok(Some(user))
}

/// `get_userdata( $user_id )`.
pub fn get_userdata(ctx: &Ctx, id: u64) -> RfResult<Option<User>> {
    if id == 0 {
        return Ok(None);
    }
    get_user_by(ctx, "id", &id.to_string())
}

/// `get_user( $user_id )` (alias of `get_user_by( 'id' )`).
pub fn get_user(ctx: &Ctx, id: u64) -> RfResult<Option<User>> {
    get_userdata(ctx, id)
}

/// `wp_get_current_user()` — the current user (ID 0 when logged out).
pub fn wp_get_current_user(ctx: &Ctx) -> User {
    let id = ctx.current_user_id();
    if id == 0 {
        return User::default();
    }
    match get_userdata(ctx, id) {
        Ok(Some(u)) => u,
        Ok(None) => User::default(),
        Err(e) => {
            tracing::error!("wp_get_current_user: {e}");
            User::default()
        }
    }
}

/// `get_current_user_id()`.
pub fn get_current_user_id(ctx: &Ctx) -> u64 {
    ctx.current_user_id()
}

/// `wp_set_current_user( $id )` — sets the ID and fires `set_current_user`.
pub fn wp_set_current_user(ctx: &Ctx, id: u64) -> User {
    ctx.set_current_user_id(id);
    let u = wp_get_current_user(ctx);
    ctx.set_current_user_id(u.id);
    do_action(ctx, "set_current_user", &[]);
    u
}

/// `is_user_logged_in()`.
pub fn is_user_logged_in(ctx: &Ctx) -> bool {
    wp_get_current_user(ctx).exists()
}

// ---------------------------------------------------------------------------------------
// WP_User role & capability mutation.

fn save_caps(ctx: &Ctx, user: &User) -> RfResult<()> {
    update_user_meta(ctx, user.id, &cap_key(ctx), caps_to_value(&user.caps))?;
    Ok(())
}

/// `WP_User::level_reduction()` over `allcaps`: the highest `level_N` capability.
pub fn level_from_caps(allcaps: &IndexMap<String, bool>) -> i64 {
    static LEVEL: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^level_(10|[0-9])$").unwrap());
    allcaps
        .keys()
        .filter_map(|k| LEVEL.captures(k).and_then(|c| c[1].parse::<i64>().ok()))
        .fold(0, i64::max)
}

/// `WP_User::update_user_level_from_caps()`.
pub fn update_user_level_from_caps(ctx: &Ctx, user: &User) -> RfResult<()> {
    let level = level_from_caps(&user.allcaps);
    update_user_meta(ctx, user.id, &user_level_key(ctx), json!(level))?;
    Ok(())
}

/// `WP_User::add_role()`.
pub fn user_add_role(ctx: &Ctx, user: &mut User, role: &str) -> RfResult<()> {
    if role.is_empty() || user.roles.iter().any(|r| r == role) {
        return Ok(());
    }
    user.caps.insert(role.to_string(), true);
    save_caps(ctx, user)?;
    get_role_caps(ctx, user);
    update_user_level_from_caps(ctx, user)?;
    do_action(ctx, "add_user_role", &[json!(user.id), json!(role)]);
    Ok(())
}

/// `WP_User::remove_role()`.
pub fn user_remove_role(ctx: &Ctx, user: &mut User, role: &str) -> RfResult<()> {
    if !user.roles.iter().any(|r| r == role) {
        return Ok(());
    }
    user.caps.shift_remove(role);
    save_caps(ctx, user)?;
    get_role_caps(ctx, user);
    update_user_level_from_caps(ctx, user)?;
    do_action(ctx, "remove_user_role", &[json!(user.id), json!(role)]);
    Ok(())
}

/// `WP_User::set_role()` (`""` removes all roles).
pub fn user_set_role(ctx: &Ctx, user: &mut User, role: &str) -> RfResult<()> {
    if user.roles.len() == 1 && user.roles[0] == role {
        return Ok(());
    }
    for old in user.roles.clone() {
        user.caps.shift_remove(&old);
    }
    let old_roles = user.roles.clone();
    if !role.is_empty() {
        user.caps.insert(role.to_string(), true);
        user.roles = vec![role.to_string()];
    } else {
        user.roles = Vec::new();
    }
    save_caps(ctx, user)?;
    get_role_caps(ctx, user);
    update_user_level_from_caps(ctx, user)?;
    for old in &old_roles {
        if old.is_empty() || old == role {
            continue;
        }
        do_action(ctx, "remove_user_role", &[json!(user.id), json!(old)]);
    }
    if !role.is_empty() && !old_roles.iter().any(|r| r == role) {
        do_action(ctx, "add_user_role", &[json!(user.id), json!(role)]);
    }
    do_action(ctx, "set_user_role", &[json!(user.id), json!(role), json!(old_roles)]);
    Ok(())
}

/// `WP_User::add_cap( $cap, $grant )`.
pub fn user_add_cap(ctx: &Ctx, user: &mut User, cap: &str, grant: bool) -> RfResult<()> {
    user.caps.insert(cap.to_string(), grant);
    save_caps(ctx, user)?;
    get_role_caps(ctx, user);
    update_user_level_from_caps(ctx, user)
}

/// `WP_User::remove_cap( $cap )`.
pub fn user_remove_cap(ctx: &Ctx, user: &mut User, cap: &str) -> RfResult<()> {
    if !user.caps.contains_key(cap) {
        return Ok(());
    }
    user.caps.shift_remove(cap);
    save_caps(ctx, user)?;
    get_role_caps(ctx, user);
    update_user_level_from_caps(ctx, user)
}

/// `WP_User::remove_all_caps()`.
pub fn user_remove_all_caps(ctx: &Ctx, user: &mut User) -> RfResult<()> {
    user.caps.clear();
    delete_user_meta(ctx, user.id, &cap_key(ctx), None)?;
    delete_user_meta(ctx, user.id, &user_level_key(ctx), None)?;
    get_role_caps(ctx, user);
    Ok(())
}

// ---------------------------------------------------------------------------------------
// User meta & options.

/// `get_user_meta( $user_id, $key, $single )`: single value, list of values, or (empty key)
/// a map of all meta (`key => [values]`).
pub fn get_user_meta(ctx: &Ctx, user_id: u64, key: &str, single: bool) -> Value {
    if key.is_empty() {
        return match crate::meta::get_metadata(ctx, "user", user_id, "", false) {
            Ok(Value::Object(m)) => Value::Object(m),
            _ => Value::Object(Map::new()),
        };
    }
    if single {
        get_user_meta_single(ctx, user_id, key)
    } else {
        crate::meta::get_metadata(ctx, "user", user_id, key, false).unwrap_or_else(|_| Value::Array(Vec::new()))
    }
}

/// `get_user_meta( $user_id, $key, true )`.
pub fn get_user_meta_single(ctx: &Ctx, user_id: u64, key: &str) -> Value {
    crate::meta::get_metadata(ctx, "user", user_id, key, true).unwrap_or_else(|_| Value::String(String::new()))
}

/// `add_user_meta()`.
pub fn add_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: Value, unique: bool) -> RfResult<Option<u64>> {
    crate::meta::add_metadata(ctx, "user", user_id, key, value, unique)
}

/// `update_user_meta()` (`prev_value` optional).
pub fn update_user_meta_prev(ctx: &Ctx, user_id: u64, key: &str, value: Value, prev: Option<&Value>) -> RfResult<bool> {
    crate::meta::update_metadata(ctx, "user", user_id, key, value, prev.unwrap_or(&Value::String(String::new())))
}

/// `update_user_meta()`.
pub fn update_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: Value) -> RfResult<bool> {
    crate::meta::update_metadata(ctx, "user", user_id, key, value, &Value::String(String::new()))
}

/// `delete_user_meta()` (`value` None = any).
pub fn delete_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: Option<&Value>) -> RfResult<bool> {
    crate::meta::delete_metadata(ctx, "user", user_id, key, value.unwrap_or(&Value::String(String::new())), false)
}

/// `get_user_option( $option, $user )` (user 0 = current user). `false` when not set.
pub fn get_user_option(ctx: &Ctx, option: &str, user_id: u64) -> Value {
    let user_id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    let user = match get_userdata(ctx, user_id) {
        Ok(Some(u)) => u,
        _ => return Value::Bool(false),
    };
    let prefixed = format!("{}{option}", ctx.db().prefix);
    let result = if user_has_prop(ctx, &user, &prefixed) {
        user_get(ctx, &user, &prefixed)
    } else if user_has_prop(ctx, &user, option) {
        user_get(ctx, &user, option)
    } else {
        Value::Bool(false)
    };
    apply_filters(ctx, &format!("get_user_option_{option}"), result, &[json!(option), user.to_value_ctx(ctx)])
}

/// `update_user_option( $user_id, $option_name, $newvalue, $is_global )`.
pub fn update_user_option(ctx: &Ctx, user_id: u64, option: &str, value: Value, is_global: bool) -> RfResult<bool> {
    let key = if is_global { option.to_string() } else { format!("{}{option}", ctx.db().prefix) };
    update_user_meta(ctx, user_id, &key, value)
}

/// `delete_user_option()`.
pub fn delete_user_option(ctx: &Ctx, user_id: u64, option: &str, is_global: bool) -> RfResult<bool> {
    let key = if is_global { option.to_string() } else { format!("{}{option}", ctx.db().prefix) };
    delete_user_meta(ctx, user_id, &key, None)
}

/// `wp_get_user_contact_methods( $user )` (empty by default; `user_contactmethods` filter).
pub fn wp_get_user_contact_methods(ctx: &Ctx, user: Option<&User>) -> IndexMap<String, String> {
    let u = user.map(User::to_value).unwrap_or(Value::Null);
    let v = apply_filters(ctx, "user_contactmethods", Value::Array(vec![]), &[u]);
    match v {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, to_php_string(&v))).collect(),
        _ => IndexMap::new(),
    }
}

/// `_get_additional_user_keys( $user )`.
pub fn get_additional_user_keys(ctx: &Ctx, user: Option<&User>) -> Vec<String> {
    let mut keys: Vec<String> = [
        "first_name",
        "last_name",
        "nickname",
        "description",
        "rich_editing",
        "syntax_highlighting",
        "infinite_scrolling",
        "comment_shortcuts",
        "admin_color",
        "use_ssl",
        "show_admin_bar_front",
        "locale",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    keys.extend(wp_get_user_contact_methods(ctx, user).into_keys());
    keys
}

// ---------------------------------------------------------------------------------------
// Caches.

/// `wp_cache_set_users_last_changed()`.
pub fn wp_cache_set_users_last_changed(ctx: &Ctx) {
    util::wp_cache_set_last_changed(ctx, "users");
}

/// `clean_user_cache( $user )`.
pub fn clean_user_cache(ctx: &Ctx, user: &User) {
    if !user.exists() {
        return;
    }
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete(&user.id.to_string(), "users");
        c.delete(&user.user_login, "userlogins");
        c.delete(&user.user_nicename, "userslugs");
        if !user.user_email.is_empty() {
            c.delete(&user.user_email, "useremail");
        }
        c.delete(&user.id.to_string(), "user_meta");
    }
    wp_cache_set_users_last_changed(ctx);
    do_action(ctx, "clean_user_cache", &[json!(user.id), user.to_value_ctx(ctx)]);
}

/// `clean_user_cache( $id )`.
pub fn clean_user_cache_id(ctx: &Ctx, id: u64) -> RfResult<()> {
    if let Some(u) = get_userdata(ctx, id)? {
        clean_user_cache(ctx, &u);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Lookups & validation.

/// `username_exists( $username )` → user ID.
pub fn username_exists(ctx: &Ctx, username: &str) -> RfResult<Option<u64>> {
    let id = get_user_by(ctx, "login", username)?.map(|u| u.id);
    let v = apply_filters(ctx, "username_exists", id.map(Value::from).unwrap_or(Value::Bool(false)), &[json!(username)]);
    Ok(if truthy(&v) { Some(rf_core::php::absint(&v)) } else { None })
}

/// `email_exists( $email )` → user ID.
pub fn email_exists(ctx: &Ctx, email: &str) -> RfResult<Option<u64>> {
    let id = get_user_by(ctx, "email", email)?.map(|u| u.id);
    let v = apply_filters(ctx, "email_exists", id.map(Value::from).unwrap_or(Value::Bool(false)), &[json!(email)]);
    Ok(if truthy(&v) { Some(rf_core::php::absint(&v)) } else { None })
}

/// `validate_username( $username )`.
pub fn validate_username(ctx: &Ctx, username: &str) -> bool {
    let s = sanitize_user(ctx, username, true);
    let valid = s == username && !s.is_empty() && s != "0";
    apply_filters_bool(ctx, "validate_username", valid, &[json!(username)])
}

/// `sanitize_user_field( $field, $value, $user_id, $context )` for string fields.
pub fn sanitize_user_field(ctx: &Ctx, field: &str, value: Value, user_id: u64, context: &str) -> Value {
    let int_field = field == "ID";
    let mut value = if int_field { json!(util::vi(&value)) } else { value };
    if context == "raw" {
        return value;
    }
    if !(value.is_string() || value.is_number()) {
        return value;
    }
    let prefixed = field.contains("user_");
    if context == "edit" {
        value = if prefixed {
            apply_filters(ctx, &format!("edit_{field}"), value, &[json!(user_id)])
        } else {
            apply_filters(ctx, &format!("edit_user_{field}"), value, &[json!(user_id)])
        };
        let s = to_php_string(&value);
        value = json!(if field == "description" { util::esc_html(ctx, &s) } else { util::esc_attr(ctx, &s) });
    } else if context == "db" {
        value = if prefixed {
            apply_filters(ctx, &format!("pre_{field}"), value, &[])
        } else {
            apply_filters(ctx, &format!("pre_user_{field}"), value, &[])
        };
    } else {
        value = if prefixed {
            apply_filters(ctx, field, value, &[json!(user_id), json!(context)])
        } else {
            apply_filters(ctx, &format!("user_{field}"), value, &[json!(user_id), json!(context)])
        };
    }
    if field == "user_url" {
        // esc_url() lives in rf-formatting; the `clean_url` filter lets it run here.
        value = apply_filters(ctx, "clean_url", value.clone(), &[value, json!("display")]);
    }
    if context == "attribute" {
        value = json!(util::esc_attr(ctx, &to_php_string(&value)));
    } else if context == "js" {
        value = json!(util::esc_js(ctx, &to_php_string(&value)));
    }
    if int_field {
        value = json!(util::vi(&value));
    }
    value
}

// ---------------------------------------------------------------------------------------
// Passwords (pluggable; mirrors rf-auth so rf-models can create users on its own).

/// `wp_hash_password( $password )` — WordPress 6.8+ bcrypt with SHA-384 pre-hashing
/// (`$wp$2y$10$...`).
pub fn wp_hash_password(ctx: &Ctx, password: &str) -> String {
    use base64::Engine;
    use hmac::{Hmac, Mac};
    if password.len() > 4096 {
        return "*".into();
    }
    if has_filter(ctx, "rf_wp_hash_password") {
        let v = apply_filters(ctx, "rf_wp_hash_password", Value::Null, &[json!(password)]);
        if let Value::String(s) = v {
            return s;
        }
    }
    let mut mac = <Hmac<sha2::Sha384> as Mac>::new_from_slice(b"wp-sha384").expect("hmac");
    mac.update(password.trim().as_bytes());
    let pre = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    match bcrypt::hash_with_result(pre, bcrypt::DEFAULT_COST) {
        Ok(h) => format!("$wp{}", h.format_for_version(bcrypt::Version::TwoY)),
        Err(_) => "*".into(),
    }
}

// ---------------------------------------------------------------------------------------
// Insert / update / delete.

fn ve(code: &str, msg: &str) -> WpError {
    WpError::new(code, msg)
}

/// `wp_insert_user( $userdata )`. `userdata` is the PHP array as a JSON object
/// (`ID`, `user_pass`, `user_login`, `user_nicename`, `user_url`, `user_email`, `display_name`,
/// `nickname`, `first_name`, `last_name`, `description`, `rich_editing`, `syntax_highlighting`,
/// `infinite_scrolling`, `comment_shortcuts`, `admin_color`, `use_ssl`, `user_registered`,
/// `user_activation_key`, `spam`, `show_admin_bar_front`, `role`, `locale`, `meta_input`).
/// The password is plaintext for new users and (as in WordPress) already hashed on update.
pub fn wp_insert_user(ctx: &Ctx, userdata: &Value) -> RfResult<Result<u64, WpError>> {
    let ud = match userdata {
        Value::Object(_) => userdata.clone(),
        _ => Value::Object(Map::new()),
    };
    let users_table = ctx.db().users();
    let mut update = false;
    let mut user_id: u64 = 0;
    let mut old_user: Option<User> = None;
    let user_pass: String;
    if arg_true(&ud, "ID") {
        user_id = rf_core::php::absint(&ud["ID"]);
        update = true;
        let Some(old) = get_userdata(ctx, user_id)? else {
            return Ok(Err(ve("invalid_user_id", "Invalid user ID.")));
        };
        user_pass = if arg_true(&ud, "user_pass") { arg_s(&ud, "user_pass") } else { old.user_pass.clone() };
        old_user = Some(old);
    } else {
        if !arg_true(&ud, "user_pass") {
            tracing::warn!(
                "wp_insert_user: The user_pass field is required when creating a new user. The user will need to reset their password before logging in."
            );
        }
        user_pass = wp_hash_password(ctx, &arg_s(&ud, "user_pass"));
    }

    let sanitized_login = sanitize_user(ctx, &arg_s(&ud, "user_login"), true);
    let pre_user_login = apply_filters_str(ctx, "pre_user_login", sanitized_login, &[]);
    let user_login = pre_user_login.trim().to_string();
    if user_login.is_empty() || user_login == "0" {
        return Ok(Err(ve("empty_user_login", "Cannot create a user with an empty login name.")));
    } else if mb_strlen(&user_login) > 60 {
        return Ok(Err(ve("user_login_too_long", "Username may not be longer than 60 characters.")));
    }
    if !update && username_exists(ctx, &user_login)?.is_some() {
        return Ok(Err(ve("existing_user_login", "Sorry, that username already exists!")));
    }
    let illegal = apply_filters(ctx, "illegal_user_logins", Value::Array(vec![]), &[]);
    let lower = user_login.to_lowercase();
    if util::as_str_list(&illegal).iter().any(|s| s.to_lowercase() == lower) {
        return Ok(Err(ve("invalid_username", "Sorry, that username is not allowed.")));
    }

    let mut user_nicename = if arg_true(&ud, "user_nicename") {
        sanitize_user(ctx, &arg_s(&ud, "user_nicename"), true)
    } else {
        mb_substr(&user_login, 50)
    };
    user_nicename = sanitize_title(ctx, &user_nicename, "", "save");
    user_nicename = apply_filters_str(ctx, "pre_user_nicename", user_nicename, &[]);
    if user_nicename.is_empty() || user_nicename == "0" {
        return Ok(Err(ve("empty_user_nicename", "Cannot create a user with an empty nicename.")));
    } else if mb_strlen(&user_nicename) > 50 {
        return Ok(Err(ve("user_nicename_too_long", "Nicename may not be longer than 50 characters.")));
    }
    let check_sql = format!("SELECT ID FROM {users_table} WHERE user_nicename = ? AND user_login != ? LIMIT 1");
    let mut check = ctx.db().get_var(&check_sql, (user_nicename.as_str(), user_login.as_str()))?;
    if check.is_some() {
        let mut suffix = 2;
        let mut alt = String::new();
        while check.is_some() {
            let base_length = 49 - suffix.to_string().len();
            alt = format!("{}-{suffix}", mb_substr(&user_nicename, base_length));
            check = ctx.db().get_var(&check_sql, (alt.as_str(), user_login.as_str()))?;
            suffix += 1;
        }
        user_nicename = alt;
    }

    let raw_email = arg_s(&ud, "user_email");
    let user_email = apply_filters_str(ctx, "pre_user_email", raw_email, &[]);
    let email_changed = match &old_user {
        None => true,
        Some(o) => !user_email.eq_ignore_ascii_case(&o.user_email),
    };
    if email_changed && !ctx.defined("WP_IMPORTING") && email_exists(ctx, &user_email)?.is_some() {
        return Ok(Err(ve("existing_user_email", "Sorry, that email address is already used!")));
    }
    let raw_url = arg_s(&ud, "user_url");
    let user_url = apply_filters_str(ctx, "pre_user_url", raw_url, &[]);
    if mb_strlen(&user_url) > 100 {
        return Ok(Err(ve("user_url_too_long", "User URL may not be longer than 100 characters.")));
    }
    let user_registered = if arg_true(&ud, "user_registered") { arg_s(&ud, "user_registered") } else { util::current_time_mysql(ctx, true) };
    let user_activation_key = arg_s(&ud, "user_activation_key");
    if arg_true(&ud, "spam") {
        return Ok(Err(ve("no_spam", "Sorry, marking a user as spam is only supported on Multisite.")));
    }

    // Meta.
    let mut meta = Map::new();
    let nickname = if arg_true(&ud, "nickname") { ud["nickname"].clone() } else { json!(user_login) };
    meta.insert("nickname".into(), apply_filters(ctx, "pre_user_nickname", nickname, &[]));
    let first_name = if arg_true(&ud, "first_name") { ud["first_name"].clone() } else { json!("") };
    meta.insert("first_name".into(), apply_filters(ctx, "pre_user_first_name", first_name, &[]));
    let last_name = if arg_true(&ud, "last_name") { ud["last_name"].clone() } else { json!("") };
    meta.insert("last_name".into(), apply_filters(ctx, "pre_user_last_name", last_name, &[]));
    let display_name = if !arg_true(&ud, "display_name") {
        let f = vs(&meta["first_name"]);
        let l = vs(&meta["last_name"]);
        if update {
            user_login.clone()
        } else if truthy(&meta["first_name"]) && truthy(&meta["last_name"]) {
            format!("{f} {l}")
        } else if truthy(&meta["first_name"]) {
            f
        } else if truthy(&meta["last_name"]) {
            l
        } else {
            user_login.clone()
        }
    } else {
        arg_s(&ud, "display_name")
    };
    let display_name = apply_filters_str(ctx, "pre_user_display_name", display_name, &[]);
    let description = if arg_true(&ud, "description") { ud["description"].clone() } else { json!("") };
    meta.insert("description".into(), apply_filters(ctx, "pre_user_description", description, &[]));
    let or_true = |k: &str| if arg_true(&ud, k) { ud[k].clone() } else { json!("true") };
    meta.insert("rich_editing".into(), or_true("rich_editing"));
    meta.insert("syntax_highlighting".into(), or_true("syntax_highlighting"));
    meta.insert("infinite_scrolling".into(), or_true("infinite_scrolling"));
    let cs = !arg_true(&ud, "comment_shortcuts") || arg_s(&ud, "comment_shortcuts") == "false";
    meta.insert("comment_shortcuts".into(), json!(if cs { "false" } else { "true" }));
    static COLOR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[^a-z0-9 _.\-@]").unwrap());
    let admin_color = if arg_true(&ud, "admin_color") { arg_s(&ud, "admin_color") } else { "modern".into() };
    meta.insert("admin_color".into(), json!(COLOR.replace_all(&admin_color, "").into_owned()));
    meta.insert("use_ssl".into(), json!(if arg_true(&ud, "use_ssl") { "1" } else { "0" }));
    meta.insert("show_admin_bar_front".into(), or_true("show_admin_bar_front"));
    meta.insert("locale".into(), if isset(&ud, "locale") { ud["locale"].clone() } else { json!("") });

    let mut data = json!({
        "user_pass": user_pass, "user_nicename": user_nicename, "user_email": user_email, "user_url": user_url,
        "user_registered": user_registered, "user_activation_key": user_activation_key, "display_name": display_name,
    });
    if !update {
        data["user_login"] = json!(user_login);
    }
    let data = apply_filters(
        ctx,
        "wp_pre_insert_user_data",
        data,
        &[json!(update), if update { json!(user_id) } else { Value::Null }, ud.clone()],
    );
    let Value::Object(mut data) = data else {
        return Ok(Err(ve("empty_data", "Not enough data to create this user.")));
    };
    if data.is_empty() {
        return Ok(Err(ve("empty_data", "Not enough data to create this user.")));
    }
    // `$wpdb->insert()` / `$wpdb->update()` refuse values longer than the column
    // (`wpdb::process_field_lengths()`): the row is not written and, for a new user,
    // `$wpdb->insert_id` is 0, so PHP carries on with user ID 0.
    let too_long = data.iter().any(|(k, v)| users_column_length(k).is_some_and(|len| mb_strlen(&to_php_string(v)) > len));
    if update && too_long {
        // The UPDATE fails; the rest of the update (meta, role, hooks) still runs.
    } else if update {
        let o = old_user.as_ref().unwrap();
        if user_email != o.user_email || user_pass != o.user_pass {
            data.insert("user_activation_key".into(), json!(""));
        }
        let cols: Vec<(String, rf_core::db::DbValue)> = data.iter().map(|(k, v)| (k.clone(), to_php_string(v).into())).collect();
        let cols_ref: Vec<(&str, rf_core::db::DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        ctx.db().update(&users_table, &cols_ref, &[("ID", user_id.into())])?;
    } else if !too_long {
        let cols: Vec<(String, rf_core::db::DbValue)> = data.iter().map(|(k, v)| (k.clone(), to_php_string(v).into())).collect();
        let cols_ref: Vec<(&str, rf_core::db::DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        user_id = ctx.db().insert(&users_table, &cols_ref)?;
    }
    if !update && too_long {
        // Everything PHP does next with user ID 0 is a no-op apart from these actions.
        do_action(ctx, "wp_set_password", &[json!(arg_s(&ud, "user_pass")), json!(0), User::default().to_value()]);
        do_action(ctx, "user_register", &[json!(0), ud.clone()]);
        return Ok(Ok(0));
    }

    // The user row changed: drop the stale row before re-reading (without firing
    // `clean_user_cache`, which PHP only runs once, below).
    if let Some(o) = &old_user {
        let mut c = ctx.cache.borrow_mut();
        c.delete(&o.id.to_string(), "users");
        c.delete(&o.user_login, "userlogins");
        c.delete(&o.user_nicename, "userslugs");
        c.delete(&o.user_email, "useremail");
    }
    let mut user = wp_user(ctx, user_id)?;
    if !update {
        do_action(ctx, "wp_set_password", &[json!(arg_s(&ud, "user_pass")), json!(user_id), user.to_value_ctx(ctx)]);
    }
    let meta = apply_filters(ctx, "insert_user_meta", Value::Object(meta), &[user.to_value_ctx(ctx), json!(update), ud.clone()]);
    let mut custom = match ud.get("meta_input") {
        Some(Value::Object(m)) if !m.is_empty() => Value::Object(m.clone()),
        _ => Value::Array(vec![]),
    };
    custom = apply_filters(ctx, "insert_custom_user_meta", custom, &[user.to_value_ctx(ctx), json!(update), ud.clone()]);
    let mut all_meta = match meta {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Value::Object(c) = custom {
        for (k, v) in c {
            all_meta.insert(k, v);
        }
    }
    for (k, v) in all_meta {
        if update {
            update_user_meta(ctx, user_id, &k, v)?;
        } else {
            add_user_meta(ctx, user_id, &k, v, false)?;
        }
    }
    for key in wp_get_user_contact_methods(ctx, Some(&user)).keys() {
        if isset(&ud, key) {
            update_user_meta(ctx, user_id, key, ud[key].clone())?;
        }
    }
    if isset(&ud, "role") {
        user_set_role(ctx, &mut user, &arg_s(&ud, "role"))?;
    } else if !update {
        user_set_role(ctx, &mut user, &get_option_str(ctx, "default_role"))?;
    }
    clean_user_cache(ctx, &user);
    if update {
        do_action(ctx, "profile_update", &[json!(user_id), old_user.as_ref().unwrap().to_value(), ud.clone()]);
    } else {
        do_action(ctx, "user_register", &[json!(user_id), ud.clone()]);
    }
    Ok(Ok(user_id))
}

/// Character length of the `wp_users` varchar columns (for `wpdb::process_field_lengths()`).
fn users_column_length(column: &str) -> Option<usize> {
    Some(match column {
        "user_login" => 60,
        "user_pass" | "user_activation_key" => 255,
        "user_nicename" => 50,
        "user_email" | "user_url" => 100,
        "display_name" => 250,
        _ => return None,
    })
}

/// `wp_update_user( $userdata )`. Hashes a changed `user_pass`, merges the existing row and
/// meta, then calls [`wp_insert_user`].
///
/// Notification e-mails: the `send_password_change_email` / `send_email_change_email`
/// filters run here, but the e-mails themselves are sent by rf-login
/// (`rf_login::user::register_user_update_emails`, same text as PHP) right after the
/// update, because rf-models has no mailer. Do not add sending here, or users receive
/// them twice.
pub fn wp_update_user(ctx: &Ctx, userdata: &Value) -> RfResult<Result<u64, WpError>> {
    let raw = userdata.clone();
    let mut ud = match userdata {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    let user_id = ud.get("ID").map(rf_core::php::absint).unwrap_or(0);
    if user_id == 0 {
        return Ok(Err(ve("invalid_user_id", "Invalid user ID.")));
    }
    let Some(user_obj) = get_userdata(ctx, user_id)? else {
        return Ok(Err(ve("invalid_user_id", "Invalid user ID.")));
    };
    let mut user = match user_obj.to_array() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    for key in get_additional_user_keys(ctx, Some(&user_obj)) {
        user.insert(key.clone(), get_user_meta_single(ctx, user_id, &key));
    }
    let user_v = Value::Object(user.clone());
    let mut plaintext: Option<String> = None;
    if ud.get("user_pass").is_some_and(truthy) && ud.get("user_pass").map(to_php_string).as_deref() != Some(user_obj.user_pass.as_str()) {
        let p = to_php_string(&ud["user_pass"]);
        ud.insert("user_pass".into(), json!(wp_hash_password(ctx, &p)));
        do_action(ctx, "wp_set_password", &[json!(p.clone()), json!(user_id), user_obj.to_value_ctx(ctx)]);
        let _ = apply_filters_bool(ctx, "send_password_change_email", true, &[user_v.clone(), Value::Object(ud.clone())]);
        plaintext = Some(p);
    }
    if ud.get("user_email").is_some() && ud.get("user_email").map(to_php_string) != Some(user_obj.user_email.clone()) {
        let _ = apply_filters_bool(ctx, "send_email_change_email", true, &[user_v.clone(), Value::Object(ud.clone())]);
    }
    clean_user_cache(ctx, &user_obj);
    for (k, v) in ud {
        user.insert(k, v);
    }
    let merged = Value::Object(user);
    let id = match wp_insert_user(ctx, &merged)? {
        Ok(id) => id,
        Err(e) => return Ok(Err(e)),
    };
    let _ = plaintext; // Auth cookie refresh happens in rf-auth (`wp_update_user` action).
    do_action(ctx, "wp_update_user", &[json!(id), merged, raw]);
    Ok(Ok(id))
}

/// `wp_create_user( $username, $password, $email )`.
pub fn wp_create_user(ctx: &Ctx, username: &str, password: &str, email: &str) -> RfResult<Result<u64, WpError>> {
    wp_insert_user(ctx, &json!({"user_login": username, "user_email": email, "user_pass": password}))
}

/// `wp_delete_user( $id, $reassign )` (single site). Posts are reassigned to `reassign`, or —
/// when `reassign` is None — the user's posts of types deleted with the user are deleted.
pub fn wp_delete_user(ctx: &Ctx, id: u64, reassign: Option<u64>) -> RfResult<bool> {
    let Some(user) = get_userdata(ctx, id)? else {
        return Ok(false);
    };
    let reassign_v = reassign.map(Value::from).unwrap_or(Value::Null);
    do_action(ctx, "delete_user", &[json!(id), reassign_v.clone(), user.to_value_ctx(ctx)]);
    let posts = ctx.db().posts();
    let links = ctx.db().links();
    match reassign {
        None => {
            let mut types: Vec<String> = Vec::new();
            for pt in crate::post_types::get_post_types_objects(ctx, &json!({}), "and") {
                match pt.delete_with_user {
                    Some(true) => types.push(pt.name.clone()),
                    None if crate::post_types::post_type_supports(ctx, &pt.name, "author") => types.push(pt.name.clone()),
                    _ => {}
                }
            }
            let types = apply_filters(ctx, "post_types_to_delete_with_user", json!(types), &[json!(id)]);
            let list: Vec<String> = util::as_str_list(&types).iter().map(|s| util::esc_sql(s)).collect();
            let ids = ctx.db().get_col(&format!("SELECT ID FROM {posts} WHERE post_author = ? AND post_type IN ('{}')", list.join("', '")), (id,))?;
            for pid in ids {
                // `wp_delete_post( $post_id )`: posts and pages go to the trash.
                crate::posts::delete::wp_delete_post(ctx, pid.parse().unwrap_or(0), false)?;
            }
            let link_ids = ctx.db().get_col(&format!("SELECT link_id FROM {links} WHERE link_owner = ?"), (id,))?;
            for link_id in link_ids {
                wp_delete_link(ctx, link_id.parse().unwrap_or(0))?;
            }
        }
        Some(to) => {
            let ids = ctx.db().get_col(&format!("SELECT ID FROM {posts} WHERE post_author = ?"), (id,))?;
            ctx.db().query(&format!("UPDATE {posts} SET post_author = ? WHERE post_author = ?"), (to, id))?;
            for pid in ids {
                crate::posts::clean_post_cache(ctx, pid.parse().unwrap_or(0))?;
            }
            let link_ids = ctx.db().get_col(&format!("SELECT link_id FROM {links} WHERE link_owner = ?"), (id,))?;
            ctx.db().query(&format!("UPDATE {links} SET link_owner = ? WHERE link_owner = ?"), (to, id))?;
            for link_id in link_ids {
                clean_bookmark_cache(ctx, link_id.parse().unwrap_or(0));
            }
        }
    }
    let mids = ctx.db().get_col(&format!("SELECT umeta_id FROM {} WHERE user_id = ?", ctx.db().usermeta()), (id,))?;
    for mid in mids {
        crate::meta::delete_metadata_by_mid(ctx, "user", mid.parse().unwrap_or(0))?;
    }
    ctx.db().delete(&ctx.db().users(), &[("ID", id.into())])?;
    clean_user_cache(ctx, &user);
    do_action(ctx, "deleted_user", &[json!(id), reassign_v, user.to_value_ctx(ctx)]);
    Ok(true)
}

/// `clean_bookmark_cache( $bookmark_id )` (bookmark.php).
fn clean_bookmark_cache(ctx: &Ctx, link_id: u64) {
    let mut c = ctx.cache.borrow_mut();
    c.delete(&link_id.to_string(), "bookmark");
    c.delete("get_bookmarks", "bookmark");
    drop(c);
    crate::terms::clean_object_term_cache(ctx, &[link_id], "link");
}

/// `wp_delete_link( $link_id )` (wp-admin/includes/bookmark.php).
fn wp_delete_link(ctx: &Ctx, link_id: u64) -> RfResult<bool> {
    do_action(ctx, "delete_link", &[json!(link_id)]);
    crate::terms::wp_delete_object_term_relationships(ctx, link_id, &["link_category".to_string()])?;
    ctx.db().delete(&ctx.db().links(), &[("link_id", link_id.into())])?;
    do_action(ctx, "deleted_link", &[json!(link_id)]);
    clean_bookmark_cache(ctx, link_id);
    Ok(true)
}

// ---------------------------------------------------------------------------------------
// Counting.

/// `count_users( $strategy )` → `(total_users, avail_roles)`. `strategy` is `time` or `memory`.
pub fn count_users(ctx: &Ctx, strategy: &str) -> RfResult<(i64, IndexMap<String, i64>)> {
    let pre = apply_filters(ctx, "pre_count_users", Value::Null, &[json!(strategy), json!(1)]);
    if let Value::Object(m) = &pre {
        let total = m.get("total_users").map(util::vi).unwrap_or(0);
        let roles = match m.get("avail_roles") {
            Some(Value::Object(r)) => r.iter().map(|(k, v)| (k.clone(), util::vi(v))).collect(),
            _ => IndexMap::new(),
        };
        return Ok((total, roles));
    }
    let key = cap_key(ctx);
    let um = ctx.db().usermeta();
    let ut = ctx.db().users();
    if strategy == "time" {
        let names = crate::roles::get_role_names(ctx);
        let mut sel: Vec<String> = Vec::new();
        for role in names.keys() {
            let like = format!("%{}%", rf_core::db::esc_like(&format!("\"{role}\"")));
            sel.push(format!("COUNT(NULLIF(`meta_value` LIKE {}, false))", util::q(&like)));
        }
        sel.push("COUNT(NULLIF(`meta_value` = 'a:0:{}', false))".into());
        let sql = format!(
            "SELECT {}, COUNT(*) FROM {um} INNER JOIN {ut} ON user_id = ID WHERE meta_key = {}",
            sel.join(", "),
            util::q(&key)
        );
        let row = ctx.db().get_row(&sql, ())?.unwrap_or_default();
        let vals: Vec<i64> = row.0.values().map(|v| v.as_deref().map(rf_core::php::intval).unwrap_or(0)).collect();
        let mut counts = IndexMap::new();
        let mut col = 0;
        for role in names.keys() {
            let c = vals.get(col).copied().unwrap_or(0);
            col += 1;
            if c > 0 {
                counts.insert(role.clone(), c);
            }
        }
        counts.insert("none".to_string(), vals.get(col).copied().unwrap_or(0));
        col += 1;
        let total = vals.get(col).copied().unwrap_or(0);
        Ok((total, counts))
    } else {
        let mut avail: IndexMap<String, i64> = IndexMap::new();
        avail.insert("none".into(), 0);
        let rows = ctx.db().get_col(&format!("SELECT meta_value FROM {um} INNER JOIN {ut} ON user_id = ID WHERE meta_key = ?"), (key.as_str(),))?;
        for caps in &rows {
            let v = rf_core::php::maybe_unserialize(caps);
            let m = match &v {
                Value::Object(m) => m.clone(),
                Value::Array(a) if a.is_empty() => Map::new(),
                _ => continue,
            };
            if m.is_empty() {
                *avail.get_mut("none").unwrap() += 1;
            }
            for k in m.keys() {
                *avail.entry(k.clone()).or_insert(0) += 1;
            }
        }
        Ok((rows.len() as i64, avail))
    }
}

/// `wp_get_users_with_no_role()`.
pub fn wp_get_users_with_no_role(ctx: &Ctx) -> RfResult<Vec<u64>> {
    static CLEAN: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-zA-Z_|\-]").unwrap());
    let names = crate::roles::get_role_names(ctx);
    let regex = names.keys().cloned().collect::<Vec<_>>().join("|");
    let regex = CLEAN.replace_all(&regex, "").into_owned();
    let sql = format!("SELECT user_id FROM {} WHERE meta_key = ? AND meta_value NOT REGEXP ?", ctx.db().usermeta());
    Ok(ctx.db().get_col(&sql, (cap_key(ctx), regex))?.iter().filter_map(|s| s.parse().ok()).collect())
}

/// `get_posts_by_author_sql( $post_type, $full, $post_author, $public_only )`.
pub fn get_posts_by_author_sql(ctx: &Ctx, post_types: &[String], full: bool, post_author: Option<u64>, public_only: bool) -> String {
    let mut clauses = Vec::new();
    for pt in post_types {
        let Some(obj) = crate::post_types::get_post_type_object(ctx, pt) else { continue };
        let read_private = obj.cap.get("read_private_posts").cloned().unwrap_or_else(|| "read_private_posts".into());
        let cap = crate::capabilities::current_user_can(ctx, &read_private, &[]);
        let mut status = "post_status = 'publish'".to_string();
        if !public_only {
            if cap {
                status.push_str(" OR post_status = 'private'");
            } else if ctx.is_user_logged_in() {
                let id = ctx.current_user_id();
                match post_author {
                    None => status.push_str(&format!(" OR post_status = 'private' AND post_author = {id}")),
                    Some(_) if !full => status.push_str(&format!(" OR post_status = 'private' AND post_author = {id}")),
                    Some(a) if a == id => status.push_str(" OR post_status = 'private'"),
                    _ => {}
                }
            }
        }
        clauses.push(format!("( post_type = '{pt}' AND ( {status} ) )"));
    }
    if clauses.is_empty() {
        return if full { "WHERE 1 = 0".into() } else { "1 = 0".into() };
    }
    let mut sql = format!("( {} )", clauses.join(" OR "));
    if let Some(a) = post_author {
        sql.push_str(&format!(" AND post_author = {a}"));
    }
    if full { format!("WHERE {sql}") } else { sql }
}

/// `count_user_posts( $userid, $post_type, $public_only )`.
pub fn count_user_posts(ctx: &Ctx, user_id: u64, post_types: &[&str], public_only: bool) -> RfResult<String> {
    let mut pts: Vec<String> = post_types.iter().map(|s| s.to_string()).collect();
    pts.sort();
    pts.dedup();
    let wh = get_posts_by_author_sql(ctx, &pts, true, Some(user_id), public_only);
    let count = ctx.db().get_var(&format!("SELECT COUNT(*) FROM {} {wh}", ctx.db().posts()), ())?.unwrap_or_else(|| "0".into());
    let pt_v = if pts.len() == 1 { json!(pts[0]) } else { json!(pts) };
    let v = apply_filters(ctx, "get_usernumposts", json!(count), &[json!(user_id), pt_v, json!(public_only)]);
    Ok(to_php_string(&v))
}

/// `count_many_users_posts( $users, $post_type, $public_only )` → user ID → count (as string,
/// like `$wpdb`; users without posts get `0`).
pub fn count_many_users_posts(ctx: &Ctx, users: &[u64], post_types: &[&str], public_only: bool) -> RfResult<IndexMap<u64, Value>> {
    if users.is_empty() {
        return Ok(IndexMap::new());
    }
    let pre = apply_filters(ctx, "pre_count_many_users_posts", Value::Null, &[json!(users), json!(post_types), json!(public_only)]);
    if let Value::Object(m) = pre {
        return Ok(m.into_iter().map(|(k, v)| (k.parse().unwrap_or(0), v)).collect());
    }
    let mut us: Vec<u64> = users.iter().copied().filter(|u| *u > 0).collect();
    us.sort();
    us.dedup();
    let mut pts: Vec<String> = post_types.iter().map(|s| s.to_string()).collect();
    pts.sort();
    pts.dedup();
    let wh = get_posts_by_author_sql(ctx, &pts, true, None, public_only);
    let list: Vec<String> = us.iter().map(u64::to_string).collect();
    let sql = format!("SELECT post_author, COUNT(*) FROM {} {wh} AND post_author IN ({}) GROUP BY post_author", ctx.db().posts(), list.join(","));
    let rows = ctx.db().get_results(&sql, ())?;
    let mut out: IndexMap<u64, Value> = us.iter().map(|u| (*u, json!(0))).collect();
    for r in rows {
        let vals: Vec<String> = r.0.values().map(|v| v.clone().unwrap_or_default()).collect();
        if vals.len() >= 2 {
            out.insert(vals[0].parse().unwrap_or(0), json!(vals[1]));
        }
    }
    Ok(out)
}

/// Helper used by query code: build a [`User`] from a full row and resolve caps.
pub fn user_from_row(ctx: &Ctx, row: &DbRow) -> User {
    update_user_caches(ctx, &row.to_value());
    let mut u = User::from_row(row);
    init_user_caps(ctx, &mut u);
    u
}

/// `get_super_admins()` (single site: the `site_admins` option, default `['admin']`).
pub fn get_super_admins(ctx: &Ctx) -> Vec<String> {
    util::as_str_list(&rf_core::options::get_option_or(ctx, "site_admins", json!(["admin"])))
}

/// Whether the `show_admin_bar_front` etc. string meta equals `"true"`.
pub fn user_meta_is_true(ctx: &Ctx, user_id: u64, key: &str) -> bool {
    vs(&get_user_meta_single(ctx, user_id, key)) == "true"
}

/// `get_option( 'default_role' )` convenience.
pub fn default_role(ctx: &Ctx) -> String {
    let v = get_option(ctx, "default_role");
    if empty(&v) { "subscriber".into() } else { vs(&v) }
}

/// Default user hooks (default-filters.php).
pub fn register(b: &mut rf_core::AppBuilder) {
    for tag in [
        "added_user_meta",
        "updated_user_meta",
        "deleted_user_meta",
        "add_user_role",
        "set_user_role",
        "remove_user_role",
    ] {
        b.hooks.add_action(tag, "wp_cache_set_users_last_changed", 10, |ctx, _| wp_cache_set_users_last_changed(ctx));
    }
}
