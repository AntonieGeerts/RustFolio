//! Small shared helpers: translation shortcuts, `sprintf`, output bridging with rf-assets,
//! `get_bloginfo()`, `language_attributes()`, URL helpers of single-site WordPress.

use rf_core::hooks::{apply_filters_str, do_action};
use rf_core::{Ctx, Value};

/// `__( $text )` in the `default` text domain.
#[allow(non_snake_case)]
pub fn __(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )` in the `default` text domain.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// `esc_attr__( $text )`.
pub fn esc_attr__(ctx: &Ctx, text: &str) -> String {
    esc_attr(ctx, &__(ctx, text))
}

/// `esc_html__( $text )`.
pub fn esc_html__(ctx: &Ctx, text: &str) -> String {
    esc_html(ctx, &__(ctx, text))
}

/// `esc_html()` (filtered).
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_html(ctx, s)
}

/// `esc_attr()` (filtered).
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}

/// `esc_url()` (display context, filtered).
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url(ctx, s)
}

/// `sanitize_url()` (`esc_url_raw()`).
pub fn sanitize_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::sanitize_url(ctx, s, None)
}

/// PHP `sprintf()` for the `%s`, `%d`, `%n$s`, `%n$d` and `%%` conversions WordPress'
/// translatable strings use.
pub fn sprintf(fmt: &str, args: &[&str]) -> String {
    let b = fmt.as_bytes();
    let mut out = String::with_capacity(fmt.len() + 32);
    let mut i = 0;
    let mut next = 0usize;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&fmt[last..i]);
        let mut j = i + 1;
        if j < b.len() && b[j] == b'%' {
            out.push('%');
            i = j + 1;
            last = i;
            continue;
        }
        // Optional argnum.
        let mut argnum: Option<usize> = None;
        let start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > start && j < b.len() && b[j] == b'$' {
            argnum = fmt[start..j].parse::<usize>().ok().map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = start;
        }
        if j < b.len() && (b[j] == b's' || b[j] == b'd') {
            let idx = match argnum {
                Some(n) => n,
                None => {
                    let n = next;
                    next += 1;
                    n
                }
            };
            let a = args.get(idx).copied().unwrap_or("");
            if b[j] == b'd' {
                out.push_str(&rf_core::php::intval(a).to_string());
            } else {
                out.push_str(a);
            }
            i = j + 1;
            last = i;
        } else {
            // Unknown conversion: keep as-is.
            out.push('%');
            i += 1;
            last = i;
        }
    }
    out.push_str(&fmt[last..]);
    out
}

/// Formerly moved rf-assets' private buffer into the request output. rf-assets now
/// prints straight into the request output (`ctx.echo`), so this is a no-op kept for API
/// compatibility.
pub fn flush_assets(_ctx: &Ctx) {}

/// PHP `echo` for this crate: flushes pending rf-assets output first.
pub fn echo(ctx: &Ctx, s: &str) {
    flush_assets(ctx);
    if !s.is_empty() {
        ctx.echo(s);
    }
}

/// `do_action()` followed by [`flush_assets`].
pub fn do_action_out(ctx: &Ctx, tag: &str, args: &[Value]) {
    flush_assets(ctx);
    do_action(ctx, tag, args);
    flush_assets(ctx);
}

/// Turn a handler result into the final response exactly like the server's dispatcher:
/// a `Halt` (PHP `exit`) response is used as is, output still buffered (rf-assets' buffer
/// and nested `ob_start()` levels included) is prepended to the body, and the pending
/// status/headers/cookies of the request are merged in (and consumed, so the dispatcher
/// doesn't add them twice). Other errors are passed through.
pub fn respond(ctx: &Ctx, result: rf_core::RfResult<rf_core::Response>) -> rf_core::RfResult<rf_core::Response> {
    let mut resp = match result {
        Ok(r) => r,
        Err(rf_core::RfError::Halt(r)) => *r,
        // rf-models reports its `wp_die()` paths (duplicate comment, flood) as a WP_Error
        // carrying the HTTP status: `wp_die( $message, $status )`.
        Err(rf_core::RfError::Wp(e)) => {
            let data = e.get_error_data(None).cloned().unwrap_or(Value::Null);
            let status = data
                .get("response")
                .or_else(|| data.get("status"))
                .map(rf_core::php::value_intval)
                .or_else(|| data.is_number().then(|| rf_core::php::value_intval(&data)))
                .filter(|s| (100..600).contains(s))
                .unwrap_or(500) as u16;
            match rf_auth::wp_die(ctx, e.get_error_message().to_string(), "", rf_auth::DieArgs::status(status)) {
                rf_core::RfError::Halt(r) => *r,
                other => return Err(other),
            }
        }
        Err(e) => return Err(e),
    };
    flush_assets(ctx);
    while ctx.ob_level() > 1 {
        ctx.ob_end_flush();
    }
    let pending = ctx.take_output();
    if !pending.is_empty() {
        let mut body = pending.into_bytes();
        body.extend_from_slice(&resp.body);
        resp.body = body;
    }
    let out = std::mem::take(&mut *ctx.out.borrow_mut());
    if let Some(s) = out.status
        && resp.status == 200 {
            resp.status = s;
        }
    let mut merged: Vec<(String, String)> = Vec::new();
    for (n, v) in out.headers {
        let multi = n.eq_ignore_ascii_case("set-cookie") || n.eq_ignore_ascii_case("link");
        let skip = if multi {
            resp.headers.iter().any(|(rn, rv)| rn.eq_ignore_ascii_case(&n) && *rv == v)
        } else {
            resp.headers.iter().any(|(rn, _)| rn.eq_ignore_ascii_case(&n))
        };
        if !skip {
            merged.push((n, v));
        }
    }
    merged.append(&mut resp.headers);
    resp.headers = merged;
    if resp.header("content-type").is_none() && resp.status != 204 && resp.status != 304 {
        resp.headers.push(("Content-Type".into(), "text/html; charset=UTF-8".into()));
    }
    Ok(resp)
}

/// `is_multisite()` — RustFolio is single-site.
pub fn is_multisite() -> bool {
    false
}

/// `network_site_url( $path, $scheme )` on single site: `site_url()`.
pub fn network_site_url(ctx: &Ctx, path: &str, scheme: Option<&str>) -> String {
    rf_core::links::site_url_scheme(ctx, path, scheme)
}

/// `network_home_url( $path )` on single site: `home_url()`.
pub fn network_home_url(ctx: &Ctx, path: &str) -> String {
    rf_core::links::home_url(ctx, path)
}

/// `wp_registration_url()` (filter `register_url`).
pub fn wp_registration_url(ctx: &Ctx) -> String {
    let url = rf_core::links::site_url_scheme(ctx, "wp-login.php?action=register", Some("login"));
    apply_filters_str(ctx, "register_url", url, &[])
}

/// `checked( $checked, true, false )`.
pub fn checked(checked: bool) -> &'static str {
    if checked { " checked='checked'" } else { "" }
}

/// `get_bloginfo( $show, $filter )`. `display = true` is the `'display'` filter context
/// (`bloginfo` / `bloginfo_url` filters).
pub fn get_bloginfo(ctx: &Ctx, show: &str, display: bool) -> String {
    rf_core::bloginfo::get_bloginfo(ctx, show, if display { "display" } else { "raw" })
}

/// `get_language_attributes( 'html' )` (filter `language_attributes`): rf-core's shared
/// implementation.
pub fn get_language_attributes(ctx: &Ctx) -> String {
    rf_core::bloginfo::get_language_attributes(ctx, "html")
}

/// `wp_parse_url( $url, PHP_URL_PATH )`.
pub fn url_path(url: &str) -> String {
    rf_formatting::url::wp_parse_url(url).and_then(|p| p.path).unwrap_or_default()
}

/// `wp_parse_url( $url, PHP_URL_SCHEME )`.
pub fn url_scheme(url: &str) -> Option<String> {
    rf_formatting::url::wp_parse_url(url).and_then(|p| p.scheme)
}

/// PHP `empty()` on an optional request string.
pub fn empty(v: Option<&str>) -> bool {
    match v {
        None => true,
        Some(s) => s.is_empty() || s == "0",
    }
}

/// PHP `empty()` on an optional request value (arrays count as non-empty when non-empty).
pub fn empty_value(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(v) => !rf_core::php::truthy(v),
    }
}

/// `$_REQUEST[$name]` if it is a string (PHP `is_string()` check).
pub fn request_str<'a>(ctx: &'a Ctx, name: &str) -> Option<&'a str> {
    ctx.req.param_value(name).and_then(Value::as_str)
}

/// `$_POST[$name]` if it is a string.
pub fn post_str<'a>(ctx: &'a Ctx, name: &str) -> Option<&'a str> {
    ctx.req.post.get(name).and_then(Value::as_str)
}

/// `$_GET[$name]` if it is a string.
pub fn get_str<'a>(ctx: &'a Ctx, name: &str) -> Option<&'a str> {
    ctx.req.get.get(name).and_then(Value::as_str)
}

/// `isset( $_GET[$name] )`.
pub fn get_isset(ctx: &Ctx, name: &str) -> bool {
    ctx.req.get.get(name).is_some_and(|v| !v.is_null())
}

/// `isset( $_POST[$name] )`.
pub fn post_isset(ctx: &Ctx, name: &str) -> bool {
    ctx.req.post.get(name).is_some_and(|v| !v.is_null())
}

/// `isset( $_REQUEST[$name] )`.
pub fn request_isset(ctx: &Ctx, name: &str) -> bool {
    post_isset(ctx, name) || get_isset(ctx, name)
}

/// PHP `trim()` with the default character set.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `str_replace()` over a list of `(search, replace)` pairs, applied in order.
pub fn str_replace_all(s: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (a, b) in pairs {
        out = out.replace(a, b);
    }
    out
}

/// `wp_specialchars_decode( $s, ENT_QUOTES )`.
pub fn specialchars_decode_quotes(s: &str) -> String {
    rf_formatting::escape::wp_specialchars_decode(s, rf_formatting::escape::QuoteStyle::Quotes)
}

/// `wp_specialchars_decode( $s )` (default `ENT_NOQUOTES`).
pub fn specialchars_decode(s: &str) -> String {
    rf_formatting::escape::wp_specialchars_decode(s, rf_formatting::escape::QuoteStyle::NoQuotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn php_sprintf() {
        assert_eq!(sprintf("%1$s &lsaquo; %2$s &#8212; WordPress", &["Log In", "Site"]), "Log In &lsaquo; Site &#8212; WordPress");
        assert_eq!(sprintf("a %s b %s %%", &["1", "2"]), "a 1 b 2 %");
        assert_eq!(sprintf("[%s] Login Details", &["X"]), "[X] Login Details");
        assert_eq!(sprintf("%d items", &["12abc"]), "12 items");
    }
}
