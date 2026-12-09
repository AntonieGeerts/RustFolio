//! Shared helpers: re-exports of rf-admin's admin helpers plus small local ones.

pub use rf_admin::bootstrap::{admin_bootstrap, check_admin_referer, die, die_cheatin, die_status, finish, redirect_exit, safe_redirect_exit};
pub use rf_admin::header::{admin_footer, admin_header};
pub use rf_admin::util::*;
use rf_core::{Ctx, Value};

/// `echo`.
pub fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `printf( $fmt, ...$args )`.
pub fn printf(ctx: &Ctx, fmt: &str, args: &[&str]) {
    ctx.echo(&sprintf(fmt, args));
}

/// `wp_get_wp_version()`.
pub fn wp_version() -> &'static str {
    rf_core::WP_VERSION
}

/// `is_blog_admin()` — always true for the single-site wp-admin screens served here.
pub fn is_blog_admin(ctx: &Ctx) -> bool {
    ctx.is_admin()
}

/// `wp_redirect( $url, $status ); exit;`.
pub fn redirect_status_exit(ctx: &Ctx, url: &str, status: u16) -> rf_core::RfError {
    match rf_auth::redirect::wp_redirect(ctx, url, status) {
        Ok(_) => rf_auth::redirect::exit(),
        Err(e) => e,
    }
}

/// PHP `(string)` of a JSON value.
pub fn vs(v: &Value) -> String {
    rf_core::php::to_php_string(v)
}

/// `wp_nonce_url( $url, $action )`.
pub fn wp_nonce_url(ctx: &Ctx, url: &str, action: &str) -> String {
    rf_auth::nonces::wp_nonce_url(ctx, url, action, "_wpnonce")
}

/// `wp_create_nonce( $action )`.
pub fn create_nonce(ctx: &Ctx, action: &str) -> String {
    rf_auth::nonces::wp_create_nonce(ctx, action)
}

/// `size_format( $bytes, $decimals )`.
pub fn size_format(ctx: &Ctx, bytes: f64, decimals: u32) -> Option<String> {
    rf_l10n::number::size_format(ctx, bytes, decimals)
}

/// `number_format_i18n( $n, $decimals )`.
pub fn number_format_f(ctx: &Ctx, n: f64, decimals: u32) -> String {
    rf_l10n::number::number_format_i18n(ctx, n, decimals)
}

/// `validate_file( $file, $allowed_files )`: 0 when valid, 1 for `../` traversal, 3 when
/// not in `$allowed_files`, 2 for a Windows drive path. (Shadows rf-admin's simplified
/// `validate_file`, which differs from PHP for e.g. `./x` or a trailing `..`.)
pub fn validate_file(file: &str, allowed: &[String]) -> i32 {
    if file.is_empty() {
        return 0;
    }
    let file = rf_theme::util::wp_normalize_path(file);
    if file == "../" {
        return 1;
    }
    if file.matches("../").count() > 1 {
        return 1;
    }
    if file.contains("../") && !file.ends_with("../") {
        return 1;
    }
    if !allowed.is_empty() && !allowed.iter().any(|a| rf_theme::util::wp_normalize_path(a) == file) {
        return 3;
    }
    if file.as_bytes().get(1) == Some(&b':') {
        return 2;
    }
    0
}
