//! Password-protected posts — port of `post_password_required()` (post-template.php)
//! with a local portable-phpass `PasswordHash::CheckPassword()` (`$P$` hashes, as set
//! by `wp-login.php?action=postpass`).

use super::get_post;
use md5::{Digest, Md5};
use rf_core::hooks::apply_filters_bool;
use rf_core::{Ctx, RfResult};

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn encode64(input: &[u8], count: usize) -> String {
    let at = |i: usize| -> u32 { input.get(i).copied().unwrap_or(0) as u32 };
    let mut out = String::new();
    let mut i = 0usize;
    loop {
        let mut value = at(i);
        i += 1;
        out.push(ITOA64[(value & 0x3f) as usize] as char);
        if i < count {
            value |= at(i) << 8;
        }
        out.push(ITOA64[((value >> 6) & 0x3f) as usize] as char);
        let cur = i;
        i += 1;
        if cur >= count {
            break;
        }
        if i < count {
            value |= at(i) << 16;
        }
        out.push(ITOA64[((value >> 12) & 0x3f) as usize] as char);
        let cur = i;
        i += 1;
        if cur >= count {
            break;
        }
        out.push(ITOA64[((value >> 18) & 0x3f) as usize] as char);
        if i >= count {
            break;
        }
    }
    out
}

/// `PasswordHash::crypt_private( $password, $setting )` (portable MD5 hashes).
pub fn phpass_crypt_private(password: &[u8], setting: &str) -> String {
    let fail = if setting.as_bytes().get(..2) == Some(b"*0") { "*1" } else { "*0" }.to_string();
    let id = setting.get(..3).unwrap_or("");
    if id != "$P$" && id != "$H$" {
        return fail;
    }
    let Some(count_log2) = setting.as_bytes().get(3).and_then(|c| ITOA64.iter().position(|x| x == c)) else {
        return fail;
    };
    if !(7..=30).contains(&count_log2) {
        return fail;
    }
    let Some(salt) = setting.as_bytes().get(4..12) else { return fail };
    let mut count: u64 = 1 << count_log2;
    let mut hash: Vec<u8> = Md5::digest([salt, password].concat()).to_vec();
    loop {
        hash = Md5::digest([hash.as_slice(), password].concat()).to_vec();
        count -= 1;
        if count == 0 {
            break;
        }
    }
    format!("{}{}", &setting[..12], encode64(&hash, 16))
}

/// `PasswordHash::CheckPassword( $password, $stored_hash )` for portable hashes.
pub fn phpass_check_password(password: &str, stored_hash: &str) -> bool {
    if password.len() > 4096 {
        return false;
    }
    phpass_crypt_private(password.as_bytes(), stored_hash) == stored_hash
}

/// `COOKIEHASH` — the `COOKIEHASH` constant, else `md5( siteurl )`.
pub fn cookiehash(ctx: &Ctx) -> String {
    if let Some(c) = ctx.cfg().constant("COOKIEHASH") {
        return c.to_string();
    }
    let siteurl = rf_core::options::get_option_str(ctx, "siteurl");
    if siteurl.is_empty() { String::new() } else { rf_core::util::md5_hex(siteurl.as_bytes()) }
}

/// `post_password_required( $post )` — reads the `wp-postpass_{COOKIEHASH}` cookie of
/// the current request.
pub fn post_password_required(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let post = get_post(ctx, post_id)?;
    let pv = post.as_ref().map(|p| p.to_value()).unwrap_or(rf_core::Value::Null);
    let Some(post) = post.filter(|p| !p.post_password.is_empty() && p.post_password != "0") else {
        return Ok(apply_filters_bool(ctx, "post_password_required", false, &[pv]));
    };
    let name = format!("wp-postpass_{}", cookiehash(ctx));
    let Some(cookie) = ctx.req.cookie(&name) else {
        return Ok(apply_filters_bool(ctx, "post_password_required", true, &[pv]));
    };
    let hash = super::formatting::stripslashes(cookie);
    let required = if !hash.starts_with("$P$B") { true } else { !phpass_check_password(&post.post_password, &hash) };
    Ok(apply_filters_bool(ctx, "post_password_required", required, &[pv]))
}
