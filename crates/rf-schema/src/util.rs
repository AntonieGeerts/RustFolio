//! Small helpers shared by the install/upgrade code: PHP `version_compare()`,
//! `$wpdb->db_version()`, `current_time()`, cache flushing, direct option access.

use rf_core::{Ctx, Value};
use std::cmp::Ordering;

/// `$wpdb->db_server_info()` — the raw server version string (`SELECT VERSION()`),
/// e.g. `8.0.46-0ubuntu0.24.04.5`. Empty on error.
pub fn db_server_info(ctx: &Ctx) -> String {
    ctx.db().db_version().unwrap_or_default()
}

/// `$wpdb->db_version()` — `preg_replace( '/[^0-9.].*/', '', $server_info )`.
pub fn db_version(server_info: &str) -> String {
    let end = server_info
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(server_info.len());
    server_info[..end].to_string()
}

fn canon_version(v: &str) -> Vec<String> {
    // php_canonicalize_version(): insert '.' between digit/non-digit transitions and turn
    // '-', '_', '+' into '.'.
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in v.chars() {
        let c2 = if matches!(c, '-' | '_' | '+') { '.' } else { c };
        if let Some(p) = prev {
            let sep = (p.is_ascii_digit() && !c2.is_ascii_digit() && c2 != '.')
                || (!p.is_ascii_digit() && p != '.' && c2.is_ascii_digit());
            if sep {
                out.push('.');
            }
        }
        out.push(c2);
        prev = Some(c2);
    }
    out.split('.')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn special_order(s: &str) -> i32 {
    let l = s.to_ascii_lowercase();
    let forms: [(&str, i32); 9] = [
        ("dev", 0),
        ("alpha", 1),
        ("a", 1),
        ("beta", 2),
        ("b", 2),
        ("rc", 3),
        ("c", 3),
        ("#", 4),
        ("pl", 5),
    ];
    for (f, o) in forms {
        if l.starts_with(f) {
            return o;
        }
    }
    -6
}

/// PHP `version_compare( $a, $b )` → -1, 0 or 1.
pub fn version_compare(a: &str, b: &str) -> i32 {
    let pa = canon_version(a);
    let pb = canon_version(b);
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let (x, y) = (pa.get(i), pb.get(i));
        let ord = match (x, y) {
            (Some(x), Some(y)) => {
                let xd = x.chars().all(|c| c.is_ascii_digit());
                let yd = y.chars().all(|c| c.is_ascii_digit());
                match (xd, yd) {
                    (true, true) => {
                        let xi: u128 = x.parse().unwrap_or(0);
                        let yi: u128 = y.parse().unwrap_or(0);
                        xi.cmp(&yi)
                    }
                    (false, false) => special_order(x).cmp(&special_order(y)),
                    (true, false) => special_order("#").cmp(&special_order(y)),
                    (false, true) => special_order(x).cmp(&special_order("#")),
                }
            }
            (Some(x), None) => {
                if x.chars().all(|c| c.is_ascii_digit()) {
                    Ordering::Greater
                } else {
                    special_order(x).cmp(&special_order("#"))
                }
            }
            (None, Some(y)) => {
                if y.chars().all(|c| c.is_ascii_digit()) {
                    Ordering::Less
                } else {
                    special_order("#").cmp(&special_order(y))
                }
            }
            (None, None) => Ordering::Equal,
        };
        match ord {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal => {}
        }
    }
    0
}

/// `wp_cache_flush()` for this request's object cache. Also forgets the cached
/// `is_blog_installed` flag (it lives in the object cache in WordPress).
pub fn wp_cache_flush(ctx: &Ctx) {
    ctx.cache.borrow_mut().flush();
}

/// Drop the cached `alloptions` so the next option read reloads it from the database
/// (needed after options are written with raw SQL).
pub fn reset_alloptions_cache(ctx: &Ctx) {
    ctx.cache.borrow_mut().delete("alloptions", "options");
}

/// `__get_option( $setting )` — install/upgrade-time option read straight from the
/// database (no filters, no cache). `home` falls back to `siteurl`; `siteurl`, `home`,
/// `category_base` and `tag_base` are untrailingslashed; values are unserialized.
pub fn get_option_raw(ctx: &Ctx, setting: &str) -> Value {
    if setting == "home"
        && let Some(h) = ctx.cfg().constant("WP_HOME")
    {
        return Value::String(rf_core::util::untrailingslashit(h));
    }
    if setting == "siteurl"
        && let Some(s) = ctx.cfg().constant("WP_SITEURL")
    {
        return Value::String(rf_core::util::untrailingslashit(s));
    }
    let sql = format!(
        "SELECT option_value FROM {} WHERE option_name = ?",
        ctx.db().options()
    );
    let option = ctx.db().get_var(&sql, (setting,)).ok().flatten();
    if setting == "home" && option.as_deref().is_none_or(|v| v.is_empty() || v == "0") {
        return get_option_raw(ctx, "siteurl");
    }
    let Some(option) = option else {
        return Value::Null;
    };
    if matches!(setting, "siteurl" | "home" | "category_base" | "tag_base") {
        return Value::String(rf_core::util::untrailingslashit(&option));
    }
    rf_core::php::maybe_unserialize(&option)
}

/// `current_time( 'mysql', $gmt )` — `Y-m-d H:i:s` in UTC (`gmt = true`) or in the site's
/// timezone. Delegates to rf-l10n, the single owner of `wp_timezone()` / `current_time()`.
pub fn current_time_mysql(ctx: &Ctx, gmt: bool) -> String {
    rf_l10n::date::current_time_mysql(ctx, gmt)
}

/// `update_option( $option, $value, $autoload )` for the install/upgrade routines.
///
/// rf-core's `update_option()` is a faithful option.php port: it runs `sanitize_option()`
/// (through the registered [`rf_core::options::OptionSanitizer`]) and skips the write when
/// the value is unchanged — even when the option does not exist yet (e.g.
/// `update_option( 'WPLANG', false )` is a no-op). When no sanitizer is registered (rf-core
/// then only applies the `sanitize_option_{$option}` filter), this crate's
/// [`crate::sanitize::sanitize_option_fallback`] runs first, so values are sanitized exactly
/// once either way.
pub fn update_option_wp(
    ctx: &Ctx,
    name: &str,
    value: Value,
    autoload: Option<bool>,
) -> rf_core::RfResult<bool> {
    let value = if ctx.reg::<rf_core::options::OptionSanitizer>().is_some() {
        value
    } else {
        crate::sanitize::sanitize_option_fallback(ctx, name, value)
    };
    rf_core::options::update_option(ctx, name, value, autoload)
}

/// `delete_transient( $transient )` as it behaves while WordPress installs or upgrades
/// (`wp-admin/install.php` and `wp-admin/upgrade.php` define `WP_INSTALLING`, so
/// `wp_installing()` is true): fires `delete_transient_{$transient}` and only removes the
/// object-cache entry — the `_transient_*` rows stay in the options table. Fires
/// `deleted_transient` when a cache entry was removed.
pub fn delete_transient_installing(ctx: &Ctx, transient: &str) -> bool {
    rf_core::hooks::do_action(
        ctx,
        &format!("delete_transient_{transient}"),
        &[rf_core::json!(transient)],
    );
    let removed = ctx.cache.borrow_mut().delete(transient, "transient");
    if removed {
        rf_core::hooks::do_action(ctx, "deleted_transient", &[rf_core::json!(transient)]);
    }
    removed
}

/// The HTML page of WordPress' `_default_wp_die_handler()` (captured from PHP).
const DIE_PAGE: &str = include_str!("die_page.html");

/// `is_rtl()` as the die page needs it: the `rf_is_rtl` integration filter (the binary
/// wires it to rf-l10n's `is_rtl()`) when present, else `WP_Locale`'s rule
/// (`'rtl' === _x( 'ltr', 'text direction' )`) through this crate's translator.
pub fn is_rtl(ctx: &Ctx) -> bool {
    if rf_core::hooks::has_filter(ctx, "rf_is_rtl") {
        return rf_core::hooks::apply_filters_bool(ctx, "rf_is_rtl", false, &[]);
    }
    crate::l10n::_x(ctx, "ltr", "text direction") == "rtl"
}

/// Renders [`DIE_PAGE`] (`_default_wp_die_handler()`) with the given `<html>` attributes
/// and robots line, plus the nocache headers.
fn die_page(
    ctx: &Ctx,
    message: &str,
    title: &str,
    status: u16,
    html_attrs: &str,
    robots: &str,
    rtl: bool,
) -> rf_core::Response {
    let title = if title.is_empty() {
        crate::l10n::__(ctx, "WordPress &rsaquo; Error")
    } else {
        title.to_string()
    };
    let mut body = DIE_PAGE
        .replace("@@LANG@@", html_attrs)
        .replace("@@ROBOTS@@", robots)
        .replace("@@TITLE@@", &title)
        .replace("@@MESSAGE@@", message);
    if rtl {
        body = body.replacen(
            "\n\t\t\t</style>",
            "\n\t\tbody { font-family: Tahoma, Arial; }\t</style>",
            1,
        );
    }
    let mut r = rf_core::Response::html(body).with_status(status);
    r.remove_header("Last-Modified");
    r.set_header("Expires", "Wed, 11 Jan 1984 05:00:00 GMT");
    r.set_header(
        "Cache-Control",
        "no-cache, must-revalidate, max-age=0, no-store, private",
    );
    r
}

/// `wp_die( $message, $title )` as rf-schema needs it (rf-auth owns the full `wp_die()`)
/// in a fully loaded WordPress: the default handler's HTML page (`lang` from the locale, the
/// `wp_robots` no-robots meta tag), status `status`, `Content-Type: text/html;
/// charset=UTF-8` and `nocache_headers()`. An empty title becomes `WordPress &rsaquo; Error`.
pub fn wp_die_response(ctx: &Ctx, message: &str, title: &str, status: u16) -> rf_core::Response {
    let public = ctx.app.has_db()
        && ctx
            .db()
            .get_var(
                &format!(
                    "SELECT option_value FROM {} WHERE option_name = 'blog_public'",
                    ctx.db().options()
                ),
                (),
            )
            .ok()
            .flatten()
            .is_some_and(|v| !v.is_empty() && v != "0");
    let robots = if public {
        "max-image-preview:large, noindex, follow"
    } else {
        "noindex, nofollow"
    };
    let rtl = is_rtl(ctx);
    let lang = crate::sanitize::get_locale(ctx).replace('_', "-");
    let attrs = if rtl {
        format!("dir=\"rtl\" lang=\"{lang}\"")
    } else {
        format!("lang=\"{lang}\"")
    };
    die_page(
        ctx,
        message,
        title,
        status,
        &attrs,
        &format!("<meta name='robots' content='{robots}' />\n"),
        rtl,
    )
}

/// `wp_die( $message, $title )` raised while wp-settings.php is still loading (`dead_db()`
/// from `wp_not_installed()` → `is_blog_installed()`): general-template.php and
/// robots-template.php are not loaded yet, so `_default_wp_die_handler()` prints a bare
/// `dir='ltr'` / `dir='rtl'` attribute instead of `language_attributes()` and no robots meta
/// tag. Otherwise like [`wp_die_response`].
pub fn wp_die_response_early(
    ctx: &Ctx,
    message: &str,
    title: &str,
    status: u16,
) -> rf_core::Response {
    let rtl = is_rtl(ctx);
    let attrs = if rtl { "dir='rtl'" } else { "dir='ltr'" };
    die_page(ctx, message, title, status, attrs, "", rtl)
}

/// `esc_sql()` / `$wpdb->_real_escape()` for a string literal body (backslashes, quotes,
/// NUL, CR, LF and Ctrl-Z escaped like `mysqli_real_escape_string()`).
pub fn esc_sql(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            '"' => o.push_str("\\\""),
            '\0' => o.push_str("\\0"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\x1a' => o.push_str("\\Z"),
            _ => o.push(c),
        }
    }
    o
}

/// PHP `wp_slash()` for a string (`addslashes()`).
pub fn wp_slash(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' | '"' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            '\0' => o.push_str("\\0"),
            _ => o.push(c),
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_like_php() {
        assert_eq!(version_compare("8.0.46", "8.0.17"), 1);
        assert_eq!(version_compare("8.0.17", "8.0.17"), 0);
        assert_eq!(version_compare("5.5", "5.5.5"), -1);
        assert_eq!(version_compare("10.4.1", "5.5.5"), 1);
        assert_eq!(version_compare("1.0RC1", "1.0"), -1);
        assert_eq!(version_compare("1.0", "1.0pl1"), -1);
        assert_eq!(version_compare("1.0-dev", "1.0alpha"), -1);
    }

    #[test]
    fn db_version_strips_suffix() {
        assert_eq!(db_version("8.0.46-0ubuntu0.24.04.5"), "8.0.46");
        assert_eq!(db_version("5.5.5-10.11.6-MariaDB-0+deb12u1"), "5.5.5");
    }

    #[test]
    fn slashing() {
        assert_eq!(wp_slash(r#"a'b"c\d"#), r#"a\'b\"c\\d"#);
    }
}
