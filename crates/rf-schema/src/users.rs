//! The user-creation path `wp_install()` needs, ported from `wp_insert_user()`,
//! `wp_create_user()`, `WP_User::set_role()` and the user-meta API. rf-schema may not
//! depend on rf-models/rf-auth, so this is a self-contained, faithful port of exactly the
//! steps a fresh install performs (same rows, same meta order, same hooks).

use crate::roles::Roles;
use crate::sanitize::{sanitize_title, sanitize_user};
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::php::{maybe_serialize, maybe_unserialize};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};

/// A `WP_User` hook argument for `user_id` in the shape rf-auth uses
/// (`{"__class": "WP_User", "ID": …, "user_login": …, …}`, the `users` row columns);
/// `Value::Null` when the user does not exist.
pub fn wp_user_value(ctx: &Ctx, user_id: u64) -> RfResult<Value> {
    let row = ctx.db().get_row(
        &format!("SELECT * FROM {} WHERE ID = ?", ctx.db().users()),
        (user_id,),
    )?;
    let Some(row) = row else {
        return Ok(Value::Null);
    };
    let mut m = Map::new();
    m.insert("__class".into(), json!("WP_User"));
    m.insert("ID".into(), json!(user_id));
    for (k, v) in row.0.iter() {
        if k != "ID" {
            m.insert(k.clone(), json!(v.clone().unwrap_or_default()));
        }
    }
    Ok(Value::Object(m))
}

/// `username_exists( $username )` — the user ID or `None`.
pub fn username_exists(ctx: &Ctx, login: &str) -> RfResult<Option<u64>> {
    let id = ctx
        .db()
        .get_var(
            &format!(
                "SELECT ID FROM {} WHERE user_login = ? LIMIT 1",
                ctx.db().users()
            ),
            (login,),
        )?
        .and_then(|v| v.parse::<u64>().ok());
    let v = apply_filters(
        ctx,
        "username_exists",
        id.map(Value::from).unwrap_or(Value::Bool(false)),
        &[json!(login)],
    );
    Ok(v.as_u64().filter(|n| *n > 0))
}

/// `email_exists( $email )` — the user ID or `None`.
pub fn email_exists(ctx: &Ctx, email: &str) -> RfResult<Option<u64>> {
    let id = ctx
        .db()
        .get_var(
            &format!(
                "SELECT ID FROM {} WHERE user_email = ? LIMIT 1",
                ctx.db().users()
            ),
            (email,),
        )?
        .and_then(|v| v.parse::<u64>().ok());
    let v = apply_filters(
        ctx,
        "email_exists",
        id.map(Value::from).unwrap_or(Value::Bool(false)),
        &[json!(email)],
    );
    Ok(v.as_u64().filter(|n| *n > 0))
}

/// All raw values of a user meta key (`get_metadata_raw( 'user', ... )`, unserialized).
pub fn get_user_meta_all(ctx: &Ctx, user_id: u64, key: &str) -> RfResult<Vec<Value>> {
    let rows = ctx.db().get_col(
        &format!(
            "SELECT meta_value FROM {} WHERE user_id = ? AND meta_key = ? ORDER BY umeta_id",
            ctx.db().usermeta()
        ),
        (user_id, key),
    )?;
    Ok(rows.iter().map(|v| maybe_unserialize(v)).collect())
}

/// `add_user_meta( $user_id, $key, $value )` (non-unique). Returns the new `umeta_id`.
pub fn add_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: &Value) -> RfResult<u64> {
    let raw = maybe_serialize(value);
    ctx.db().insert(
        &ctx.db().usermeta(),
        &[
            ("user_id", DbValue::from(user_id)),
            ("meta_key", DbValue::from(key)),
            ("meta_value", DbValue::from(raw)),
        ],
    )
}

/// `update_user_meta( $user_id, $key, $value )` — adds the row when missing, updates every
/// row of the key otherwise; no-op when the single existing value is identical.
pub fn update_user_meta(ctx: &Ctx, user_id: u64, key: &str, value: &Value) -> RfResult<bool> {
    let old = get_user_meta_all(ctx, user_id, key)?;
    if old.is_empty() {
        add_user_meta(ctx, user_id, key, value)?;
        return Ok(true);
    }
    if old.len() == 1 && &old[0] == value {
        return Ok(false);
    }
    let raw = maybe_serialize(value);
    ctx.db().update(
        &ctx.db().usermeta(),
        &[("meta_value", DbValue::from(raw))],
        &[
            ("user_id", DbValue::from(user_id)),
            ("meta_key", DbValue::from(key)),
        ],
    )?;
    Ok(true)
}

/// `WP_User::level_reduction()` over a capability list.
fn max_level(caps: &Map<String, Value>) -> u64 {
    let mut max = 0;
    for k in caps.keys() {
        let l = k.to_ascii_lowercase();
        if let Some(n) = l.strip_prefix("level_")
            && let Ok(v) = n.parse::<u64>()
            && v <= 10
            && (n.len() == 1 || n == "10")
        {
            max = max.max(v);
        }
    }
    max
}

/// `WP_User::set_role( $role )` — replaces the user's roles with `role`, updates
/// `{prefix}capabilities` and `{prefix}user_level`, fires `set_user_role`.
pub fn set_role(ctx: &Ctx, user_id: u64, role: &str) -> RfResult<()> {
    let prefix = ctx.db().prefix.clone();
    let cap_key = format!("{prefix}capabilities");
    let roles_table = Roles::load(ctx);
    let mut caps: Map<String, Value> = match get_user_meta_all(ctx, user_id, &cap_key)?
        .into_iter()
        .next()
    {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let current_roles: Vec<String> = caps
        .iter()
        .filter(|(k, v)| rf_core::php::truthy(v) && roles_table.has_role(k))
        .map(|(k, _)| k.clone())
        .collect();
    if current_roles.len() == 1 && current_roles[0] == role {
        return Ok(());
    }
    for r in &current_roles {
        caps.shift_remove(r);
    }
    if !role.is_empty() {
        caps.insert(role.to_string(), Value::Bool(true));
    }
    update_user_meta(ctx, user_id, &cap_key, &Value::Object(caps.clone()))?;
    // get_role_caps() + update_user_level_from_caps()
    let mut allcaps = Map::new();
    if !role.is_empty() {
        allcaps.extend(roles_table.caps(role));
    }
    allcaps.extend(caps);
    let level = max_level(&allcaps);
    update_user_meta(ctx, user_id, &format!("{prefix}user_level"), &json!(level))?;
    do_action(
        ctx,
        "set_user_role",
        &[json!(user_id), json!(role), json!(current_roles)],
    );
    Ok(())
}

/// `wp_update_user_counts()` / `wp_maybe_update_user_counts()` for a single site: stores
/// `user_count` (autoload off).
pub fn wp_update_user_counts(ctx: &Ctx) -> RfResult<bool> {
    let count = ctx
        .db()
        .get_var(
            &format!("SELECT COUNT(ID) as c FROM {}", ctx.db().users()),
            (),
        )?
        .unwrap_or_default();
    rf_core::options::update_option(ctx, "user_count", json!(count), Some(false))
}

/// `wp_maybe_update_user_counts()` — updates the count unless the site is "large"
/// (`wp_is_large_user_count()`, > 10000 users) and `enable_live_network_counts` says no.
pub fn wp_maybe_update_user_counts(ctx: &Ctx) -> RfResult<bool> {
    let count = rf_core::php::value_intval(&rf_core::options::get_option_or(
        ctx,
        "user_count",
        json!(-1),
    ));
    let large = rf_core::hooks::apply_filters_bool(
        ctx,
        "wp_is_large_user_count",
        count > 10000,
        &[json!(count), Value::Null],
    );
    if !rf_core::hooks::apply_filters_bool(
        ctx,
        "enable_live_network_counts",
        !large,
        &[json!("users")],
    ) {
        return Ok(false);
    }
    wp_update_user_counts(ctx)
}

/// `wp_create_user( $username, $password, $email )` — the creation path of
/// `wp_insert_user()`.
///
/// `hash_password` must be `wp_hash_password()` (rf-auth); it receives the password
/// exactly as WordPress would hash it. Creates the `users` row, the default user meta
/// (`nickname` … `locale`), assigns the `default_role`, updates `user_count`, adds
/// `dismissed_wp_pointers` (what `WP_Internal_Pointers::dismiss_pointers_for_new_users`
/// does) and fires `user_register`.
pub fn wp_create_user(
    ctx: &Ctx,
    username: &str,
    password: &str,
    email: &str,
    hash_password: &dyn Fn(&str) -> String,
) -> RfResult<u64> {
    let user_pass = hash_password(password);
    let sanitized_login = sanitize_user(ctx, username, true);
    let user_login = apply_filters_str(ctx, "pre_user_login", sanitized_login, &[])
        .trim()
        .to_string();
    if user_login.is_empty() {
        return Err(WpError::new(
            "empty_user_login",
            "Cannot create a user with an empty login name.",
        )
        .into());
    }
    if user_login.chars().count() > 60 {
        return Err(WpError::new(
            "user_login_too_long",
            "Username may not be longer than 60 characters.",
        )
        .into());
    }
    if username_exists(ctx, &user_login)?.is_some() {
        return Err(WpError::new(
            "existing_user_login",
            "Sorry, that username already exists!",
        )
        .into());
    }
    let illegal = apply_filters(ctx, "illegal_user_logins", json!([]), &[]);
    if illegal.as_array().is_some_and(|a| {
        a.iter()
            .any(|v| rf_core::php::to_php_string(v).to_lowercase() == user_login.to_lowercase())
    }) {
        return Err(
            WpError::new("invalid_username", "Sorry, that username is not allowed.").into(),
        );
    }
    let nicename_base: String = user_login.chars().take(50).collect();
    let user_nicename = apply_filters_str(
        ctx,
        "pre_user_nicename",
        sanitize_title(ctx, &nicename_base),
        &[],
    );
    if user_nicename.is_empty() {
        return Err(WpError::new(
            "empty_user_nicename",
            "Cannot create a user with an empty nicename.",
        )
        .into());
    }
    if user_nicename.chars().count() > 50 {
        return Err(WpError::new(
            "user_nicename_too_long",
            "Nicename may not be longer than 50 characters.",
        )
        .into());
    }
    let users = ctx.db().users();
    let check_sql =
        format!("SELECT ID FROM {users} WHERE user_nicename = ? AND user_login != ? LIMIT 1");
    let mut user_nicename = user_nicename;
    if ctx
        .db()
        .get_var(&check_sql, (user_nicename.clone(), user_login.clone()))?
        .is_some()
    {
        let mut suffix = 2u64;
        loop {
            let base_len = 49 - suffix.to_string().len();
            let alt = format!(
                "{}-{suffix}",
                user_nicename.chars().take(base_len).collect::<String>()
            );
            let taken = ctx
                .db()
                .get_var(&check_sql, (alt.clone(), user_login.clone()))?
                .is_some();
            suffix += 1;
            if !taken {
                user_nicename = alt;
                break;
            }
        }
    }
    let user_email = apply_filters_str(ctx, "pre_user_email", email, &[]);
    if ctx.cfg().constant("WP_IMPORTING").is_none() && email_exists(ctx, &user_email)?.is_some() {
        return Err(WpError::new(
            "existing_user_email",
            "Sorry, that email address is already used!",
        )
        .into());
    }
    let user_url = apply_filters_str(ctx, "pre_user_url", "", &[]);
    let user_registered = chrono::DateTime::from_timestamp(ctx.time(), 0)
        .unwrap_or_default()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let mut meta = Map::new();
    meta.insert(
        "nickname".into(),
        json!(apply_filters_str(
            ctx,
            "pre_user_nickname",
            user_login.clone(),
            &[]
        )),
    );
    meta.insert(
        "first_name".into(),
        json!(apply_filters_str(ctx, "pre_user_first_name", "", &[])),
    );
    meta.insert(
        "last_name".into(),
        json!(apply_filters_str(ctx, "pre_user_last_name", "", &[])),
    );
    let display_name = apply_filters_str(ctx, "pre_user_display_name", user_login.clone(), &[]);
    meta.insert(
        "description".into(),
        json!(apply_filters_str(ctx, "pre_user_description", "", &[])),
    );
    meta.insert("rich_editing".into(), json!("true"));
    meta.insert("syntax_highlighting".into(), json!("true"));
    meta.insert("infinite_scrolling".into(), json!("true"));
    meta.insert("comment_shortcuts".into(), json!("false"));
    meta.insert("admin_color".into(), json!("modern"));
    meta.insert("use_ssl".into(), json!("0"));
    meta.insert("show_admin_bar_front".into(), json!("true"));
    meta.insert("locale".into(), json!(""));

    let userdata = json!({"user_login": username, "user_email": email, "user_pass": password});
    let data = json!({
        "user_pass": user_pass,
        "user_nicename": user_nicename,
        "user_email": user_email,
        "user_url": user_url,
        "user_registered": user_registered,
        "user_activation_key": "",
        "display_name": display_name,
        "user_login": user_login,
    });
    let data = apply_filters(
        ctx,
        "wp_pre_insert_user_data",
        data,
        &[json!(false), Value::Null, userdata.clone()],
    );
    let Value::Object(data) = data else {
        return Err(WpError::new("empty_data", "Not enough data to create this user.").into());
    };
    if data.is_empty() {
        return Err(WpError::new("empty_data", "Not enough data to create this user.").into());
    }
    let cols: Vec<(String, DbValue)> = data
        .iter()
        .map(|(k, v)| (k.clone(), DbValue::from(rf_core::php::to_php_string(v))))
        .collect();
    let cols_ref: Vec<(&str, DbValue)> =
        cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let user_id = ctx.db().insert(&users, &cols_ref)?;

    do_action(
        ctx,
        "wp_set_password",
        &[json!(password), json!(user_id), json!(user_id)],
    );

    let meta = apply_filters(
        ctx,
        "insert_user_meta",
        Value::Object(meta),
        &[json!(user_id), json!(false), userdata.clone()],
    );
    let custom = apply_filters(
        ctx,
        "insert_custom_user_meta",
        json!({}),
        &[json!(user_id), json!(false), userdata.clone()],
    );
    let mut all_meta = meta.as_object().cloned().unwrap_or_default();
    if let Value::Object(c) = custom {
        all_meta.extend(c);
    }
    for (k, v) in &all_meta {
        add_user_meta(ctx, user_id, k, v)?;
    }

    let default_role = rf_core::options::get_option_str(ctx, "default_role");
    set_role(ctx, user_id, &default_role)?;

    // Default `user_register` callbacks (default-filters.php, admin-filters.php).
    wp_maybe_update_user_counts(ctx)?;
    if get_user_meta_all(ctx, user_id, "dismissed_wp_pointers")?.is_empty() {
        add_user_meta(ctx, user_id, "dismissed_wp_pointers", &json!(""))?;
    }
    do_action(ctx, "user_register", &[json!(user_id), userdata]);
    Ok(user_id)
}

/// The `wp_update_user()` call `wp_install()` makes after setting `$user->user_url`:
/// updates the `user_url` column (all other columns and meta keep their values) and fires
/// `profile_update`.
pub fn wp_update_user_url(ctx: &Ctx, user_id: u64, user_url: &str) -> RfResult<()> {
    let users = ctx.db().users();
    let old = ctx
        .db()
        .get_row(&format!("SELECT * FROM {users} WHERE ID = ?"), (user_id,))?;
    let url = apply_filters_str(ctx, "pre_user_url", user_url, &[]);
    if url.chars().count() > 100 {
        return Err(WpError::new(
            "user_url_too_long",
            "User URL may not be longer than 100 characters.",
        )
        .into());
    }
    ctx.db().update(
        &users,
        &[("user_url", DbValue::from(url))],
        &[("ID", DbValue::from(user_id))],
    )?;
    do_action(
        ctx,
        "profile_update",
        &[
            json!(user_id),
            old.map(|r| r.to_value()).unwrap_or(Value::Null),
            json!({"ID": user_id, "user_url": user_url}),
        ],
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        let mut m = Map::new();
        m.insert("level_10".into(), json!(true));
        m.insert("level_9".into(), json!(true));
        m.insert("read".into(), json!(true));
        assert_eq!(max_level(&m), 10);
        let mut m = Map::new();
        m.insert("level_0".into(), json!(true));
        assert_eq!(max_level(&m), 0);
    }
}
