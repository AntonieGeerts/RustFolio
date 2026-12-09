//! Minimal raw-SQL access to `wp_users` / `wp_usermeta` for the auth layer.
//!
//! rf-auth may not depend on rf-models, so it reads users and user meta directly. The
//! [`AuthUser`] type carries the `wp_users` row (what `WP_User->data` holds).
//!
//! ## Hook value conventions
//! WordPress passes `WP_User` / `WP_Error` objects through filters such as `authenticate`.
//! RustFolio represents them as [`Value`] objects:
//! * `WP_User` → `{"__class":"WP_User","ID":1,"user_login":"admin","user_pass":"...",...}`
//!   ([`AuthUser::to_value`] / [`AuthUser::from_value`], [`is_wp_user`]).
//! * `WP_Error` → `{"__class":"WP_Error","errors":{"code":["msg",...]},"error_data":{...}}`
//!   ([`wp_error_to_value`] / [`wp_error_from_value`], [`is_wp_error`]).
//! * `null` / `false` → no result.

use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{maybe_serialize, maybe_unserialize, to_php_string, truthy};
use rf_core::{Ctx, DbRow, Map, RfResult, Value, WpError, json};
use std::collections::HashMap;

/// A `wp_users` row (`WP_User->data`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthUser {
    pub id: u64,
    pub user_login: String,
    pub user_pass: String,
    pub user_nicename: String,
    pub user_email: String,
    pub user_url: String,
    pub user_registered: String,
    pub user_activation_key: String,
    pub user_status: String,
    pub display_name: String,
}

impl AuthUser {
    /// Build from a `SELECT * FROM wp_users` row.
    pub fn from_row(r: &DbRow) -> AuthUser {
        AuthUser {
            id: r.u64("ID"),
            user_login: r.s("user_login").to_string(),
            user_pass: r.s("user_pass").to_string(),
            user_nicename: r.s("user_nicename").to_string(),
            user_email: r.s("user_email").to_string(),
            user_url: r.s("user_url").to_string(),
            user_registered: r.s("user_registered").to_string(),
            user_activation_key: r.s("user_activation_key").to_string(),
            user_status: r.s("user_status").to_string(),
            display_name: r.s("display_name").to_string(),
        }
    }

    /// `WP_User::exists()`.
    pub fn exists(&self) -> bool {
        self.id != 0
    }

    /// The `WP_User` hook-value representation (see module docs).
    pub fn to_value(&self) -> Value {
        json!({
            "__class": "WP_User",
            "ID": self.id,
            "user_login": self.user_login,
            "user_pass": self.user_pass,
            "user_nicename": self.user_nicename,
            "user_email": self.user_email,
            "user_url": self.user_url,
            "user_registered": self.user_registered,
            "user_activation_key": self.user_activation_key,
            "user_status": self.user_status,
            "display_name": self.display_name,
        })
    }

    /// Parse a `WP_User` hook value (requires `__class: WP_User` and a non-zero `ID`).
    pub fn from_value(v: &Value) -> Option<AuthUser> {
        if !is_wp_user(v) {
            return None;
        }
        let s = |k: &str| v.get(k).map(to_php_string).unwrap_or_default();
        let id = rf_core::php::absint(v.get("ID").unwrap_or(&Value::Null));
        Some(AuthUser {
            id,
            user_login: s("user_login"),
            user_pass: s("user_pass"),
            user_nicename: s("user_nicename"),
            user_email: s("user_email"),
            user_url: s("user_url"),
            user_registered: s("user_registered"),
            user_activation_key: s("user_activation_key"),
            user_status: s("user_status"),
            display_name: s("display_name"),
        })
    }
}

/// `$thing instanceof WP_User` for hook values.
pub fn is_wp_user(v: &Value) -> bool {
    v.get("__class").and_then(Value::as_str) == Some("WP_User")
}

/// `is_wp_error( $thing )` for hook values.
pub fn is_wp_error(v: &Value) -> bool {
    v.get("__class").and_then(Value::as_str) == Some("WP_Error")
}

/// `WP_Error` → hook value.
pub fn wp_error_to_value(e: &WpError) -> Value {
    let mut errors = Map::new();
    for (code, msgs) in &e.errors {
        errors.insert(
            code.clone(),
            Value::Array(msgs.iter().map(|m| Value::String(m.clone())).collect()),
        );
    }
    let mut data = Map::new();
    for (code, d) in &e.error_data {
        data.insert(code.clone(), d.clone());
    }
    json!({"__class": "WP_Error", "errors": Value::Object(errors), "error_data": Value::Object(data)})
}

/// Hook value → `WP_Error` (None if the value isn't a WP_Error).
pub fn wp_error_from_value(v: &Value) -> Option<WpError> {
    if !is_wp_error(v) {
        return None;
    }
    let mut e = WpError::default();
    if let Some(Value::Object(errs)) = v.get("errors") {
        for (code, msgs) in errs {
            match msgs {
                Value::Array(a) => {
                    for m in a {
                        e.add(code.clone(), to_php_string(m), None);
                    }
                }
                Value::Object(m) => {
                    for m in m.values() {
                        e.add(code.clone(), to_php_string(m), None);
                    }
                }
                other => e.add(code.clone(), to_php_string(other), None),
            }
        }
    }
    if let Some(Value::Object(d)) = v.get("error_data") {
        for (code, data) in d {
            e.error_data.insert(code.clone(), data.clone());
        }
    }
    Some(e)
}

/// `wp_update_user( $userdata )` implementation (installed by whoever owns the user model,
/// e.g. the binary wiring rf-models: `b.registry::<UserUpdater>().set(...)`).
/// Receives the `$userdata` array (with `ID`) and returns the user ID or a `WP_Error`.
pub type UserUpdaterFn = std::sync::Arc<
    dyn Fn(&Ctx, &Map<String, Value>) -> RfResult<Result<u64, WpError>> + Send + Sync,
>;

/// Boot registry holding the `wp_update_user()` implementation used by rf-auth
/// (`get_password_reset_key()`). Without one, rf-auth writes the `wp_users` columns
/// directly and cleans the user cache (no `profile_update` hooks).
#[derive(Default)]
pub struct UserUpdater {
    pub update: Option<UserUpdaterFn>,
}

impl UserUpdater {
    /// Install the `wp_update_user()` implementation.
    pub fn set(
        &mut self,
        f: impl Fn(&Ctx, &Map<String, Value>) -> RfResult<Result<u64, WpError>>
        + Send
        + Sync
        + 'static,
    ) {
        self.update = Some(std::sync::Arc::new(f));
    }
}

/// `wp_update_user( $userdata )` through the [`UserUpdater`] registry; falls back to a
/// direct update of the given `wp_users` columns (`user_activation_key`, `user_status`,
/// `display_name`, ...) plus `clean_user_cache()`.
pub fn wp_update_user(ctx: &Ctx, userdata: &Map<String, Value>) -> RfResult<Result<u64, WpError>> {
    if let Some(f) = ctx.reg::<UserUpdater>().and_then(|r| r.update.clone()) {
        return f(ctx, userdata);
    }
    let id = userdata.get("ID").map(rf_core::php::absint).unwrap_or(0);
    let Some(user) = get_userdata(ctx, id)? else {
        return Ok(Err(WpError::new("invalid_user_id", "Invalid user ID.")));
    };
    const COLUMNS: [&str; 8] = [
        "user_nicename",
        "user_email",
        "user_url",
        "user_registered",
        "user_activation_key",
        "user_status",
        "display_name",
        "user_login",
    ];
    let mut set: Vec<(&str, rf_core::db::DbValue)> = Vec::new();
    for c in COLUMNS {
        if let Some(v) = userdata.get(c) {
            set.push((c, to_php_string(v).into()));
        }
    }
    if !set.is_empty() {
        let db = ctx.db();
        db.update(&db.users(), &set, &[("ID", id.into())])?;
    }
    clean_user_cache(ctx, &user);
    Ok(Ok(id))
}

/// Per-request cache of user rows (keyed by ID).
#[derive(Default)]
struct UserRowCache(HashMap<u64, AuthUser>);

fn cache_put(ctx: &Ctx, u: &AuthUser) {
    ctx.st::<UserRowCache>()
        .borrow_mut()
        .0
        .insert(u.id, u.clone());
}

/// `get_user_by( $field, $value )` for `id`/`ID`, `login`, `email`, `slug`
/// (the `WP_User::get_data_by()` lookup rules, including `sanitize_user()` for logins).
pub fn get_user_by(ctx: &Ctx, field: &str, value: &str) -> RfResult<Option<AuthUser>> {
    if !ctx.app.has_db() {
        return Ok(None);
    }
    let field = if field == "ID" { "id" } else { field };
    let mut value = if field == "id" {
        if !rf_core::php::is_numeric(value) {
            return Ok(None);
        }
        let n = rf_core::php::intval(value);
        if n < 1 {
            return Ok(None);
        }
        n.to_string()
    } else {
        crate::password::php_trim(value).to_string()
    };
    if value.is_empty() || value == "0" {
        return Ok(None);
    }
    let col = match field {
        "id" => {
            let id: u64 = value.parse().unwrap_or(0);
            if let Some(u) = ctx.st::<UserRowCache>().borrow().0.get(&id) {
                return Ok(Some(u.clone()));
            }
            "ID"
        }
        "slug" => "user_nicename",
        "email" => "user_email",
        "login" => {
            value = crate::fmt::sanitize_user(ctx, &value, false);
            "user_login"
        }
        _ => return Ok(None),
    };
    let db = ctx.db();
    let sql = format!("SELECT * FROM `{}` WHERE `{col}` = ? LIMIT 1", db.users());
    let row = db.get_row(&sql, (value,))?;
    Ok(row.map(|r| {
        let u = AuthUser::from_row(&r);
        cache_put(ctx, &u);
        u
    }))
}

/// `get_userdata( $user_id )`.
pub fn get_userdata(ctx: &Ctx, user_id: u64) -> RfResult<Option<AuthUser>> {
    if user_id == 0 {
        return Ok(None);
    }
    get_user_by(ctx, "id", &user_id.to_string())
}

/// `clean_user_cache( $user )`: drops cached rows/meta for the user (also the WordPress
/// object-cache groups other crates use: `users`, `userlogins`, `useremail`,
/// `userslugs`, `user_meta`) and fires `clean_user_cache`.
pub fn clean_user_cache(ctx: &Ctx, user: &AuthUser) {
    ctx.st::<UserRowCache>().borrow_mut().0.remove(&user.id);
    {
        let mut c = ctx.cache.borrow_mut();
        let id = user.id.to_string();
        c.delete(&id, "users");
        c.delete(&user.user_login, "userlogins");
        c.delete(&user.user_nicename, "userslugs");
        c.delete(&user.user_email, "useremail");
        c.delete(&id, "user_meta");
    }
    do_action(ctx, "clean_user_cache", &[json!(user.id), user.to_value()]);
}

fn clean_user_meta_cache(ctx: &Ctx, user_id: u64) {
    ctx.cache
        .borrow_mut()
        .delete(&user_id.to_string(), "user_meta");
}

/// Raw meta rows (`umeta_id`, `meta_value`) for one key, in insertion order.
fn meta_rows(ctx: &Ctx, user_id: u64, key: &str) -> RfResult<Vec<(u64, String)>> {
    let db = ctx.db();
    let sql = format!(
        "SELECT umeta_id, meta_value FROM `{}` WHERE user_id = ? AND meta_key = ? ORDER BY umeta_id ASC",
        db.usermeta()
    );
    Ok(db
        .get_results(&sql, (user_id, key))?
        .iter()
        .map(|r| (r.u64("umeta_id"), r.s("meta_value").to_string()))
        .collect())
}

/// `get_user_meta( $user_id, $key, true )` — `None` when no row exists
/// (WordPress returns `''`). Fires the `get_user_metadata` short-circuit filter.
pub fn get_user_meta_single(ctx: &Ctx, user_id: u64, key: &str) -> RfResult<Option<Value>> {
    if has_filter(ctx, "get_user_metadata") {
        let pre = apply_filters(
            ctx,
            "get_user_metadata",
            Value::Null,
            &[json!(user_id), json!(key), json!(true), json!("user")],
        );
        if !pre.is_null() {
            // get_metadata_raw(): `if ( $single && is_array( $check ) ) return $check[0];`
            return Ok(Some(match pre {
                Value::Array(a) => a.into_iter().next().unwrap_or(Value::Null),
                Value::Object(mut m) => m.remove("0").unwrap_or(Value::Null),
                other => other,
            }));
        }
    }
    if !ctx.app.has_db() {
        return Ok(None);
    }
    let rows = meta_rows(ctx, user_id, key)?;
    Ok(rows.into_iter().next().map(|(_, v)| maybe_unserialize(&v)))
}

/// `sanitize_meta( $meta_key, $meta_value, 'user', 'user' )`: the
/// `sanitize_user_meta_{$key}_for_user` filter if present, else `sanitize_user_meta_{$key}`.
pub fn sanitize_user_meta(ctx: &Ctx, key: &str, value: &Value) -> Value {
    let sub = format!("sanitize_user_meta_{key}_for_user");
    if has_filter(ctx, &sub) {
        return apply_filters(
            ctx,
            &sub,
            value.clone(),
            &[json!(key), json!("user"), json!("user")],
        );
    }
    let name = format!("sanitize_user_meta_{key}");
    if !has_filter(ctx, &name) {
        return value.clone();
    }
    apply_filters(ctx, &name, value.clone(), &[json!(key), json!("user")])
}

/// `update_user_meta( $user_id, $key, $value )` (all rows for the key; adds when missing).
/// Returns false when the stored value is unchanged. Fires `update_user_metadata`
/// (short-circuit), `update_user_meta`/`updated_user_meta` or `add_user_meta`/`added_user_meta`.
pub fn update_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: &Value) -> RfResult<bool> {
    if user_id == 0 {
        return Ok(false);
    }
    let sanitized = sanitize_user_meta(ctx, key, value);
    let value = &sanitized;
    if has_filter(ctx, "update_user_metadata") {
        let pre = apply_filters(
            ctx,
            "update_user_metadata",
            Value::Null,
            &[json!(user_id), json!(key), value.clone(), json!("")],
        );
        if !pre.is_null() {
            return Ok(truthy(&pre));
        }
    }
    let rows = meta_rows(ctx, user_id, key)?;
    if rows.is_empty() {
        return add_user_meta(ctx, user_id, key, value).map(|id| id > 0);
    }
    if rows.len() == 1 && maybe_unserialize(&rows[0].1) == *value {
        return Ok(false);
    }
    let serialized = maybe_serialize(value);
    for (id, _) in &rows {
        do_action(
            ctx,
            "update_user_meta",
            &[json!(id), json!(user_id), json!(key), value.clone()],
        );
    }
    let db = ctx.db();
    db.update(
        &db.usermeta(),
        &[("meta_value", serialized.into())],
        &[("user_id", user_id.into()), ("meta_key", key.into())],
    )?;
    clean_user_meta_cache(ctx, user_id);
    for (id, _) in &rows {
        do_action(
            ctx,
            "updated_user_meta",
            &[json!(id), json!(user_id), json!(key), value.clone()],
        );
    }
    Ok(true)
}

/// `add_user_meta( $user_id, $key, $value )`; returns the new `umeta_id`.
pub fn add_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: &Value) -> RfResult<u64> {
    if user_id == 0 || key.is_empty() {
        return Ok(0);
    }
    let sanitized = sanitize_user_meta(ctx, key, value);
    let value = &sanitized;
    if has_filter(ctx, "add_user_metadata") {
        let pre = apply_filters(
            ctx,
            "add_user_metadata",
            Value::Null,
            &[json!(user_id), json!(key), value.clone(), json!(false)],
        );
        if !pre.is_null() {
            return Ok(if truthy(&pre) {
                rf_core::php::absint(&pre).max(1)
            } else {
                0
            });
        }
    }
    do_action(
        ctx,
        "add_user_meta",
        &[json!(user_id), json!(key), value.clone()],
    );
    let db = ctx.db();
    let id = db.insert(
        &db.usermeta(),
        &[
            ("user_id", user_id.into()),
            ("meta_key", key.into()),
            ("meta_value", maybe_serialize(value).into()),
        ],
    )?;
    clean_user_meta_cache(ctx, user_id);
    do_action(
        ctx,
        "added_user_meta",
        &[json!(id), json!(user_id), json!(key), value.clone()],
    );
    Ok(id)
}

/// `delete_user_meta( $user_id, $key )` (all values). Returns whether rows were deleted.
pub fn delete_user_meta(ctx: &Ctx, user_id: u64, key: &str) -> RfResult<bool> {
    if has_filter(ctx, "delete_user_metadata") {
        let pre = apply_filters(
            ctx,
            "delete_user_metadata",
            Value::Null,
            &[json!(user_id), json!(key), json!(""), json!(false)],
        );
        if !pre.is_null() {
            return Ok(truthy(&pre));
        }
    }
    let rows = meta_rows(ctx, user_id, key)?;
    if rows.is_empty() {
        return Ok(false);
    }
    let ids: Vec<Value> = rows.iter().map(|(id, _)| json!(id)).collect();
    do_action(
        ctx,
        "delete_user_meta",
        &[
            Value::Array(ids.clone()),
            json!(user_id),
            json!(key),
            json!(""),
        ],
    );
    let db = ctx.db();
    db.delete(
        &db.usermeta(),
        &[("user_id", user_id.into()), ("meta_key", key.into())],
    )?;
    clean_user_meta_cache(ctx, user_id);
    do_action(
        ctx,
        "deleted_user_meta",
        &[Value::Array(ids), json!(user_id), json!(key), json!("")],
    );
    Ok(true)
}

/// `delete_metadata( 'user', 0, $key, false, true )` — delete a key for all users.
pub fn delete_user_meta_for_all_users(ctx: &Ctx, key: &str) -> RfResult<u64> {
    let db = ctx.db();
    let ids = db.get_col(
        &format!(
            "SELECT DISTINCT user_id FROM `{}` WHERE meta_key = ?",
            db.usermeta()
        ),
        (key,),
    )?;
    let n = db.delete(&db.usermeta(), &[("meta_key", key.into())])?;
    for id in ids {
        ctx.cache.borrow_mut().delete(&id, "user_meta");
    }
    Ok(n)
}

/// `get_user_option( $option, $user_id )`: blog-prefixed meta first, then the plain key.
pub fn get_user_option(ctx: &Ctx, option: &str, user_id: u64) -> RfResult<Option<Value>> {
    let prefix = ctx.db().prefix.clone();
    let v = match get_user_meta_single(ctx, user_id, &format!("{prefix}{option}"))? {
        Some(v) => Some(v),
        None => get_user_meta_single(ctx, user_id, option)?,
    };
    if has_filter(ctx, &format!("get_user_option_{option}")) {
        let user = get_userdata(ctx, user_id)?
            .map(|u| u.to_value())
            .unwrap_or(Value::Bool(false));
        let r = apply_filters(
            ctx,
            &format!("get_user_option_{option}"),
            v.unwrap_or(Value::Bool(false)),
            &[json!(option), user],
        );
        return Ok(if r == Value::Bool(false) {
            None
        } else {
            Some(r)
        });
    }
    Ok(v)
}

/// `get_locale()`: `WPLANG` constant / option, default `en_US`, `locale` filter.
pub fn get_locale(ctx: &Ctx) -> String {
    let mut locale = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
    if ctx.app.has_db() {
        // `false !== get_option( 'WPLANG' )`: an existing (even empty) option wins.
        let db_locale = rf_core::options::get_option(ctx, "WPLANG");
        if db_locale != Value::Bool(false) {
            locale = to_php_string(&db_locale);
        }
    }
    if locale.is_empty() {
        locale = "en_US".into();
    }
    rf_core::hooks::apply_filters_str(ctx, "locale", locale, &[])
}

/// `get_user_locale( $user_id )`: the user's `locale` meta, falling back to [`get_locale`].
pub fn get_user_locale(ctx: &Ctx, user_id: u64) -> String {
    if user_id > 0 && ctx.app.has_db()
        && let Ok(Some(v)) = get_user_meta_single(ctx, user_id, "locale") {
            let s = to_php_string(&v);
            if !s.is_empty() {
                return s;
            }
        }
    get_locale(ctx)
}

/// `determine_locale()`: `pre_determine_locale`, `wp_lang` on wp-login.php, the user
/// locale in the admin (or `?_locale=user` JSON requests), else [`get_locale`];
/// filter `determine_locale`.
pub fn determine_locale(ctx: &Ctx) -> String {
    use rf_core::hooks::apply_filters_str;
    if has_filter(ctx, "pre_determine_locale")
        && let Value::String(s) = apply_filters(ctx, "pre_determine_locale", Value::Null, &[])
            && !s.is_empty() {
                return s;
            }
    let sanitize = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect()
    };
    let nonempty = |v: Option<&str>| v.filter(|s| !s.is_empty() && *s != "0").map(str::to_string);
    let mut locale = String::new();
    let is_login = ctx.req.path.ends_with("/wp-login.php");
    let get_lang = nonempty(ctx.req.query("wp_lang"));
    let cookie_lang = nonempty(ctx.req.cookie("wp_lang"));
    if is_login && (get_lang.is_some() || cookie_lang.is_some()) {
        locale = sanitize(&get_lang.or(cookie_lang).unwrap_or_default());
    } else if crate::request::is_admin(ctx)
        || (ctx.req.query("_locale") == Some("user") && crate::request::wp_is_json_request(ctx))
    {
        locale = get_user_locale(ctx, ctx.current_user_id());
    }
    if locale.is_empty() {
        locale = get_locale(ctx);
    }
    apply_filters_str(ctx, "determine_locale", locale, &[])
}
