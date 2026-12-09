//! Port of `wp-includes/class-phpass.php` (`PasswordHash`, phpass 0.5 / WordPress).
//!
//! WordPress uses it only in portable mode (`new PasswordHash( 8, true )`) to verify
//! legacy `$P$` password hashes and pre-6.8 `user_activation_key` hashes.

use crate::crypto::{md5_hex, md5_raw};

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// PHP class `PasswordHash`.
#[derive(Debug, Clone)]
pub struct PasswordHash {
    pub iteration_count_log2: u32,
    pub portable_hashes: bool,
}

impl PasswordHash {
    /// `new PasswordHash( $iteration_count_log2, $portable_hashes )`.
    pub fn new(iteration_count_log2: u32, portable_hashes: bool) -> Self {
        let iteration_count_log2 = if !(4..=31).contains(&iteration_count_log2) {
            8
        } else {
            iteration_count_log2
        };
        PasswordHash {
            iteration_count_log2,
            portable_hashes,
        }
    }

    /// `PasswordHash::get_random_bytes()`.
    pub fn get_random_bytes(&self, count: usize) -> Vec<u8> {
        use rand::RngCore;
        let mut v = vec![0u8; count];
        rand::rngs::OsRng.fill_bytes(&mut v);
        v
    }

    /// `PasswordHash::encode64()`.
    pub fn encode64(&self, input: &[u8], count: usize) -> String {
        let mut output = String::new();
        let mut i = 0usize;
        let at = |i: usize| -> u32 { input.get(i).copied().unwrap_or(0) as u32 };
        loop {
            let mut value = at(i);
            i += 1;
            output.push(ITOA64[(value & 0x3f) as usize] as char);
            if i < count {
                value |= at(i) << 8;
            }
            output.push(ITOA64[((value >> 6) & 0x3f) as usize] as char);
            let cur = i;
            i += 1;
            if cur >= count {
                break;
            }
            if i < count {
                value |= at(i) << 16;
            }
            output.push(ITOA64[((value >> 12) & 0x3f) as usize] as char);
            let cur = i;
            i += 1;
            if cur >= count {
                break;
            }
            output.push(ITOA64[((value >> 18) & 0x3f) as usize] as char);
            if i >= count {
                break;
            }
        }
        output
    }

    /// `PasswordHash::gensalt_private()`.
    pub fn gensalt_private(&self, input: &[u8]) -> String {
        let mut output = String::from("$P$");
        output.push(ITOA64[(self.iteration_count_log2 + 5).min(30) as usize] as char);
        output.push_str(&self.encode64(input, 6));
        output
    }

    /// `PasswordHash::crypt_private()`.
    pub fn crypt_private(&self, password: &[u8], setting: &str) -> String {
        let mut output = "*0".to_string();
        if setting.as_bytes().get(..2) == Some(b"*0") {
            output = "*1".to_string();
        }
        let id = setting.get(..3).unwrap_or("");
        if id != "$P$" && id != "$H$" {
            return output;
        }
        let Some(&c) = setting.as_bytes().get(3) else {
            return output;
        };
        let Some(count_log2) = ITOA64.iter().position(|&x| x == c) else {
            return output;
        };
        if !(7..=30).contains(&count_log2) {
            return output;
        }
        let mut count: u64 = 1 << count_log2;
        let Some(salt) = setting.as_bytes().get(4..12) else {
            return output;
        };
        let mut buf = Vec::with_capacity(16 + password.len());
        buf.extend_from_slice(salt);
        buf.extend_from_slice(password);
        let mut hash = md5_raw(&buf);
        loop {
            buf.clear();
            buf.extend_from_slice(&hash);
            buf.extend_from_slice(password);
            hash = md5_raw(&buf);
            count -= 1;
            if count == 0 {
                break;
            }
        }
        let mut output = String::from_utf8_lossy(&setting.as_bytes()[..12]).into_owned();
        output.push_str(&self.encode64(&hash, 16));
        output
    }

    /// `PasswordHash::gensalt_blowfish()`.
    pub fn gensalt_blowfish(&self, input: &[u8]) -> String {
        let itoa64 = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut output = String::from("$2a$");
        output.push((b'0' + (self.iteration_count_log2 / 10) as u8) as char);
        output.push((b'0' + (self.iteration_count_log2 % 10) as u8) as char);
        output.push('$');
        let at = |i: usize| -> u32 { input.get(i).copied().unwrap_or(0) as u32 };
        let mut i = 0;
        loop {
            let mut c1 = at(i);
            i += 1;
            output.push(itoa64[(c1 >> 2) as usize] as char);
            c1 = (c1 & 0x03) << 4;
            if i >= 16 {
                output.push(itoa64[c1 as usize] as char);
                break;
            }
            let mut c2 = at(i);
            i += 1;
            c1 |= c2 >> 4;
            output.push(itoa64[c1 as usize] as char);
            c1 = (c2 & 0x0f) << 2;
            c2 = at(i);
            i += 1;
            c1 |= c2 >> 6;
            output.push(itoa64[c1 as usize] as char);
            output.push(itoa64[(c2 & 0x3f) as usize] as char);
        }
        output
    }

    /// `PasswordHash::HashPassword()`.
    pub fn hash_password(&self, password: &str) -> String {
        if password.len() > 4096 {
            return "*".into();
        }
        let mut random = Vec::new();
        if !self.portable_hashes {
            random = self.get_random_bytes(16);
            let setting = self.gensalt_blowfish(&random);
            let hash = crypt_blowfish(password.as_bytes(), &setting);
            if hash.len() == 60 {
                return hash;
            }
        }
        if random.len() < 6 {
            random = self.get_random_bytes(6);
        }
        let hash = self.crypt_private(password.as_bytes(), &self.gensalt_private(&random));
        if hash.len() == 34 {
            return hash;
        }
        "*".into()
    }

    /// `PasswordHash::CheckPassword()`.
    pub fn check_password(&self, password: &str, stored_hash: &str) -> bool {
        if password.len() > 4096 {
            return false;
        }
        let mut hash = self.crypt_private(password.as_bytes(), stored_hash);
        if hash.starts_with('*') {
            hash = php_crypt(password.as_bytes(), stored_hash);
        }
        hash == stored_hash
    }
}

/// Blowfish `crypt()` for `$2a$`/`$2b$`/`$2x$`/`$2y$` settings; "*0" on failure (like PHP).
fn crypt_blowfish(password: &[u8], setting: &str) -> String {
    let Some(prefix) = setting.get(..4) else {
        return "*0".into();
    };
    if !matches!(prefix, "$2a$" | "$2b$" | "$2x$" | "$2y$") || setting.len() < 29 {
        return "*0".into();
    }
    let Some(Ok(cost)) = setting.get(4..6).map(str::parse::<u32>) else {
        return "*0".into();
    };
    if setting.as_bytes()[6] != b'$' {
        return "*0".into();
    }
    let Some(salt_str) = setting.get(7..29) else {
        return "*0".into();
    };
    let Some(salt) = decode_bcrypt_salt(salt_str) else {
        return "*0".into();
    };
    match bcrypt::hash_with_salt(password, cost, salt) {
        Ok(parts) => {
            let version = match prefix {
                "$2a$" => bcrypt::Version::TwoA,
                "$2b$" => bcrypt::Version::TwoB,
                "$2x$" => bcrypt::Version::TwoX,
                _ => bcrypt::Version::TwoY,
            };
            parts.format_for_version(version)
        }
        Err(_) => "*0".into(),
    }
}

/// Decode bcrypt's 22-char radix-64 salt into 16 bytes.
fn decode_bcrypt_salt(s: &str) -> Option<[u8; 16]> {
    const ALPHA: &[u8; 64] = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut vals = Vec::with_capacity(22);
    for c in s.bytes() {
        vals.push(ALPHA.iter().position(|&x| x == c)? as u32);
    }
    let mut out = Vec::with_capacity(18);
    for chunk in vals.chunks(4) {
        let mut acc: u32 = 0;
        for (i, v) in chunk.iter().enumerate() {
            acc |= v << (18 - 6 * i);
        }
        let nbytes = match chunk.len() {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => 0,
        };
        for i in 0..nbytes {
            out.push(((acc >> (16 - 8 * i)) & 0xff) as u8);
        }
    }
    out.truncate(16);
    out.try_into().ok()
}

/// PHP `crypt( $password, $salt )`: bcrypt (`$2a$`/`$2b$`/`$2x$`/`$2y$`), MD5-crypt (`$1$`)
/// and SHA-crypt (`$5$`/`$6$`). Failures (and the unsupported DES formats) yield PHP's
/// failure token `*0` (`*1` when the setting starts with `*0`), so comparisons fail.
pub fn php_crypt(password: &[u8], setting: &str) -> String {
    let fail = || {
        if setting.starts_with("*0") {
            "*1".to_string()
        } else {
            "*0".to_string()
        }
    };
    if setting.starts_with("$2") {
        let r = crypt_blowfish(password, setting);
        return if r == "*0" { fail() } else { r };
    }
    let r = if setting.starts_with("$1$") {
        crate::crypt::md5_crypt(password, setting)
    } else if setting.starts_with("$5$") || setting.starts_with("$6$") {
        crate::crypt::sha_crypt(password, setting)
    } else {
        // TODO: traditional / extended DES crypt.
        None
    };
    r.unwrap_or_else(fail)
}

/// PHP `password_verify( $password, $hash )`: Argon2 hashes via argon2, everything else
/// through `crypt()` (bcrypt, MD5-crypt, SHA-crypt) with a timing-safe comparison.
pub fn password_verify(password: &[u8], hash: &str) -> bool {
    if hash.starts_with("$argon2i$") || hash.starts_with("$argon2id$") {
        return crate::crypt::argon2_verify(password, hash);
    }
    let out = php_crypt(password, hash);
    if out.len() != hash.len() || hash.len() < 13 {
        return false;
    }
    crate::crypto::hash_equals(&out, hash)
}

/// Legacy plain-MD5 helper (`md5( $password )`).
pub fn md5_password(password: &str) -> String {
    md5_hex(password.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_wp_php_phpass_hash() {
        // Produced by wp-php: (new PasswordHash(8,true))->HashPassword("secret")
        let h = PasswordHash::new(8, true);
        assert!(h.check_password("secret", "$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0"));
        assert!(!h.check_password("Secret", "$P$BYFjHVtrpzvXB4iuhDifAOudZWkWfa0"));
    }

    #[test]
    fn hash_roundtrip() {
        let h = PasswordHash::new(8, true);
        let p = h.hash_password("pässword");
        assert!(p.starts_with("$P$B"));
        assert_eq!(p.len(), 34);
        assert!(h.check_password("pässword", &p));
    }

    #[test]
    fn crypt_bcrypt_matches_php() {
        // wp-php: crypt("secret", '$2a$08$abcdefghijklmnopqrstuu')
        assert_eq!(
            php_crypt(b"secret", "$2a$08$abcdefghijklmnopqrstuu"),
            "$2a$08$abcdefghijklmnopqrstuuKxCcvB7KZ7.BpDoK0bh6qM7Dl1/xiJa"
        );
        let h = PasswordHash::new(8, true);
        assert!(h.check_password(
            "secret",
            "$2a$08$abcdefghijklmnopqrstuuKxCcvB7KZ7.BpDoK0bh6qM7Dl1/xiJa"
        ));
        assert!(password_verify(
            b"secret",
            "$2y$10$FrXrq0Uc1V30L8xMhEDsxOSC/b35lB7.HvXEf.UAiooiC.3E0nwlS"
        ));
    }

    #[test]
    fn blowfish_salt() {
        let h = PasswordHash::new(8, false);
        let s = h.gensalt_blowfish(&[0u8; 16]);
        assert_eq!(s, "$2a$08$......................");
        let p = h.hash_password("x");
        assert!(p.starts_with("$2a$08$"));
        assert!(h.check_password("x", &p));
    }
}
