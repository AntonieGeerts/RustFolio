//! PHP `crypt()` hash formats beyond bcrypt (which lives in [`crate::phpass`]):
//! MD5-crypt (`$1$`), SHA-256-crypt (`$5$`) and SHA-512-crypt (`$6$`), plus Argon2
//! (`$argon2i$` / `$argon2id$`) for `password_hash()` / `password_verify()` /
//! `password_needs_rehash()`.
//!
//! WordPress' `wp_check_password()` hands every hash that is not `$wp$`, `$P$` or MD5 to
//! PHP's `password_verify()`, which accepts any `crypt()` format; hashes imported from
//! other systems therefore keep working. Traditional/extended DES crypt is not supported.

use md5::Digest as _;
use rf_core::Value;
use rf_core::php::value_intval;

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn b64_from_24bit(out: &mut String, b2: u8, b1: u8, b0: u8, n: usize) {
    let mut w = ((b2 as u32) << 16) | ((b1 as u32) << 8) | b0 as u32;
    for _ in 0..n {
        out.push(ITOA64[(w & 0x3f) as usize] as char);
        w >>= 6;
    }
}

/// MD5-crypt (`$1$salt$...`, FreeBSD/glibc `crypt_md5`). `setting` starts with `$1$`.
pub fn md5_crypt(password: &[u8], setting: &str) -> Option<String> {
    let rest = setting.strip_prefix("$1$")?;
    let salt_end = rest.find('$').unwrap_or(rest.len()).min(8);
    let salt = &rest.as_bytes()[..salt_end];

    let mut alt = md5::Md5::new();
    alt.update(password);
    alt.update(salt);
    alt.update(password);
    let alt = alt.finalize();

    let mut ctx = md5::Md5::new();
    ctx.update(password);
    ctx.update(b"$1$");
    ctx.update(salt);
    let mut pl = password.len();
    while pl > 0 {
        let n = pl.min(16);
        ctx.update(&alt[..n]);
        pl -= n;
    }
    let mut i = password.len();
    while i > 0 {
        if i & 1 == 1 {
            ctx.update([0u8]);
        } else {
            ctx.update(&password[..1]);
        }
        i >>= 1;
    }
    let mut fin: [u8; 16] = ctx.finalize().into();
    for r in 0..1000 {
        let mut c = md5::Md5::new();
        if r & 1 == 1 {
            c.update(password);
        } else {
            c.update(fin);
        }
        if r % 3 != 0 {
            c.update(salt);
        }
        if r % 7 != 0 {
            c.update(password);
        }
        if r & 1 == 1 {
            c.update(fin);
        } else {
            c.update(password);
        }
        fin = c.finalize().into();
    }
    let mut out = String::from("$1$");
    out.push_str(std::str::from_utf8(salt).ok()?);
    out.push('$');
    for (a, b, c) in [(0, 6, 12), (1, 7, 13), (2, 8, 14), (3, 9, 15), (4, 10, 5)] {
        b64_from_24bit(&mut out, fin[a], fin[b], fin[c], 4);
    }
    b64_from_24bit(&mut out, 0, 0, fin[11], 2);
    Some(out)
}

const SHA_ROUNDS_DEFAULT: u64 = 5000;
const SHA_ROUNDS_MIN: u64 = 1000;
const SHA_ROUNDS_MAX: u64 = 999_999_999;

fn sha_digest(is512: bool, parts: &[&[u8]]) -> Vec<u8> {
    if is512 {
        let mut h = sha2::Sha512::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().to_vec()
    } else {
        let mut h = sha2::Sha256::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().to_vec()
    }
}

/// SHA-crypt (`$5$` SHA-256 / `$6$` SHA-512, Ulrich Drepper's specification, with the
/// optional `rounds=N$` parameter). Returns None (PHP's failure) for malformed settings.
pub fn sha_crypt(password: &[u8], setting: &str) -> Option<String> {
    let (is512, mut rest) = if let Some(r) = setting.strip_prefix("$6$") {
        (true, r)
    } else {
        let r = setting.strip_prefix("$5$")?;
        (false, r)
    };
    let mut rounds = SHA_ROUNDS_DEFAULT;
    let mut rounds_custom = false;
    if let Some(r) = rest.strip_prefix("rounds=") {
        let digits_end = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
        if r.as_bytes().get(digits_end) != Some(&b'$') || digits_end == 0 {
            return None;
        }
        let n: u64 = r[..digits_end].parse().ok()?;
        if !(SHA_ROUNDS_MIN..=SHA_ROUNDS_MAX).contains(&n) {
            return None;
        }
        rounds = n;
        rounds_custom = true;
        rest = &r[digits_end + 1..];
    }
    let salt_end = rest.find('$').unwrap_or(rest.len()).min(16);
    let salt = &rest.as_bytes()[..salt_end];
    let hlen = if is512 { 64 } else { 32 };
    let p = password;

    let b = sha_digest(is512, &[p, salt, p]);
    let mut a_in: Vec<u8> = Vec::with_capacity(p.len() * 3 + salt.len() + 64);
    a_in.extend_from_slice(p);
    a_in.extend_from_slice(salt);
    let mut cnt = p.len();
    while cnt > hlen {
        a_in.extend_from_slice(&b);
        cnt -= hlen;
    }
    a_in.extend_from_slice(&b[..cnt]);
    let mut cnt = p.len();
    while cnt > 0 {
        if cnt & 1 == 1 {
            a_in.extend_from_slice(&b);
        } else {
            a_in.extend_from_slice(p);
        }
        cnt >>= 1;
    }
    let a = sha_digest(is512, &[&a_in]);

    let dp_in: Vec<u8> = p.repeat(p.len());
    let dp = sha_digest(is512, &[&dp_in]);
    let p_bytes: Vec<u8> = dp.iter().cycle().take(p.len()).copied().collect();
    let ds_in: Vec<u8> = salt.repeat(16 + a[0] as usize);
    let ds = sha_digest(is512, &[&ds_in]);
    let s_bytes: Vec<u8> = ds.iter().cycle().take(salt.len()).copied().collect();

    let mut c = a;
    for r in 0..rounds {
        let mut parts: Vec<&[u8]> = Vec::with_capacity(4);
        if r & 1 == 1 {
            parts.push(&p_bytes);
        } else {
            parts.push(&c);
        }
        if r % 3 != 0 {
            parts.push(&s_bytes);
        }
        if r % 7 != 0 {
            parts.push(&p_bytes);
        }
        if r & 1 == 1 {
            parts.push(&c);
        } else {
            parts.push(&p_bytes);
        }
        c = sha_digest(is512, &parts);
    }

    let mut out = String::from(if is512 { "$6$" } else { "$5$" });
    if rounds_custom {
        out.push_str(&format!("rounds={rounds}$"));
    }
    out.push_str(std::str::from_utf8(salt).ok()?);
    out.push('$');
    if is512 {
        const ORDER: [(usize, usize, usize); 21] = [
            (0, 21, 42),
            (22, 43, 1),
            (44, 2, 23),
            (3, 24, 45),
            (25, 46, 4),
            (47, 5, 26),
            (6, 27, 48),
            (28, 49, 7),
            (50, 8, 29),
            (9, 30, 51),
            (31, 52, 10),
            (53, 11, 32),
            (12, 33, 54),
            (34, 55, 13),
            (56, 14, 35),
            (15, 36, 57),
            (37, 58, 16),
            (59, 17, 38),
            (18, 39, 60),
            (40, 61, 19),
            (62, 20, 41),
        ];
        for (x, y, z) in ORDER {
            b64_from_24bit(&mut out, c[x], c[y], c[z], 4);
        }
        b64_from_24bit(&mut out, 0, 0, c[63], 2);
    } else {
        const ORDER: [(usize, usize, usize); 10] = [
            (0, 10, 20),
            (21, 1, 11),
            (12, 22, 2),
            (3, 13, 23),
            (24, 4, 14),
            (15, 25, 5),
            (6, 16, 26),
            (27, 7, 17),
            (18, 28, 8),
            (9, 19, 29),
        ];
        for (x, y, z) in ORDER {
            b64_from_24bit(&mut out, c[x], c[y], c[z], 4);
        }
        b64_from_24bit(&mut out, 0, c[31], c[30], 3);
    }
    Some(out)
}

/// PHP's `PASSWORD_ARGON2I`.
pub const PASSWORD_ARGON2I: &str = "argon2i";
/// PHP's `PASSWORD_ARGON2ID`.
pub const PASSWORD_ARGON2ID: &str = "argon2id";
/// `PASSWORD_ARGON2_DEFAULT_MEMORY_COST` (KiB).
pub const PASSWORD_ARGON2_DEFAULT_MEMORY_COST: u32 = 65536;
/// `PASSWORD_ARGON2_DEFAULT_TIME_COST`.
pub const PASSWORD_ARGON2_DEFAULT_TIME_COST: u32 = 4;
/// `PASSWORD_ARGON2_DEFAULT_THREADS`.
pub const PASSWORD_ARGON2_DEFAULT_THREADS: u32 = 1;

/// `(memory_cost, time_cost, threads)` from `password_hash()` options (PHP defaults for
/// missing values). None for values PHP rejects with a `ValueError`.
pub fn argon2_options(options: &Value) -> Option<(u32, u32, u32)> {
    let get = |k: &str, d: u32| -> i64 { options.get(k).map(value_intval).unwrap_or(d as i64) };
    let m = get("memory_cost", PASSWORD_ARGON2_DEFAULT_MEMORY_COST);
    let t = get("time_cost", PASSWORD_ARGON2_DEFAULT_TIME_COST);
    let p = get("threads", PASSWORD_ARGON2_DEFAULT_THREADS);
    if !(8..=u32::MAX as i64).contains(&m) || !(1..=u32::MAX as i64).contains(&t) {
        return None;
    }
    if !(1..=0xFF_FFFF).contains(&p) || m < 8 * p {
        return None;
    }
    Some((m as u32, t as u32, p as u32))
}

/// PHP `password_hash( $password, PASSWORD_ARGON2I|PASSWORD_ARGON2ID, $options )`
/// (16-byte random salt, 32-byte hash, PHC string like `$argon2id$v=19$m=65536,t=4,p=1$...`).
pub fn password_hash_argon2(password: &[u8], algo: &str, options: &Value) -> Option<String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    let algorithm = match algo {
        PASSWORD_ARGON2I => argon2::Algorithm::Argon2i,
        PASSWORD_ARGON2ID => argon2::Algorithm::Argon2id,
        _ => return None,
    };
    let (m, t, p) = argon2_options(options)?;
    let params = argon2::Params::new(m, t, p, Some(32)).ok()?;
    let hasher = argon2::Argon2::new(algorithm, argon2::Version::V0x13, params);
    let mut salt = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
    let salt = SaltString::encode_b64(&salt).ok()?;
    hasher
        .hash_password(password, &salt)
        .ok()
        .map(|h| h.to_string())
}

/// `password_verify()` for `$argon2i$` / `$argon2id$` hashes.
pub fn argon2_verify(password: &[u8], hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    argon2::Argon2::default()
        .verify_password(password, &parsed)
        .is_ok()
}

/// The `password_get_info()` algorithm of a hash: `2y`, `argon2i`, `argon2id` or None.
pub fn password_algo_identify(hash: &str) -> Option<&'static str> {
    if hash.starts_with("$2y$") {
        Some("2y")
    } else if hash.starts_with("$argon2id$") {
        Some(PASSWORD_ARGON2ID)
    } else if hash.starts_with("$argon2i$") {
        Some(PASSWORD_ARGON2I)
    } else {
        None
    }
}

/// `password_needs_rehash()` for an Argon2 hash against the wanted options.
pub fn argon2_needs_rehash(hash: &str, options: &Value) -> bool {
    let Some((m, t, p)) = argon2_options(options) else {
        return true;
    };
    // $argon2id$v=19$m=65536,t=4,p=1$salt$hash
    let parts: Vec<&str> = hash.split('$').collect();
    let Some(params) = parts.iter().find(|s| s.starts_with("m=")) else {
        return true;
    };
    let mut cur = (0u32, 0u32, 0u32);
    for kv in params.split(',') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v: u32 = v.parse().unwrap_or(0);
        match k {
            "m" => cur.0 = v,
            "t" => cur.1 = v,
            "p" => cur.2 = v,
            _ => {}
        }
    }
    cur != (m, t, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::json;

    #[test]
    fn md5_and_sha_crypt_match_php() {
        // wp-php: crypt( $password, $setting )
        let cases: &[(&str, &str, &str)] = &[
            ("secret", "$1$abcdefgh$", "$1$abcdefgh$cHJi5PXp/ki/ktXzqlk6I1"),
            ("secret", "$1$ab$", "$1$ab$dslkcXxVH.x8LwW1W/oAB/"),
            (
                "pässwörd longer than sixteen bytes!!",
                "$1$abcdefghijkl",
                "$1$abcdefgh$FyuI5ka2/4V6Nx01C8C5q1",
            ),
            (
                "secret",
                "$5$saltsalt$",
                "$5$saltsalt$0IyaXrmV7.sGNS6tirgqHLqX/G.FBvgkYA.lpPdS5sA",
            ),
            (
                "secret",
                "$6$saltsalt$",
                "$6$saltsalt$TVLlQcbpFVof5W3Yz4DTP6gRstiNuHwwTt6GLc1E5n0U0aDehy0S5knV8wiOQSpT0Y77vwPZN.Pq.H91p5hVO1",
            ),
            (
                "secret",
                "$6$rounds=1000$saltsaltsaltsaltEXTRA$",
                "$6$rounds=1000$saltsaltsaltsalt$cv7no.30n.S75jcCNBQv6o7WVXQ5AaB1EpIeSKwsNupcnQDQ0DsukcAPRNjPumwKIBg2JK5ii9uw5enNnnA4N/",
            ),
            (
                "a much longer password that exceeds sixty four bytes in length for the sha512 test case ok",
                "$6$abc$",
                "$6$abc$M75aaTiXR0ydNW8YcCZQ6DbNEw4dbt1CgQYPQ1YOtUhnsYK640q0Fem4dB2lc8OeMaDRo7hiuD7CYrI4.Dptv.",
            ),
            (
                "a much longer password that exceeds thirty two bytes",
                "$5$rounds=2000$abc$",
                "$5$rounds=2000$abc$l47CO0xigUMCvYHKIBDYZSmpF1U6FKHWdy9ZTmEx7LC",
            ),
            (
                "",
                "$6$x$",
                "$6$x$QSmr1Bx2g4O6BzKvdkgOcyU6H91X6I/XBv5pSalMhSPkwdH6Beo3F455xZJg0v//bxVK5F4OE5k1.0xuR26MK0",
            ),
        ];
        for (pw, setting, expected) in cases {
            let got = if setting.starts_with("$1$") {
                md5_crypt(pw.as_bytes(), setting)
            } else {
                sha_crypt(pw.as_bytes(), setting)
            };
            assert_eq!(got.as_deref(), Some(*expected), "crypt({pw:?}, {setting:?})");
        }
        // crypt( 'secret', '$5$rounds=10$x$' ) === '*0'
        assert!(sha_crypt(b"secret", "$5$rounds=10$x$").is_none());
    }

    #[test]
    fn verifies_php_argon2_hashes() {
        // wp-php: password_hash( 'secret', PASSWORD_ARGON2ID, [ memory_cost 1024, time_cost 2 ] ),
        // password_hash( 'secret', PASSWORD_ARGON2I )
        let id = "$argon2id$v=19$m=1024,t=2,p=1$OFoyS0NYWFBMSEhnY3ZBWQ$WPI8pLkB1xbnEYCA/E2yxaBM/Sn+A3yntXqSdHryoYA";
        let i = "$argon2i$v=19$m=65536,t=4,p=1$N2tuQk5xUU9iTkJ6VVI1VA$FSY/3+vhUQc5h6nglaT7r0y84Qxm0grcsxHvncfuPJM";
        assert!(argon2_verify(b"secret", id));
        assert!(!argon2_verify(b"secrets", id));
        assert!(argon2_verify(b"secret", i));
        assert!(!argon2_needs_rehash(i, &json!([])));
        assert!(argon2_needs_rehash(id, &json!([])));
    }

    #[test]
    fn argon2_roundtrip_and_rehash() {
        let opts = json!({"memory_cost": 1024, "time_cost": 2, "threads": 1});
        let h = password_hash_argon2(b"secret", PASSWORD_ARGON2ID, &opts).unwrap();
        assert!(h.starts_with("$argon2id$v=19$m=1024,t=2,p=1$"));
        assert!(argon2_verify(b"secret", &h));
        assert!(!argon2_verify(b"Secret", &h));
        assert!(!argon2_needs_rehash(&h, &opts));
        assert!(argon2_needs_rehash(&h, &json!([])));
        assert_eq!(password_algo_identify(&h), Some("argon2id"));
    }
}
