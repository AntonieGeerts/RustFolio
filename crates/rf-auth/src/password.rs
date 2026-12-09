//! Password hashing (`wp_hash_password`, `wp_check_password`, `wp_password_needs_rehash`,
//! `wp_set_password`), fast hashing (`wp_fast_hash`, `wp_verify_fast_hash`),
//! `wp_generate_password` (with the `random_password` filter) and `wp_generate_uuid4`.

use crate::crypto::{hash_equals, hash_hmac_raw, md5_hex, sodium_crypto_generichash};
use crate::phpass::{PasswordHash, password_verify};
use crate::users::{clean_user_cache, get_userdata};
use base64::Engine;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, value_intval};
use rf_core::{Ctx, RfResult, Value, json};

/// PHP's `PASSWORD_BCRYPT` constant (`'2y'`).
pub const PASSWORD_BCRYPT: &str = "2y";
/// PHP's default bcrypt cost.
pub const PASSWORD_BCRYPT_DEFAULT_COST: u32 = 10;

fn bcrypt_cost(options: &Value) -> u32 {
    match options.get("cost") {
        Some(v) => {
            let c = value_intval(v);
            if (4..=31).contains(&c) {
                c as u32
            } else {
                PASSWORD_BCRYPT_DEFAULT_COST
            }
        }
        None => PASSWORD_BCRYPT_DEFAULT_COST,
    }
}

/// PHP `password_hash( $password, PASSWORD_BCRYPT, $options )` → `$2y$10$...`.
pub fn password_hash_bcrypt(password: &[u8], cost: u32) -> String {
    match bcrypt::hash_with_result(password, cost) {
        Ok(parts) => parts.format_for_version(bcrypt::Version::TwoY),
        Err(e) => {
            tracing::error!("bcrypt failed: {e}");
            "*".into()
        }
    }
}

/// PHP `password_needs_rehash( $hash, PASSWORD_BCRYPT, $options )`.
pub fn password_needs_rehash_bcrypt(hash: &str, cost: u32) -> bool {
    // php_password_bcrypt_valid(): exactly "$2y$" and 60 chars.
    if !(hash.len() == 60 && hash.starts_with("$2y$")) {
        return true;
    }
    let old_cost: u32 = hash.get(4..6).and_then(|c| c.parse().ok()).unwrap_or(0);
    old_cost != cost
}

/// PHP `password_needs_rehash( $hash, $algo, $options )` for `2y` (bcrypt), `argon2i` and
/// `argon2id`: true when the hash uses another algorithm or other cost options.
pub fn password_needs_rehash(hash: &str, algo: &str, options: &Value) -> bool {
    if crate::crypt::password_algo_identify(hash) != Some(algo) {
        return true;
    }
    match algo {
        PASSWORD_BCRYPT => password_needs_rehash_bcrypt(hash, bcrypt_cost(options)),
        _ => crate::crypt::argon2_needs_rehash(hash, options),
    }
}

/// PHP `password_hash( $password, $algo, $options )` for `2y`, `argon2i`, `argon2id`.
/// Unknown algorithms (a `ValueError` in PHP) are logged and hashed with bcrypt.
pub fn password_hash(password: &[u8], algo: &str, options: &Value) -> String {
    if algo == crate::crypt::PASSWORD_ARGON2I || algo == crate::crypt::PASSWORD_ARGON2ID {
        if let Some(h) = crate::crypt::password_hash_argon2(password, algo, options) {
            return h;
        }
        tracing::error!("password_hash(): invalid {algo} options; using bcrypt");
    } else if algo != PASSWORD_BCRYPT {
        tracing::error!("password_hash(): unsupported algorithm '{algo}'; using bcrypt");
    }
    password_hash_bcrypt(password, bcrypt_cost(options))
}

fn algorithm(ctx: &Ctx) -> (String, Value) {
    let algo = apply_filters(
        ctx,
        "wp_hash_password_algorithm",
        json!(PASSWORD_BCRYPT),
        &[],
    );
    let algo = to_php_string(&algo);
    let options = apply_filters(ctx, "wp_hash_password_options", json!([]), &[json!(algo)]);
    (algo, options)
}

/// `base64_encode( hash_hmac( 'sha384', $password, 'wp-sha384', true ) )` — WordPress' bcrypt pre-hash.
pub fn wp_prehash_sha384(password: &str) -> String {
    let raw = hash_hmac_raw("sha384", password.as_bytes(), b"wp-sha384").unwrap_or_default();
    base64::engine::general_purpose::STANDARD.encode(raw)
}

/// `wp_hash_password( $password )`: `'$wp' . password_hash( base64( hmac-sha384 ), PASSWORD_BCRYPT )`.
///
/// Filters: `wp_hash_password_algorithm`, `wp_hash_password_options`. With another
/// algorithm (`argon2i`, `argon2id`) the untrimmed password is hashed directly with
/// `password_hash()` and no `$wp` prefix, like WordPress.
pub fn wp_hash_password(ctx: &Ctx, password: &str) -> String {
    if password.len() > 4096 {
        return "*".into();
    }
    let (algo, options) = algorithm(ctx);
    if algo != PASSWORD_BCRYPT {
        return password_hash(password.as_bytes(), &algo, &options);
    }
    let to_hash = wp_prehash_sha384(php_trim(password));
    format!(
        "$wp{}",
        password_hash_bcrypt(to_hash.as_bytes(), bcrypt_cost(&options))
    )
}

/// PHP `trim( $s )` with the default character list (`" \t\n\r\0\x0B"`).
pub fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `wp_check_password( $password, $hash, $user_id )`.
///
/// Accepts `$wp$2y$` (current), plain `$2y$` bcrypt, phpass portable `$P$`, and legacy
/// plain MD5 (hashes of 32 chars or fewer). Filter: `check_password`.
pub fn wp_check_password(ctx: &Ctx, password: &str, hash: &str, user_id: Option<u64>) -> bool {
    let check = if hash.len() <= 32 {
        hash_equals(hash, &md5_hex(password.as_bytes()))
    } else if password.len() > 4096 {
        false
    } else if let Some(rest) = hash.strip_prefix("$wp") {
        let to_verify = wp_prehash_sha384(password);
        password_verify(to_verify.as_bytes(), rest)
    } else if hash.starts_with("$P$") {
        PasswordHash::new(8, true).check_password(password, hash)
    } else {
        password_verify(password.as_bytes(), hash)
    };
    if !has_filter(ctx, "check_password") {
        return check;
    }
    let uid = user_id.map(|u| json!(u)).unwrap_or(json!(""));
    rf_core::php::truthy(&apply_filters(
        ctx,
        "check_password",
        json!(check),
        &[json!(password), json!(hash), uid],
    ))
}

/// `wp_password_needs_rehash( $hash, $user_id )`. Filter: `password_needs_rehash`.
pub fn wp_password_needs_rehash(ctx: &Ctx, hash: &str, user_id: Option<u64>) -> bool {
    let (algo, options) = algorithm(ctx);
    let prefixed = hash.starts_with("$wp");
    let needs = if algo == PASSWORD_BCRYPT && !prefixed {
        true
    } else {
        let h = if prefixed { &hash[3..] } else { hash };
        password_needs_rehash(h, &algo, &options)
    };
    if !has_filter(ctx, "password_needs_rehash") {
        return needs;
    }
    let uid = user_id.map(|u| json!(u)).unwrap_or(json!(""));
    rf_core::php::truthy(&apply_filters(
        ctx,
        "password_needs_rehash",
        json!(needs),
        &[json!(hash), uid],
    ))
}

/// `wp_set_password( $password, $user_id )`: stores a new hash, clears
/// `user_activation_key`, cleans the user cache and fires `wp_set_password`.
pub fn wp_set_password(ctx: &Ctx, password: &str, user_id: u64) -> RfResult<()> {
    let old = get_userdata(ctx, user_id)?;
    let hash = wp_hash_password(ctx, password);
    let db = ctx.db();
    db.update(
        &db.users(),
        &[
            ("user_pass", hash.into()),
            ("user_activation_key", "".into()),
        ],
        &[("ID", user_id.into())],
    )?;
    if let Some(u) = &old {
        clean_user_cache(ctx, u);
    }
    let old_v = old.map(|u| u.to_value()).unwrap_or(Value::Bool(false));
    do_action(
        ctx,
        "wp_set_password",
        &[json!(password), json!(user_id), old_v],
    );
    Ok(())
}

/// `wp_fast_hash( $message )`: `'$generic$' . base64url( sodium_crypto_generichash( $message, 'wp_fast_hash_6.8+', 30 ) )`.
pub fn wp_fast_hash(message: &str) -> String {
    let hashed =
        sodium_crypto_generichash(message.as_bytes(), b"wp_fast_hash_6.8+", 30).unwrap_or_default();
    format!(
        "$generic${}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hashed)
    )
}

/// `wp_verify_fast_hash( $message, $hash )` (phpass fallback for pre-6.8 hashes).
pub fn wp_verify_fast_hash(message: &str, hash: &str) -> bool {
    if !hash.starts_with("$generic$") {
        return PasswordHash::new(8, true).check_password(message, hash);
    }
    hash_equals(hash, &wp_fast_hash(message))
}

/// `wp_generate_password( $length, $special_chars, $extra_special_chars )` with the
/// `random_password` filter.
pub fn wp_generate_password(
    ctx: &Ctx,
    length: usize,
    special_chars: bool,
    extra_special_chars: bool,
) -> String {
    let pw = rf_core::util::wp_generate_password(length, special_chars, extra_special_chars);
    if !has_filter(ctx, "random_password") {
        return pw;
    }
    to_php_string(&apply_filters(
        ctx,
        "random_password",
        json!(pw),
        &[
            json!(length),
            json!(special_chars),
            json!(extra_special_chars),
        ],
    ))
}

/// `wp_generate_uuid4()`.
pub fn wp_generate_uuid4() -> String {
    let r = |max: i64| rf_core::util::wp_rand(0, max);
    format!(
        "{:04x}{:04x}-{:04x}-{:04x}-{:04x}-{:04x}{:04x}{:04x}",
        r(0xffff),
        r(0xffff),
        r(0xffff),
        r(0x0fff) | 0x4000,
        r(0x3fff) | 0x8000,
        r(0xffff),
        r(0xffff),
        r(0xffff)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx::cli(rf_core::testing::offline_app())
    }

    #[test]
    fn fast_hash_matches_wp_php() {
        // wp-php: echo wp_fast_hash("hello"), wp_fast_hash(""), ...
        assert_eq!(
            wp_fast_hash("hello"),
            "$generic$r1moMeJvxxvR3QHCdtisNArbSTT9LZiRRG5WJvuR"
        );
        assert_eq!(
            wp_fast_hash(""),
            "$generic$XJQGK2eUryTa4vHbU0bDv1Ml3wGPwaC1ATczq0o_"
        );
        assert_eq!(
            wp_fast_hash(
                "Ünïcödé pässwörd with a long tail 0123456789012345678901234567890123456789012345678901234567890123456789"
            ),
            "$generic$AxLppeb8UEReQCC3lZjpjDx5yU24EFP8h7iKRyt6"
        );
        assert!(wp_verify_fast_hash(
            "hello",
            "$generic$r1moMeJvxxvR3QHCdtisNArbSTT9LZiRRG5WJvuR"
        ));
        assert!(!wp_verify_fast_hash(
            "hellO",
            "$generic$r1moMeJvxxvR3QHCdtisNArbSTT9LZiRRG5WJvuR"
        ));
        // phpass fallback
        assert!(wp_verify_fast_hash(
            "secret",
            "$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0"
        ));
    }

    #[test]
    fn check_password_formats() {
        let c = ctx();
        // wp_ref admin password ("admin") hashed by WP 7.1.5.
        assert!(wp_check_password(
            &c,
            "admin",
            "$wp$2y$10$hNamRyMenz.BATSrE71dQ./Gys/GBT3Ve9eb554HnFlrbjBXprbLq",
            Some(1)
        ));
        assert!(!wp_check_password(
            &c,
            "admin2",
            "$wp$2y$10$hNamRyMenz.BATSrE71dQ./Gys/GBT3Ve9eb554HnFlrbjBXprbLq",
            Some(1)
        ));
        // wp_hash_password("secret") from wp-php
        assert!(wp_check_password(
            &c,
            "secret",
            "$wp$2y$10$R0GMKJu9crNq4Pd3RtQl..wKZW5G05pF6Xy6OM/DtFDo9Y68YPk0W",
            None
        ));
        // password_hash("secret", PASSWORD_BCRYPT)
        assert!(wp_check_password(
            &c,
            "secret",
            "$2y$10$FrXrq0Uc1V30L8xMhEDsxOSC/b35lB7.HvXEf.UAiooiC.3E0nwlS",
            None
        ));
        // phpass
        assert!(wp_check_password(
            &c,
            "secret",
            "$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0",
            None
        ));
        // md5
        assert!(wp_check_password(
            &c,
            "secret",
            "5ebe2294ecd0e0f08eab7690d2a6ee69",
            None
        ));
        assert!(!wp_check_password(
            &c,
            "secreT",
            "5ebe2294ecd0e0f08eab7690d2a6ee69",
            None
        ));
        // $H$ is not routed through phpass by wp_check_password (wp-php returns false)
        assert!(!wp_check_password(&c, "secret", "$H$9abcdefgh", None));
    }

    #[test]
    fn hash_roundtrip_and_rehash() {
        let c = ctx();
        let h = wp_hash_password(&c, "  secret ");
        assert!(h.starts_with("$wp$2y$10$"));
        assert_eq!(h.len(), 63);
        // the hash is of the trimmed password
        assert!(wp_check_password(&c, "secret", &h, None));
        assert!(!wp_password_needs_rehash(&c, &h, None));
        assert!(wp_password_needs_rehash(
            &c,
            "$2y$10$FrXrq0Uc1V30L8xMhEDsxOSC/b35lB7.HvXEf.UAiooiC.3E0nwlS",
            None
        ));
        assert!(wp_password_needs_rehash(
            &c,
            "$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0",
            None
        ));
        rf_core::hooks::add_filter(
            &c,
            "wp_hash_password_options",
            "t",
            10,
            |_, _, _| json!({"cost": 11}),
        );
        assert!(wp_password_needs_rehash(&c, &h, None));
        assert_eq!(wp_hash_password(&c, &"x".repeat(4097)), "*");
    }

    #[test]
    fn check_password_filter() {
        let c = ctx();
        rf_core::hooks::add_filter(&c, "check_password", "t", 10, |_, _, args| {
            json!(args[0] == json!("magic"))
        });
        assert!(wp_check_password(
            &c,
            "magic",
            "5ebe2294ecd0e0f08eab7690d2a6ee69",
            None
        ));
        assert!(!wp_check_password(
            &c,
            "secret",
            "5ebe2294ecd0e0f08eab7690d2a6ee69",
            None
        ));
    }

    #[test]
    fn uuid4_format() {
        let re = regex::Regex::new(
            "^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
        )
        .unwrap();
        for _ in 0..50 {
            assert!(re.is_match(&wp_generate_uuid4()));
        }
    }

    #[test]
    fn other_algorithms_match_wp_php() {
        let c = ctx();
        // wp-php with add_filter( 'wp_hash_password_algorithm', fn() => PASSWORD_ARGON2ID ):
        // wp_hash_password( " secret " ) — untrimmed, unprefixed.
        let php = "$argon2id$v=19$m=65536,t=4,p=1$OVBVdWNiQTJidjZTS0lZYw$zFGm0v8fPJ4ZClnEyJwW6FgSi4Z3kED9krRfKuqLTJE";
        assert!(wp_check_password(&c, " secret ", php, None));
        assert!(!wp_check_password(&c, "secret", php, None));
        // bcrypt is the default algorithm, so an argon2 hash needs a rehash.
        assert!(wp_password_needs_rehash(&c, php, None));
        rf_core::hooks::add_filter(&c, "wp_hash_password_algorithm", "t", 10, |_, _, _| {
            json!("argon2id")
        });
        assert!(!wp_password_needs_rehash(&c, php, None));
        let ours = wp_hash_password(&c, " secret ");
        assert!(ours.starts_with("$argon2id$v=19$m=65536,t=4,p=1$"), "{ours}");
        assert!(wp_check_password(&c, " secret ", &ours, None));
        assert!(wp_password_needs_rehash(
            &c,
            "$wp$2y$10$R0GMKJu9crNq4Pd3RtQl..wKZW5G05pF6Xy6OM/DtFDo9Y68YPk0W",
            None
        ));

        // crypt() formats through password_verify().
        assert!(wp_check_password(
            &c,
            "secret",
            "$6$saltsalt$TVLlQcbpFVof5W3Yz4DTP6gRstiNuHwwTt6GLc1E5n0U0aDehy0S5knV8wiOQSpT0Y77vwPZN.Pq.H91p5hVO1",
            None
        ));
        assert!(wp_check_password(
            &c,
            "secret",
            "$1$abcdefgh$cHJi5PXp/ki/ktXzqlk6I1",
            None
        ));
        assert!(!wp_check_password(
            &c,
            "secret2",
            "$1$abcdefgh$cHJi5PXp/ki/ktXzqlk6I1",
            None
        ));
        // bcrypt truncates at 72 bytes like PHP's crypt().
        let php72 = "$2y$04$abcdefghijklmnopqrstuuBzzIgyKkz7xMWYSzkIjUSnxEQFQ0WNe";
        assert!(wp_check_password(&c, &"a".repeat(80), php72, None));
        assert!(wp_check_password(&c, &"a".repeat(72), php72, None));
        // Malformed hashes never panic.
        assert!(!wp_check_password(&c, "x", "$2y$1€$abcdefghijklmnopqrstuuBzzIgyKkz7xMWYSzkIjUSnxEQFQ", None));
    }
}
