//! Redirect helpers from pluggable.php used by the auth flows: `wp_sanitize_redirect`,
//! `wp_validate_redirect`, `wp_redirect`, `wp_safe_redirect`, plus `nocache_headers`.
//!
//! PHP's `wp_redirect(); exit;` becomes:
//! ```ignore
//! if wp_redirect(ctx, &url, 302)? { return Err(rf_auth::redirect::exit()); }
//! ```
//! `wp_redirect` records the status and `Location`/`X-Redirect-By` headers on the `Ctx`
//! (like PHP's `header()`), and [`exit`] halts with an empty 200 response, which
//! `Ctx::finalize` turns into the recorded status/headers.

use crate::fmt::parse_url;
use rf_core::hooks::{apply_filters, apply_filters_i64, has_filter};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Response, RfError, RfResult, Value, json};

/// The headers `nocache_headers()` sends: `wp_get_nocache_headers()` (filter
/// `nocache_headers`) without its `'Last-Modified' => false` entry (callers remove that
/// header). For PHP's exact return value see [`wp_get_nocache_headers_value`].
pub fn wp_get_nocache_headers(ctx: &Ctx) -> Vec<(String, String)> {
    let defaults = json!({
        "Expires": "Wed, 11 Jan 1984 05:00:00 GMT",
        "Cache-Control": "no-cache, must-revalidate, max-age=0, no-store, private",
    });
    let v = if has_filter(ctx, "nocache_headers") {
        apply_filters(ctx, "nocache_headers", defaults, &[])
    } else {
        defaults
    };
    match v {
        Value::Object(m) => m
            .into_iter()
            .filter(|(k, _)| k != "Last-Modified")
            .map(|(k, v)| (k, to_php_string(&v)))
            .collect(),
        _ => Vec::new(),
    }
}

/// `wp_get_nocache_headers()` exactly as PHP returns it: the `nocache_headers`-filtered array
/// (`(array)` cast) with `'Last-Modified' => false` appended, as an ordered map. Use it where
/// the array is merged into other headers (e.g. `WP::send_headers()`, whose `wp_headers`
/// filter sees the `Last-Modified => false` entry and then removes the header).
pub fn wp_get_nocache_headers_value(ctx: &Ctx) -> Value {
    let defaults = json!({
        "Expires": "Wed, 11 Jan 1984 05:00:00 GMT",
        "Cache-Control": "no-cache, must-revalidate, max-age=0, no-store, private",
    });
    let v = if has_filter(ctx, "nocache_headers") {
        apply_filters(ctx, "nocache_headers", defaults, &[])
    } else {
        defaults
    };
    let mut headers = match v {
        Value::Object(m) => m,
        Value::Array(a) => a
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Null => rf_core::Map::new(),
        other => {
            let mut m = rf_core::Map::new();
            m.insert("0".into(), other);
            m
        }
    };
    headers.insert("Last-Modified".into(), Value::Bool(false));
    Value::Object(headers)
}

/// `nocache_headers()` on the context's pending response headers.
pub fn nocache_headers(ctx: &Ctx) {
    ctx.remove_header("Last-Modified");
    for (k, v) in wp_get_nocache_headers(ctx) {
        ctx.header(&k, &v);
    }
}

/// Apply `nocache_headers()` to a response under construction. PHP's
/// `header_remove( 'Last-Modified' )` acts on the whole pending header list, so a
/// `Last-Modified` queued on the context earlier is dropped too.
pub fn nocache_headers_on(ctx: &Ctx, resp: &mut Response) {
    ctx.remove_header("Last-Modified");
    resp.remove_header("Last-Modified");
    for (k, v) in wp_get_nocache_headers(ctx) {
        resp.set_header(&k, &v);
    }
}

fn deep_replace(search: &[&str], subject: &str) -> String {
    let mut s = subject.to_string();
    loop {
        let before = s.len();
        for n in search {
            s = s.replace(n, "");
        }
        if s.len() == before {
            return s;
        }
    }
}

/// `wp_sanitize_redirect( $location )`.
pub fn wp_sanitize_redirect(location: &str) -> String {
    let location = location.replace(' ', "%20");
    // URL-encode runs of valid multi-byte UTF-8 (all of a Rust &str's non-ASCII chars).
    let mut out = String::with_capacity(location.len());
    for ch in location.chars() {
        if ch.is_ascii() {
            if ch.is_ascii_alphanumeric() || "-~+_.?#=&;,/:%!*[]()@".contains(ch) {
                out.push(ch);
            }
        } else {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    deep_replace(&["%0d", "%0a", "%0D", "%0A"], &out)
}

/// `wp_validate_redirect( $location, $fallback_url )`: allows relative URLs and absolute
/// http(s) URLs on the home host (or `allowed_redirect_hosts`), else returns the fallback.
pub fn wp_validate_redirect(ctx: &Ctx, location: &str, fallback_url: &str) -> String {
    let mut location =
        wp_sanitize_redirect(location.trim_matches([' ', '\t', '\n', '\r', '\0', '\x08', '\x0B']));
    if location.starts_with("//") {
        location = format!("http:{location}");
    }
    let test = match location.find('?') {
        Some(cut) if cut > 0 => &location[..cut],
        _ => location.as_str(),
    };
    let Some(lp) = parse_url(test) else {
        return fallback_url.to_string();
    };
    if let Some(s) = &lp.scheme
        && s != "http" && s != "https" {
            return fallback_url.to_string();
        }
    if lp.host.is_none()
        && let Some(path) = &lp.path
            && !path.is_empty() && !path.starts_with('/') {
                let uri = ctx.request_uri();
                let mut dir = String::new();
                if !uri.is_empty() {
                    let p = parse_url(&format!("http://placeholder{uri}"))
                        .and_then(|u| u.path)
                        .unwrap_or_default();
                    let p = format!("{p}?");
                    dir = php_dirname(&p).replace('\\', "/");
                }
                location = format!("/{}{location}", format!("{dir}/").trim_start_matches('/'));
            }
    if lp.host.is_none()
        && (lp.scheme.is_some() || lp.user.is_some() || lp.pass.is_some() || lp.port.is_some())
    {
        return fallback_url.to_string();
    }
    for comp in [&lp.user, &lp.pass, &lp.host].into_iter().flatten() {
        if comp.contains([':', '/', '?', '#', '@']) {
            return fallback_url.to_string();
        }
    }
    let home = rf_core::links::home_url(ctx, "");
    let wpp_host = parse_url(&home).and_then(|p| p.host).unwrap_or_default();
    let allowed = apply_filters(
        ctx,
        "allowed_redirect_hosts",
        json!([wpp_host]),
        &[json!(lp.host.clone().unwrap_or_default())],
    );
    let allowed: Vec<String> = match allowed {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        other => vec![to_php_string(&other)],
    };
    if let Some(h) = &lp.host
        && !allowed.iter().any(|a| a == h) && wpp_host.to_lowercase() != *h {
            location = fallback_url.to_string();
        }
    location
}

/// PHP `dirname()` for URL paths.
fn php_dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => t[..i].to_string(),
        None => ".".into(),
    }
}

/// `wp_redirect( $location, $status )`: records `Location`, `X-Redirect-By` and the status
/// on the context. Returns false if the location was emptied by the `wp_redirect` filter.
/// A non-3xx status is a `wp_die()`.
pub fn wp_redirect(ctx: &Ctx, location: &str, status: u16) -> RfResult<bool> {
    let location = apply_filters(ctx, "wp_redirect", json!(location), &[json!(status)]);
    let location = to_php_string(&location);
    let status = apply_filters_i64(ctx, "wp_redirect_status", status as i64, &[json!(location)]);
    if location.is_empty() {
        return Ok(false);
    }
    if !(300..=399).contains(&status) {
        return Err(crate::die::wp_die(
            ctx,
            "HTTP redirect status code must be a redirection code, 3xx.",
            "",
            crate::die::DieArgs::default(),
        ));
    }
    let location = wp_sanitize_redirect(&location);
    ctx.status(status as u16);
    let by = apply_filters(
        ctx,
        "x_redirect_by",
        json!("WordPress"),
        &[json!(status), json!(location)],
    );
    if let Value::String(by) = by {
        ctx.header("X-Redirect-By", &by);
    }
    ctx.header("Location", &location);
    Ok(true)
}

/// `wp_safe_redirect( $location, $status )` (fallback: `wp_safe_redirect_fallback`, default `admin_url()`).
pub fn wp_safe_redirect(ctx: &Ctx, location: &str, status: u16) -> RfResult<bool> {
    let location = wp_sanitize_redirect(location);
    let fallback = rf_core::hooks::apply_filters_str(
        ctx,
        "wp_safe_redirect_fallback",
        rf_core::links::admin_url(ctx, ""),
        &[json!(status)],
    );
    let location = wp_validate_redirect(ctx, &location, &fallback);
    wp_redirect(ctx, &location, status)
}

/// PHP `exit` after headers were recorded on the context.
pub fn exit() -> RfError {
    RfError::halt(Response::new(200))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(
            wp_sanitize_redirect("http://x.com/a b<c>é%0d%0Ax"),
            "http://x.com/a%20bc%C3%A9x"
        );
        assert_eq!(wp_sanitize_redirect("%0%0dd"), "");
    }
}
