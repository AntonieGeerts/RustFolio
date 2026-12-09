//! Small helpers shared by the admin code: translation shortcuts (core text domain),
//! escaping with the request context, PHP `sprintf()`, `strnatcasecmp()`, option and
//! request accessors, `get_bloginfo()`, and the `checked()`/`selected()` family.

use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use std::cmp::Ordering;

// ---------------------------------------------------------------------------------------
// Translation (text domain "default").
// ---------------------------------------------------------------------------------------

/// `__( $text )`.
pub fn __(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}
/// `_x( $text, $context )`.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}
/// `_n( $single, $plural, $number )`.
pub fn _n(ctx: &Ctx, single: &str, plural: &str, number: i64) -> String {
    rf_l10n::_n(ctx, single, plural, number, "default")
}
/// `_nx( $single, $plural, $number, $context )`.
pub fn _nx(ctx: &Ctx, single: &str, plural: &str, number: i64, context: &str) -> String {
    rf_l10n::_nx(ctx, single, plural, number, context, "default")
}
/// `esc_html__( $text )`.
pub fn esc_html__(ctx: &Ctx, text: &str) -> String {
    esc_html(ctx, &__(ctx, text))
}
/// `esc_attr__( $text )`.
pub fn esc_attr__(ctx: &Ctx, text: &str) -> String {
    esc_attr(ctx, &__(ctx, text))
}
/// `esc_html_x( $text, $context )`.
pub fn esc_html_x(ctx: &Ctx, text: &str, context: &str) -> String {
    esc_html(ctx, &_x(ctx, text, context))
}
/// `esc_attr_x( $text, $context )`.
pub fn esc_attr_x(ctx: &Ctx, text: &str, context: &str) -> String {
    esc_attr(ctx, &_x(ctx, text, context))
}

// ---------------------------------------------------------------------------------------
// Escaping.
// ---------------------------------------------------------------------------------------

/// `esc_html()`.
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_html(ctx, s)
}
/// `esc_attr()`.
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}
/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url(ctx, s)
}
/// `esc_url_raw()` / `sanitize_url()`.
pub fn esc_url_raw(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_url_raw(ctx, s, None)
}
/// `esc_js()`.
pub fn esc_js(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_js(ctx, s)
}
/// `esc_textarea()`.
pub fn esc_textarea(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_textarea(ctx, s)
}
/// `wptexturize()`.
pub fn wptexturize(ctx: &Ctx, s: &str) -> String {
    rf_formatting::texturize::wptexturize(ctx, s)
}
/// `sanitize_html_class( $class, $fallback )`.
pub fn sanitize_html_class(ctx: &Ctx, class: &str, fallback: &str) -> String {
    rf_formatting::sanitize::sanitize_html_class(ctx, class, fallback)
}
/// `sanitize_title()` (save context).
pub fn sanitize_title(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_title(ctx, s, "", "save")
}
/// `sanitize_key()`.
pub fn sanitize_key(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_key(ctx, s)
}
/// `sanitize_text_field()`.
pub fn sanitize_text_field(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_text_field(ctx, s)
}
/// PHP `strip_tags()`.
pub fn strip_tags(s: &str) -> String {
    rf_formatting::phpfn::strip_tags(s)
}
/// `wp_strip_all_tags()`.
pub fn wp_strip_all_tags(s: &str) -> String {
    rf_formatting::text::wp_strip_all_tags(s, false)
}
/// `esc_html()` without filters (context-free) — for literal markup building.
pub fn h(s: &str) -> String {
    rf_core::escape::esc_html(s)
}

// ---------------------------------------------------------------------------------------
// PHP builtins.
// ---------------------------------------------------------------------------------------

/// PHP `sprintf()` for the directives WordPress' admin strings use: `%s`, `%d`, `%u`,
/// `%f`/`%.Nf`, `%%`, and positional `%1$s` / `%2$d`. Arguments are strings.
pub fn sprintf(fmt: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(fmt.len() + 16);
    let b = fmt.as_bytes();
    let mut i = 0;
    let mut next = 0usize;
    while i < b.len() {
        if b[i] != b'%' {
            let start = i;
            while i < b.len() && b[i] != b'%' {
                i += 1;
            }
            out.push_str(&fmt[start..i]);
            continue;
        }
        i += 1;
        if i >= b.len() {
            break;
        }
        if b[i] == b'%' {
            out.push('%');
            i += 1;
            continue;
        }
        // Argnum.
        let save = i;
        let mut num = 0usize;
        while i < b.len() && b[i].is_ascii_digit() {
            num = num * 10 + (b[i] - b'0') as usize;
            i += 1;
        }
        let argnum = if i < b.len() && b[i] == b'$' && num > 0 {
            i += 1;
            Some(num - 1)
        } else {
            i = save;
            None
        };
        // Flags / width / precision.
        let mut pad_char = ' ';
        let mut left = false;
        loop {
            match b.get(i) {
                Some(b'-') => {
                    left = true;
                    i += 1;
                }
                Some(b'0') => {
                    pad_char = '0';
                    i += 1;
                }
                Some(b'\'') if i + 1 < b.len() => {
                    pad_char = fmt[i + 1..].chars().next().unwrap_or(' ');
                    i += 1 + pad_char.len_utf8();
                }
                Some(b'+') | Some(b' ') => i += 1,
                _ => break,
            }
        }
        let mut width = 0usize;
        while i < b.len() && b[i].is_ascii_digit() {
            width = width * 10 + (b[i] - b'0') as usize;
            i += 1;
        }
        let mut precision: Option<usize> = None;
        if i < b.len() && b[i] == b'.' {
            i += 1;
            let mut p = 0usize;
            while i < b.len() && b[i].is_ascii_digit() {
                p = p * 10 + (b[i] - b'0') as usize;
                i += 1;
            }
            precision = Some(p);
        }
        let Some(&conv) = b.get(i) else { break };
        i += 1;
        let idx = match argnum {
            Some(n) => n,
            None => {
                let n = next;
                next += 1;
                n
            }
        };
        let arg = args.get(idx).copied().unwrap_or("");
        let s = match conv {
            b's' => match precision {
                Some(p) => arg.chars().take(p).collect(),
                None => arg.to_string(),
            },
            b'd' | b'i' => rf_core::php::intval(arg).to_string(),
            b'u' => (rf_core::php::intval(arg) as u64).to_string(),
            b'f' | b'F' => format!("{:.*}", precision.unwrap_or(6), rf_core::php::floatval(arg)),
            b'x' => format!("{:x}", rf_core::php::intval(arg)),
            b'X' => format!("{:X}", rf_core::php::intval(arg)),
            b'c' => char::from_u32(rf_core::php::intval(arg) as u32).map(|c| c.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        let len = s.chars().count();
        if width > len {
            let pad: String = std::iter::repeat_n(pad_char, width - len).collect();
            if left {
                out.push_str(&s);
                out.push_str(&pad);
            } else {
                out.push_str(&pad);
                out.push_str(&s);
            }
        } else {
            out.push_str(&s);
        }
    }
    out
}

/// PHP `strnatcmp()` / `strnatcasecmp()` (port of `strnatcmp_ex()`).
pub fn strnatcmp_ex(a: &str, b: &str, fold_case: bool) -> Ordering {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.is_empty() || b.is_empty() {
        return a.len().cmp(&b.len());
    }
    let at = |i: usize| -> u8 { a.get(i).copied().unwrap_or(0) };
    let bt = |i: usize| -> u8 { b.get(i).copied().unwrap_or(0) };
    let (mut ap, mut bp) = (0usize, 0usize);
    let mut leading = true;
    loop {
        let mut ca = at(ap);
        let mut cb = bt(bp);
        while leading && ca == b'0' && ap + 1 < a.len() && at(ap + 1).is_ascii_digit() {
            ap += 1;
            ca = at(ap);
        }
        while leading && cb == b'0' && bp + 1 < b.len() && bt(bp + 1).is_ascii_digit() {
            bp += 1;
            cb = bt(bp);
        }
        leading = false;
        while is_space(ca) {
            ap += 1;
            ca = at(ap);
        }
        while is_space(cb) {
            bp += 1;
            cb = bt(bp);
        }
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let r = if fractional {
                compare_left(a, &mut ap, b, &mut bp)
            } else {
                compare_right(a, &mut ap, b, &mut bp)
            };
            if r != Ordering::Equal {
                return r;
            } else if ap == a.len() && bp == b.len() {
                return Ordering::Equal;
            } else if ap == a.len() {
                return Ordering::Less;
            } else if bp == b.len() {
                return Ordering::Greater;
            }
            ca = at(ap);
            cb = bt(bp);
        }
        if fold_case {
            ca = ca.to_ascii_uppercase();
            cb = cb.to_ascii_uppercase();
        }
        match ca.cmp(&cb) {
            Ordering::Equal => {}
            o => return o,
        }
        ap += 1;
        bp += 1;
        if ap >= a.len() && bp >= b.len() {
            return Ordering::Equal;
        } else if ap >= a.len() {
            return Ordering::Less;
        } else if bp >= b.len() {
            return Ordering::Greater;
        }
    }
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn compare_right(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> Ordering {
    let mut bias = Ordering::Equal;
    loop {
        let ad = *ap < a.len() && a[*ap].is_ascii_digit();
        let bd = *bp < b.len() && b[*bp].is_ascii_digit();
        if !ad && !bd {
            return bias;
        } else if !ad {
            return Ordering::Less;
        } else if !bd {
            return Ordering::Greater;
        } else if a[*ap] < b[*bp] {
            if bias == Ordering::Equal {
                bias = Ordering::Less;
            }
        } else if a[*ap] > b[*bp] && bias == Ordering::Equal {
            bias = Ordering::Greater;
        }
        *ap += 1;
        *bp += 1;
    }
}

fn compare_left(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> Ordering {
    loop {
        let ad = *ap < a.len() && a[*ap].is_ascii_digit();
        let bd = *bp < b.len() && b[*bp].is_ascii_digit();
        if !ad && !bd {
            return Ordering::Equal;
        } else if !ad {
            return Ordering::Less;
        } else if !bd {
            return Ordering::Greater;
        } else if a[*ap] < b[*bp] {
            return Ordering::Less;
        } else if a[*ap] > b[*bp] {
            return Ordering::Greater;
        }
        *ap += 1;
        *bp += 1;
    }
}

/// PHP `strnatcasecmp()`.
pub fn strnatcasecmp(a: &str, b: &str) -> Ordering {
    strnatcmp_ex(a, b, true)
}

/// PHP `empty()` on a value.
pub fn empty(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// PHP `(string)` cast.
pub fn s(v: &Value) -> String {
    to_php_string(v)
}

/// PHP `basename( $path, $suffix )`.
pub fn basename(path: &str, suffix: &str) -> String {
    let p = path.trim_end_matches('/');
    let base = p.rsplit('/').next().unwrap_or("");
    if !suffix.is_empty() && base.ends_with(suffix) && base != suffix {
        base[..base.len() - suffix.len()].to_string()
    } else {
        base.to_string()
    }
}

/// PHP `ucfirst()`.
pub fn ucfirst(s: &str) -> String {
    rf_core::util::ucfirst(s)
}

/// `number_format_i18n( $n )` for integers.
pub fn number_format_i18n(ctx: &Ctx, n: i64) -> String {
    rf_l10n::number_format_i18n(ctx, n as f64, 0)
}

// ---------------------------------------------------------------------------------------
// Options / request / user.
// ---------------------------------------------------------------------------------------

/// `get_option( $name )` as a PHP string.
pub fn opt(ctx: &Ctx, name: &str) -> String {
    rf_core::options::get_option_str(ctx, name)
}
/// `get_option( $name )`.
pub fn opt_value(ctx: &Ctx, name: &str) -> Value {
    rf_core::options::get_option(ctx, name)
}
/// `current_user_can( $cap )`.
pub fn can(ctx: &Ctx, cap: &str) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[])
}
/// `current_user_can( $cap, $id )`.
pub fn can_id(ctx: &Ctx, cap: &str, id: u64) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[Value::from(id)])
}
/// `admin_url( $path )`.
pub fn admin_url(ctx: &Ctx, path: &str) -> String {
    rf_core::links::admin_url(ctx, path)
}
/// `self_admin_url( $path )` (single site: `admin_url()`).
pub fn self_admin_url(ctx: &Ctx, path: &str) -> String {
    rf_core::links::admin_url(ctx, path)
}
/// `home_url( $path )`.
pub fn home_url(ctx: &Ctx, path: &str) -> String {
    rf_core::links::home_url(ctx, path)
}
/// `$_REQUEST[ $name ]` as a string (scalar only).
pub fn req(ctx: &Ctx, name: &str) -> Option<String> {
    ctx.req.param(name).map(str::to_string)
}
/// `$_GET[ $name ]` as a string.
pub fn get(ctx: &Ctx, name: &str) -> Option<String> {
    ctx.req.query(name).map(str::to_string)
}
/// `$_POST[ $name ]` as a string.
pub fn post(ctx: &Ctx, name: &str) -> Option<String> {
    ctx.req.form(name).map(str::to_string)
}
/// `isset( $_GET[ $name ] )` (any value type).
pub fn get_isset(ctx: &Ctx, name: &str) -> bool {
    ctx.req.get.get(name).is_some()
}
/// `isset( $_POST[ $name ] )`.
pub fn post_isset(ctx: &Ctx, name: &str) -> bool {
    ctx.req.post.get(name).is_some()
}
/// `isset( $_REQUEST[ $name ] )`.
pub fn req_isset(ctx: &Ctx, name: &str) -> bool {
    ctx.req.param_value(name).is_some()
}
/// `! empty( $_REQUEST[ $name ] )`.
pub fn req_nonempty(ctx: &Ctx, name: &str) -> bool {
    ctx.req.param_value(name).is_some_and(rf_core::php::truthy)
}
/// `$_REQUEST[ $name ]` as a list of strings (`name[]=a&name[]=b` or a scalar).
pub fn req_list(ctx: &Ctx, name: &str) -> Vec<String> {
    match ctx.req.param_value(name) {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(Value::Object(m)) => m.values().map(to_php_string).collect(),
        Some(v) => vec![to_php_string(v)],
        None => Vec::new(),
    }
}
/// `$_REQUEST[ $name ]` as an integer (`(int)`).
pub fn req_int(ctx: &Ctx, name: &str) -> i64 {
    ctx.req.param_value(name).map(rf_core::php::value_intval).unwrap_or(0)
}

/// `get_bloginfo( $show )` (raw filter).
pub fn get_bloginfo(ctx: &Ctx, show: &str) -> String {
    get_bloginfo_filter(ctx, show, "raw")
}

/// `get_bloginfo( $show, $filter )` (rf-core's shared implementation: every `$show` key,
/// `html_lang_attribute` translation, permalink-aware feed links).
pub fn get_bloginfo_filter(ctx: &Ctx, show: &str, filter: &str) -> String {
    rf_core::bloginfo::get_bloginfo(ctx, show, filter)
}

// ---------------------------------------------------------------------------------------
// template helpers: checked() / selected() / disabled() / wp_readonly().
// ---------------------------------------------------------------------------------------

/// `__checked_selected_helper( $helper, $current, $display, $type )` (returns the string).
pub fn checked_selected_helper(helper: &str, current: &str, kind: &str) -> String {
    if helper == current {
        format!(" {kind}='{kind}'")
    } else {
        String::new()
    }
}
/// `checked( $checked, $current = true, false )`.
pub fn checked(checked: &str, current: &str) -> String {
    checked_selected_helper(checked, current, "checked")
}
/// `checked( $bool )` — `checked( true, $bool )` style comparisons with booleans.
pub fn checked_bool(b: bool) -> String {
    if b { " checked='checked'".into() } else { String::new() }
}
/// `selected( $selected, $current = true, false )`.
pub fn selected(sel: &str, current: &str) -> String {
    checked_selected_helper(sel, current, "selected")
}
/// `selected()` with a boolean comparison already made.
pub fn selected_bool(b: bool) -> String {
    if b { " selected='selected'".into() } else { String::new() }
}
/// `disabled( $disabled, $current = true, false )`.
pub fn disabled(d: &str, current: &str) -> String {
    checked_selected_helper(d, current, "disabled")
}
/// `disabled()` with a boolean comparison already made.
pub fn disabled_bool(b: bool) -> String {
    if b { " disabled='disabled'".into() } else { String::new() }
}
/// `wp_readonly()` with a boolean comparison already made.
pub fn readonly_bool(b: bool) -> String {
    if b { " readonly='readonly'".into() } else { String::new() }
}

/// PHP `(string) true` for `checked( 1, get_option( ... ) )`-style comparisons: WordPress
/// casts both sides with `(string)`.
pub fn bstr(b: bool) -> &'static str {
    if b { "1" } else { "" }
}

/// `wp_parse_str()`-like parse of a query string into a JSON object.
pub fn parse_str(qs: &str) -> Value {
    rf_core::http::parse_str(qs)
}

/// `validate_file( $file )` — 0 when valid.
pub fn validate_file(file: &str, allowed: &[&str]) -> i32 {
    if file.is_empty() {
        return 0;
    }
    if file.contains("..") {
        // `../` sequences or a trailing `..`.
        let f = file.replace('\\', "/");
        if f.split('/').any(|p| p == "..") {
            return 1;
        }
    }
    if file.contains("./") {
        return 1;
    }
    if !allowed.is_empty() && !allowed.contains(&file) {
        return 3;
    }
    if file.len() > 1 && file.as_bytes()[1] == b':' {
        return 2;
    }
    0
}

/// `wp_removable_query_args()`.
pub fn wp_removable_query_args(ctx: &Ctx) -> Vec<String> {
    let removable = [
        "activate",
        "activated",
        "admin_email_remind_later",
        "approved",
        "core-major-auto-updates-saved",
        "deactivate",
        "delete_count",
        "deleted",
        "disabled",
        "doing_wp_cron",
        "enabled",
        "error",
        "hotkeys_highlight_first",
        "hotkeys_highlight_last",
        "ids",
        "locked",
        "message",
        "same",
        "saved",
        "settings-updated",
        "skipped",
        "spammed",
        "trashed",
        "unspammed",
        "untrashed",
        "update",
        "updated",
        "wp-post-new-reload",
    ];
    let v = Value::Array(removable.iter().map(|s| Value::from(*s)).collect());
    let v = rf_core::hooks::apply_filters(ctx, "removable_query_args", v, &[]);
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `wp_unique_id( $prefix )` — the shared per-request counter of rf-core.
pub fn wp_unique_id(ctx: &Ctx, prefix: &str) -> String {
    rf_core::util::wp_unique_id(ctx, prefix)
}

/// `wp_is_mobile()` (user agent sniffing).
pub fn wp_is_mobile(ctx: &Ctx) -> bool {
    let ua = ctx.req.user_agent();
    let r = if ua.is_empty() {
        false
    } else { ua.contains("Mobile")
        || ua.contains("Android")
        || ua.contains("Silk/")
        || ua.contains("Kindle")
        || ua.contains("BlackBerry")
        || ua.contains("Opera Mini") || ua.contains("Opera Mobi") };
    rf_core::hooks::apply_filters_bool(ctx, "wp_is_mobile", r, &[])
}

/// `is_multisite()` — RustFolio is single site.
pub fn is_multisite() -> bool {
    false
}

/// `wp_get_current_user()->ID`.
pub fn current_user_id(ctx: &Ctx) -> u64 {
    ctx.current_user_id()
}

/// Bytes → MD5 hex.
pub fn md5(s: &str) -> String {
    rf_core::util::md5_hex(s.as_bytes())
}

/// PHP `base_convert( $hex, 16, 10 )` for short hex strings.
pub fn hex_to_int(hex: &str) -> i64 {
    i64::from_str_radix(hex, 16).unwrap_or(0)
}

/// `wp_json_encode()`.
pub fn wp_json_encode(v: &Value) -> String {
    rf_core::util::wp_json_encode(v)
}

/// PHP `implode()` of string slices.
pub fn implode<S: AsRef<str>>(sep: &str, parts: &[S]) -> String {
    parts.iter().map(|p| p.as_ref()).collect::<Vec<_>>().join(sep)
}

/// `wp_nonce_field( $action, $name, $referer )` honouring a rewritten
/// `$_SERVER['REQUEST_URI']` ([`crate::state::set_request_uri`]) in the referer field
/// (rf-auth's version always reads the real request URI).
pub fn wp_nonce_field(ctx: &Ctx, action: &str, name: &str, referer: bool) -> String {
    let mut out = rf_auth::nonces::wp_nonce_field(ctx, action, name, false);
    if referer {
        let request_url = rf_core::util::remove_query_arg(&["_wp_http_referer"], &crate::state::request_uri(ctx));
        out.push_str(&format!("<input type=\"hidden\" name=\"_wp_http_referer\" value=\"{}\" />", esc_url(ctx, &request_url)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprintf_basic() {
        assert_eq!(sprintf("Comments %s", &["x"]), "Comments x");
        assert_eq!(sprintf("%1$s &lsaquo; %2$s", &["a", "b"]), "a &lsaquo; b");
        assert_eq!(sprintf("%d items", &["12abc"]), "12 items");
        assert_eq!(sprintf("100%%", &[]), "100%");
        assert_eq!(sprintf("%2$s-%1$s", &["a", "b"]), "b-a");
    }

    #[test]
    fn natcmp() {
        assert_eq!(strnatcasecmp("2", "10"), Ordering::Less);
        assert_eq!(strnatcasecmp("25", "26.5432"), Ordering::Less);
        assert_eq!(strnatcasecmp("26.5432", "26"), Ordering::Greater);
        assert_eq!(strnatcasecmp("59", "60"), Ordering::Less);
        assert_eq!(strnatcasecmp("abc", "ABD"), Ordering::Less);
        assert_eq!(strnatcasecmp("a01", "a1"), Ordering::Less);
    }
}
