//! `wp_salt()` and `wp_hash()`.

use crate::crypto::{HMAC_ALGOS, hash_hmac, hmac_md5};
use rf_core::hooks::{apply_filters_str, has_filter};
use rf_core::options::{get_site_option, update_site_option};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, RfError, RfResult, Value, json};
use std::collections::HashMap;

/// Per-request salt cache (PHP keeps `$cached_salts` in a function static).
#[derive(Default)]
struct SaltCache(HashMap<String, String>);

/// The value used in WordPress' sample config that must never be used as a salt.
pub const PLACEHOLDER_PHRASE: &str = "put your unique phrase here";

/// `$duplicated_keys` from `wp_salt()`: each defined key/salt constant value → whether it
/// is duplicated; the placeholder phrase is always marked duplicated.
fn duplicated_keys(ctx: &Ctx) -> HashMap<String, bool> {
    let mut dup: HashMap<String, bool> = HashMap::new();
    for first in ["AUTH", "SECURE_AUTH", "LOGGED_IN", "NONCE", "SECRET"] {
        for second in ["KEY", "SALT"] {
            if let Some(v) = ctx.cfg().constant(&format!("{first}_{second}")) {
                let seen = dup.contains_key(v);
                dup.insert(v.to_string(), seen);
            }
        }
    }
    dup.insert(PLACEHOLDER_PHRASE.to_string(), true);
    dup
}

/// A constant usable as key/salt: defined, truthy, and not duplicated.
fn usable_constant<'a>(ctx: &'a Ctx, name: &str, dup: &HashMap<String, bool>) -> Option<&'a str> {
    let v = ctx.cfg().constant(name)?;
    if !truthy(&json!(v)) || dup.get(v).copied().unwrap_or(false) {
        return None;
    }
    Some(v)
}

fn site_option_string(ctx: &Ctx, name: &str) -> String {
    let v = get_site_option(ctx, name, Value::Bool(false));
    if truthy(&v) {
        to_php_string(&v)
    } else {
        String::new()
    }
}

fn generate_and_store(ctx: &Ctx, name: &str) -> String {
    let v = crate::password::wp_generate_password(ctx, 64, true, true);
    if let Err(e) = update_site_option(ctx, name, json!(v)) {
        tracing::error!("wp_salt: could not store {name}: {e}");
    }
    v
}

/// `wp_salt( $scheme )`: the key+salt for `auth`, `secure_auth`, `logged_in`, `nonce`
/// or any custom scheme. Uses the wp-config constants; missing, empty, duplicated or
/// placeholder (`put your unique phrase here`) constants fall back to the
/// `{scheme}_key`/`{scheme}_salt` (or `secret_key`) site options, which are generated and
/// stored on first use. Filter: `salt`.
pub fn wp_salt(ctx: &Ctx, scheme: &str) -> String {
    let cached = ctx.st::<SaltCache>().borrow().0.get(scheme).cloned();
    let value = match cached {
        Some(v) => v,
        None => {
            let v = compute_salt(ctx, scheme);
            ctx.st::<SaltCache>()
                .borrow_mut()
                .0
                .insert(scheme.to_string(), v.clone());
            v
        }
    };
    if !has_filter(ctx, "salt") {
        return value;
    }
    apply_filters_str(ctx, "salt", value, &[json!(scheme)])
}

fn compute_salt(ctx: &Ctx, scheme: &str) -> String {
    let dup = duplicated_keys(ctx);
    let mut key = String::new();
    let mut salt = String::new();
    if let Some(v) = usable_constant(ctx, "SECRET_KEY", &dup) {
        key = v.to_string();
    }
    if scheme == "auth"
        && let Some(v) = usable_constant(ctx, "SECRET_SALT", &dup) {
            salt = v.to_string();
        }
    if ["auth", "secure_auth", "logged_in", "nonce"].contains(&scheme) {
        for (ty, slot) in [("key", &mut key), ("salt", &mut salt)] {
            let constant = format!("{}_{}", scheme, ty).to_uppercase();
            if let Some(v) = usable_constant(ctx, &constant, &dup) {
                *slot = v.to_string();
            } else if slot.is_empty() {
                let opt = format!("{scheme}_{ty}");
                *slot = site_option_string(ctx, &opt);
                if slot.is_empty() {
                    *slot = generate_and_store(ctx, &opt);
                }
            }
        }
    } else {
        if key.is_empty() {
            key = site_option_string(ctx, "secret_key");
            if key.is_empty() {
                key = generate_and_store(ctx, "secret_key");
            }
        }
        salt = hmac_md5(scheme, &key);
    }
    format!("{key}{salt}")
}

/// `wp_hash( $data, $scheme )` — `hash_hmac( 'md5', $data, wp_salt( $scheme ) )`.
pub fn wp_hash(ctx: &Ctx, data: &str, scheme: &str) -> String {
    hmac_md5(data, &wp_salt(ctx, scheme))
}

/// `wp_hash( $data, $scheme, $algo )` with an explicit algorithm. Unsupported algorithms
/// produce an error (WordPress throws `InvalidArgumentException`).
pub fn wp_hash_algo(ctx: &Ctx, data: &str, scheme: &str, algo: &str) -> RfResult<String> {
    let salt = wp_salt(ctx, scheme);
    hash_hmac(algo, data, &salt).ok_or_else(|| {
        RfError::other(format!(
            "Unsupported hashing algorithm: {algo}. Supported algorithms are: {}",
            HMAC_ALGOS.join(", ")
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn salts_and_hashes_match_wp_php() {
        let ctx = Ctx::cli(rf_core::testing::offline_app());
        assert_eq!(wp_salt(&ctx, "auth"), "rp-dev-auth_keyrp-dev-auth_salt");
        assert_eq!(
            wp_salt(&ctx, "secure_auth"),
            "rp-dev-secure_auth_keyrp-dev-secure_auth_salt"
        );
        assert_eq!(
            wp_salt(&ctx, "logged_in"),
            "rp-dev-logged_in_keyrp-dev-logged_in_salt"
        );
        assert_eq!(wp_salt(&ctx, "nonce"), "rp-dev-nonce_keyrp-dev-nonce_salt");
        // wp-php: wp_hash("hello"), wp_hash("hello","nonce"), wp_hash("hello","logged_in","sha256")
        assert_eq!(
            wp_hash(&ctx, "hello", "auth"),
            "1203170dd62d005da80b5bde61fe6cb8"
        );
        assert_eq!(
            wp_hash(&ctx, "hello", "nonce"),
            "3050c55e9057e0c239ca4ff89c65c48d"
        );
        assert_eq!(
            wp_hash_algo(&ctx, "hello", "logged_in", "sha256").unwrap(),
            "5af74d6c092a73562ae41d43929dd63bf2f0afabacb359a593d71fcb3c988508"
        );
        assert!(wp_hash_algo(&ctx, "hello", "auth", "crc32").is_err());
        rf_core::hooks::add_filter(&ctx, "salt", "t", 10, |_, v, a| {
            json!(format!(
                "{}|{}",
                v.as_str().unwrap(),
                a[0].as_str().unwrap()
            ))
        });
        assert_eq!(
            wp_salt(&ctx, "auth"),
            "rp-dev-auth_keyrp-dev-auth_salt|auth"
        );
    }

    #[test]
    fn duplicated_and_placeholder_constants() {
        let src = "define('AUTH_KEY','same');define('AUTH_SALT','same');define('NONCE_KEY','put your unique phrase here');\
                   define('NONCE_SALT','ns');define('SECRET_KEY','sk');";
        let cfg = rf_core::Config::parse_wp_config(src, "web".into());
        let app = rf_core::AppBuilder::new(cfg, None).build();
        let ctx = Ctx::cli(app);
        let dup = duplicated_keys(&ctx);
        assert_eq!(dup.get("same"), Some(&true));
        assert_eq!(dup.get("ns"), Some(&false));
        assert!(usable_constant(&ctx, "AUTH_KEY", &dup).is_none());
        assert!(usable_constant(&ctx, "NONCE_KEY", &dup).is_none());
        assert_eq!(usable_constant(&ctx, "NONCE_SALT", &dup), Some("ns"));
        // SECRET_KEY is used as the key when NONCE_KEY is unusable.
        // (No DB here, so only the constant-driven branch is exercised.)
        let mut key = String::new();
        if let Some(v) = usable_constant(&ctx, "SECRET_KEY", &dup) {
            key = v.to_string();
        }
        assert_eq!(key, "sk");
    }
}
