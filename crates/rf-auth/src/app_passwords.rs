//! `WP_Application_Passwords` and the availability helpers in user.php
//! (`wp_is_application_passwords_supported`, `wp_is_application_passwords_available`,
//! `wp_is_application_passwords_available_for_user`).
//!
//! Storage: the `_application_passwords` user meta holds a PHP-serialized array of items
//! `{uuid, app_id, name, password ($generic$ fast hash), created, last_used, last_ip}`. Keys
//! are preserved exactly like PHP (deleting an item leaves the other indices untouched).

use crate::password::{wp_fast_hash, wp_generate_password, wp_generate_uuid4, wp_verify_fast_hash};
use crate::request::wp_get_environment_type;
use crate::users::{AuthUser, get_user_meta_single, get_userdata, update_user_meta};
use rf_core::hooks::{apply_filters_bool, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};

/// A PHP array of items with its keys (integer keys as strings).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhpList(pub Vec<(String, Value)>);

impl PhpList {
    /// From an unserialized meta value.
    pub fn from_value(v: Value) -> PhpList {
        match v {
            Value::Array(a) => PhpList(
                a.into_iter()
                    .enumerate()
                    .map(|(i, v)| (i.to_string(), v))
                    .collect(),
            ),
            Value::Object(m) => PhpList(m.into_iter().collect()),
            _ => PhpList::default(),
        }
    }
    /// To a value that serializes like the PHP array (list or keyed map).
    pub fn to_value(&self) -> Value {
        let is_list = self
            .0
            .iter()
            .enumerate()
            .all(|(i, (k, _))| *k == i.to_string());
        if is_list {
            Value::Array(self.0.iter().map(|(_, v)| v.clone()).collect())
        } else {
            Value::Object(self.0.iter().cloned().collect::<Map<String, Value>>())
        }
    }
    /// `$array[] = $item` (next integer key).
    pub fn push(&mut self, v: Value) {
        let next = self
            .0
            .iter()
            .filter_map(|(k, _)| k.parse::<i64>().ok())
            .max()
            .map(|m| m + 1)
            .unwrap_or(0)
            .max(0);
        self.0.push((next.to_string(), v));
    }
    /// Items without keys.
    pub fn values(&self) -> Vec<Value> {
        self.0.iter().map(|(_, v)| v.clone()).collect()
    }
}

/// `wp_is_application_passwords_supported()`: SSL or a `local` environment.
pub fn wp_is_application_passwords_supported(ctx: &Ctx) -> bool {
    rf_core::links::is_ssl(ctx) || wp_get_environment_type(ctx) == "local"
}

/// `wp_is_application_passwords_available()` (filter `wp_is_application_passwords_available`).
pub fn wp_is_application_passwords_available(ctx: &Ctx) -> bool {
    apply_filters_bool(
        ctx,
        "wp_is_application_passwords_available",
        wp_is_application_passwords_supported(ctx),
        &[],
    )
}

/// `wp_is_application_passwords_available_for_user( $user )`
/// (filter `wp_is_application_passwords_available_for_user`).
pub fn wp_is_application_passwords_available_for_user(ctx: &Ctx, user: &AuthUser) -> bool {
    if !wp_is_application_passwords_available(ctx) {
        return false;
    }
    if !user.exists() {
        return false;
    }
    apply_filters_bool(
        ctx,
        "wp_is_application_passwords_available_for_user",
        true,
        &[user.to_value()],
    )
}

/// `WP_Application_Passwords` (static class).
pub struct ApplicationPasswords;

impl ApplicationPasswords {
    /// `USERMETA_KEY_APPLICATION_PASSWORDS`.
    pub const USERMETA_KEY_APPLICATION_PASSWORDS: &'static str = "_application_passwords";
    /// `OPTION_KEY_IN_USE`.
    pub const OPTION_KEY_IN_USE: &'static str = "using_application_passwords";
    /// `PW_LENGTH`.
    pub const PW_LENGTH: usize = 24;

    /// `is_in_use()` — whether any application password was ever created on the network.
    pub fn is_in_use(ctx: &Ctx) -> bool {
        if !ctx.app.has_db() {
            return false;
        }
        truthy(&rf_core::options::get_site_option(
            ctx,
            Self::OPTION_KEY_IN_USE,
            Value::Bool(false),
        ))
    }

    /// `create_new_application_password( $user_id, $args )` → `(plain password, item)`.
    /// `args`: `name` (required, sanitized) and optional `app_id`.
    pub fn create_new_application_password(
        ctx: &Ctx,
        user_id: u64,
        args: &Value,
    ) -> RfResult<Result<(String, Value), WpError>> {
        let name = args
            .get("name")
            .map(to_php_string)
            .filter(|n| truthy(&json!(n)))
            .map(|n| crate::fmt::sanitize_text_field(ctx, &n));
        let name = match name {
            Some(n) if truthy(&json!(n)) => n,
            _ => {
                return Ok(Err(WpError::with_data(
                    "application_password_empty_name",
                    "An application name is required to create an application password.",
                    json!({"status": 400}),
                )));
            }
        };
        let new_password = wp_generate_password(ctx, Self::PW_LENGTH, false, false);
        let hashed = Self::hash_password(&new_password);
        let app_id = args
            .get("app_id")
            .filter(|v| truthy(v))
            .cloned()
            .unwrap_or(json!(""));
        let new_item = json!({
            "uuid": wp_generate_uuid4(),
            "app_id": app_id,
            "name": name,
            "password": hashed,
            "created": ctx.time(),
            "last_used": null,
            "last_ip": null,
        });
        let mut passwords = Self::get_list(ctx, user_id)?;
        passwords.push(new_item.clone());
        if !Self::set_user_application_passwords(ctx, user_id, &passwords)? {
            return Ok(Err(WpError::new(
                "db_error",
                "Could not save application password.",
            )));
        }
        if !Self::is_in_use(ctx) {
            rf_core::options::update_site_option(ctx, Self::OPTION_KEY_IN_USE, json!(true))?;
        }
        let mut action_args = args.clone();
        if let Value::Object(m) = &mut action_args {
            m.insert("name".into(), new_item["name"].clone());
        }
        do_action(
            ctx,
            "wp_create_application_password",
            &[
                json!(user_id),
                new_item.clone(),
                json!(new_password),
                action_args,
            ],
        );
        Ok(Ok((new_password, new_item)))
    }

    /// The stored list with keys; adds missing `uuid`s (and saves) like WordPress.
    pub fn get_list(ctx: &Ctx, user_id: u64) -> RfResult<PhpList> {
        let v = get_user_meta_single(ctx, user_id, Self::USERMETA_KEY_APPLICATION_PASSWORDS)?;
        let mut list = match v {
            Some(v @ (Value::Array(_) | Value::Object(_))) => PhpList::from_value(v),
            _ => return Ok(PhpList::default()),
        };
        let mut save = false;
        for (_, item) in list.0.iter_mut() {
            if item.get("uuid").is_none_or(Value::is_null)
                && let Value::Object(m) = item {
                    m.insert("uuid".into(), json!(wp_generate_uuid4()));
                    save = true;
                }
        }
        if save {
            Self::set_user_application_passwords(ctx, user_id, &list)?;
        }
        Ok(list)
    }

    /// `get_user_application_passwords( $user_id )`.
    pub fn get_user_application_passwords(ctx: &Ctx, user_id: u64) -> RfResult<Vec<Value>> {
        Ok(Self::get_list(ctx, user_id)?.values())
    }

    /// `get_user_application_password( $user_id, $uuid )`.
    pub fn get_user_application_password(
        ctx: &Ctx,
        user_id: u64,
        uuid: &str,
    ) -> RfResult<Option<Value>> {
        Ok(Self::get_list(ctx, user_id)?
            .0
            .into_iter()
            .map(|(_, v)| v)
            .find(|p| p.get("uuid").and_then(Value::as_str) == Some(uuid)))
    }

    /// `application_name_exists_for_user( $user_id, $name )` (case-insensitive).
    pub fn application_name_exists_for_user(ctx: &Ctx, user_id: u64, name: &str) -> RfResult<bool> {
        // PHP 8 strtolower() is ASCII-only.
        let lname = name.to_ascii_lowercase();
        Ok(Self::get_list(ctx, user_id)?.0.iter().any(|(_, p)| {
            p.get("name")
                .map(to_php_string)
                .unwrap_or_default()
                .to_ascii_lowercase()
                == lname
        }))
    }

    /// `update_application_password( $user_id, $uuid, $update )` (only `name` is updatable).
    pub fn update_application_password(
        ctx: &Ctx,
        user_id: u64,
        uuid: &str,
        update: &Value,
    ) -> RfResult<Result<(), WpError>> {
        let mut list = Self::get_list(ctx, user_id)?;
        let Some(idx) = list
            .0
            .iter()
            .position(|(_, p)| p.get("uuid").and_then(Value::as_str) == Some(uuid))
        else {
            return Ok(Err(WpError::new(
                "application_password_not_found",
                "Could not find an application password with that id.",
            )));
        };
        let mut update = update.clone();
        if let Some(n) = update.get("name").filter(|n| truthy(n)).map(to_php_string) {
            update["name"] = json!(crate::fmt::sanitize_text_field(ctx, &n));
        }
        let mut save = false;
        if let Some(n) = update.get("name").filter(|n| truthy(n)).map(to_php_string) {
            let item = &mut list.0[idx].1;
            if item.get("name").map(to_php_string).as_deref() != Some(n.as_str()) {
                item["name"] = json!(n);
                save = true;
            }
        }
        if save && !Self::set_user_application_passwords(ctx, user_id, &list)? {
            return Ok(Err(WpError::new(
                "db_error",
                "Could not save application password.",
            )));
        }
        do_action(
            ctx,
            "wp_update_application_password",
            &[json!(user_id), list.0[idx].1.clone(), update],
        );
        Ok(Ok(()))
    }

    /// `record_application_password_usage( $user_id, $uuid )` (at most once a day).
    pub fn record_application_password_usage(
        ctx: &Ctx,
        user_id: u64,
        uuid: &str,
    ) -> RfResult<Result<(), WpError>> {
        let mut list = Self::get_list(ctx, user_id)?;
        let Some(idx) = list
            .0
            .iter()
            .position(|(_, p)| p.get("uuid").and_then(Value::as_str) == Some(uuid))
        else {
            return Ok(Err(WpError::new(
                "application_password_not_found",
                "Could not find an application password with that id.",
            )));
        };
        let item = &mut list.0[idx].1;
        let last_used = item.get("last_used").map(value_intval).unwrap_or(0);
        if last_used + crate::constants::DAY_IN_SECONDS > ctx.time() {
            return Ok(Ok(()));
        }
        item["last_used"] = json!(ctx.time());
        item["last_ip"] = json!(ctx.req.remote_addr);
        if !Self::set_user_application_passwords(ctx, user_id, &list)? {
            return Ok(Err(WpError::new(
                "db_error",
                "Could not save application password.",
            )));
        }
        Ok(Ok(()))
    }

    /// `delete_application_password( $user_id, $uuid )`.
    pub fn delete_application_password(
        ctx: &Ctx,
        user_id: u64,
        uuid: &str,
    ) -> RfResult<Result<(), WpError>> {
        let mut list = Self::get_list(ctx, user_id)?;
        let Some(idx) = list
            .0
            .iter()
            .position(|(_, p)| p.get("uuid").and_then(Value::as_str) == Some(uuid))
        else {
            return Ok(Err(WpError::new(
                "application_password_not_found",
                "Could not find an application password with that id.",
            )));
        };
        let (_, item) = list.0.remove(idx);
        if !Self::set_user_application_passwords(ctx, user_id, &list)? {
            return Ok(Err(WpError::new(
                "db_error",
                "Could not delete application password.",
            )));
        }
        do_action(
            ctx,
            "wp_delete_application_password",
            &[json!(user_id), item],
        );
        Ok(Ok(()))
    }

    /// `delete_all_application_passwords( $user_id )` → number deleted.
    pub fn delete_all_application_passwords(
        ctx: &Ctx,
        user_id: u64,
    ) -> RfResult<Result<usize, WpError>> {
        let list = Self::get_list(ctx, user_id)?;
        if list.0.is_empty() {
            return Ok(Ok(0));
        }
        if !Self::set_user_application_passwords(ctx, user_id, &PhpList::default())? {
            return Ok(Err(WpError::new(
                "db_error",
                "Could not delete application passwords.",
            )));
        }
        for (_, item) in &list.0 {
            do_action(
                ctx,
                "wp_delete_application_password",
                &[json!(user_id), item.clone()],
            );
        }
        Ok(Ok(list.0.len()))
    }

    /// `set_user_application_passwords()` — `update_user_meta()` (false when unchanged).
    fn set_user_application_passwords(ctx: &Ctx, user_id: u64, list: &PhpList) -> RfResult<bool> {
        update_user_meta(
            ctx,
            user_id,
            Self::USERMETA_KEY_APPLICATION_PASSWORDS,
            &list.to_value(),
        )
    }

    /// `chunk_password( $raw_password )`: groups of 4 separated by spaces.
    pub fn chunk_password(raw_password: &str) -> String {
        let clean: String = raw_password
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        crate::fmt::chunk_split(&clean, 4, " ").trim().to_string()
    }

    /// `hash_password( $password )` — `wp_fast_hash()`.
    pub fn hash_password(password: &str) -> String {
        wp_fast_hash(password)
    }

    /// `check_password( $password, $hash )` (`wp_check_password()` for pre-6.8 hashes).
    pub fn check_password(ctx: &Ctx, password: &str, hash: &str) -> bool {
        if !hash.starts_with("$generic$") {
            return crate::password::wp_check_password(ctx, password, hash, None);
        }
        wp_verify_fast_hash(password, hash)
    }
}

/// Convenience: whether `user_id` may use application passwords.
pub fn user_can_use_application_passwords(ctx: &Ctx, user_id: u64) -> RfResult<bool> {
    Ok(match get_userdata(ctx, user_id)? {
        Some(u) => wp_is_application_passwords_available_for_user(ctx, &u),
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_list_keys() {
        let mut l = PhpList::default();
        l.push(json!({"a": 1}));
        l.push(json!({"a": 2}));
        assert!(l.to_value().is_array());
        l.0.remove(0);
        assert_eq!(
            rf_core::php::serialize(&l.to_value()),
            "a:1:{i:1;a:1:{s:1:\"a\";i:2;}}"
        );
        l.push(json!({"a": 3}));
        assert_eq!(l.0[1].0, "2");
        assert_eq!(
            ApplicationPasswords::chunk_password("WR8KCiI7PApQv9fnqKf62Jl0"),
            "WR8K CiI7 PApQ v9fn qKf6 2Jl0"
        );
        assert_eq!(
            ApplicationPasswords::chunk_password("WR8K CiI7-PApQ"),
            "WR8K CiI7 PApQ"
        );
    }
}
