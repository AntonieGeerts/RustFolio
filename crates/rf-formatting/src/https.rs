//! A port of `wp-includes/https-migration.php` plus the URL checks of
//! `wp-includes/https-detection.php` it needs (`wp_is_using_https()`,
//! `wp_is_home_url_using_https()`, `wp_is_site_url_using_https()`).
//!
//! [`crate::register`] installs the `default-filters.php` hooks:
//! `wp_replace_insecure_home_url` on `the_content`, `the_excerpt` and
//! `widget_text_content` (priority 10), and `wp_update_https_migration_required` on
//! `update_option_home`. (`wp_get_custom_css` → `wp_replace_insecure_home_url` is installed
//! by rf-theme, which owns that filter.)

use crate::text::untrailingslashit;
use crate::url::{UrlComponent, wp_parse_url_component};
use rf_core::hooks::{apply_filters_bool, apply_filters_str};
use rf_core::options::{delete_option, get_option, get_option_str, update_option};
use rf_core::php::truthy;
use rf_core::{Ctx, RfResult, Value, json};

/// `wp_is_home_url_using_https()`.
pub fn wp_is_home_url_using_https(ctx: &Ctx) -> bool {
    wp_parse_url_component(&rf_core::links::home_url(ctx, ""), UrlComponent::Scheme).as_deref()
        == Some("https")
}

/// `wp_is_site_url_using_https()`: the `siteurl` option through the `site_url` filter
/// (not `site_url()`, which adapts the scheme to the current request).
pub fn wp_is_site_url_using_https(ctx: &Ctx) -> bool {
    let site_url = apply_filters_str(
        ctx,
        "site_url",
        get_option_str(ctx, "siteurl"),
        &[json!(""), Value::Null, Value::Null],
    );
    wp_parse_url_component(&site_url, UrlComponent::Scheme).as_deref() == Some("https")
}

/// `wp_is_using_https()`.
pub fn wp_is_using_https(ctx: &Ctx) -> bool {
    wp_is_home_url_using_https(ctx) && wp_is_site_url_using_https(ctx)
}

/// `wp_should_replace_insecure_home_url()` (filter `wp_should_replace_insecure_home_url`).
pub fn wp_should_replace_insecure_home_url(ctx: &Ctx) -> bool {
    let v = wp_is_using_https(ctx)
        && truthy(&get_option(ctx, "https_migration_required"))
        && wp_parse_url_component(&rf_core::links::home_url(ctx, ""), UrlComponent::Host)
            == wp_parse_url_component(&rf_core::links::site_url(ctx, ""), UrlComponent::Host);
    apply_filters_bool(ctx, "wp_should_replace_insecure_home_url", v, &[])
}

/// `wp_replace_insecure_home_url( $content )`: replaces `http://` home URLs (also
/// JSON-escaped ones, `http:\/\/…`) with their `https://` version once the site migrated.
pub fn wp_replace_insecure_home_url(ctx: &Ctx, content: &str) -> String {
    if !wp_should_replace_insecure_home_url(ctx) {
        return content.to_string();
    }
    let https_url = rf_core::links::home_url_scheme(ctx, "", Some("https"));
    let http_url = https_url.replace("https://", "http://");
    let escaped_https_url = https_url.replace('/', "\\/");
    let escaped_http_url = http_url.replace('/', "\\/");
    // str_replace() with arrays: each pair runs on the result of the previous one.
    content
        .replace(&http_url, &https_url)
        .replace(&escaped_http_url, &escaped_https_url)
}

/// `wp_update_urls_to_https()`: switches `home` and `siteurl` to `https://`; reverts and
/// returns `false` when the site does not end up using HTTPS (e.g. `WP_HOME` constants).
pub fn wp_update_urls_to_https(ctx: &Ctx) -> RfResult<bool> {
    let orig_home = get_option(ctx, "home");
    let orig_siteurl = get_option(ctx, "siteurl");
    let home = get_option_str(ctx, "home").replace("http://", "https://");
    let siteurl = get_option_str(ctx, "siteurl").replace("http://", "https://");
    update_option(ctx, "home", json!(home), None)?;
    update_option(ctx, "siteurl", json!(siteurl), None)?;
    if !wp_is_using_https(ctx) {
        // If this did not result in the site recognizing HTTPS as being used, revert the
        // change and return false.
        update_option(ctx, "home", orig_home, None)?;
        update_option(ctx, "siteurl", orig_siteurl, None)?;
        return Ok(false);
    }
    Ok(true)
}

/// `wp_update_https_migration_required( $old_url, $new_url )` (on `update_option_home`):
/// marks the site as needing the HTTP → HTTPS content migration when `home` changed only
/// in its scheme (not on fresh sites), else deletes the flag.
pub fn wp_update_https_migration_required(
    ctx: &Ctx,
    old_url: &Value,
    new_url: &Value,
) -> RfResult<()> {
    if ctx.installing() || ctx.cfg().constant_bool("WP_INSTALLING", false) {
        return Ok(());
    }
    let old = untrailingslashit(&rf_core::php::to_php_string(old_url));
    let new = untrailingslashit(&rf_core::php::to_php_string(new_url)).replace("https://", "http://");
    if old != new {
        delete_option(ctx, "https_migration_required")?;
        return Ok(());
    }
    let required = !truthy(&get_option(ctx, "fresh_site"));
    update_option(ctx, "https_migration_required", Value::Bool(required), None)?;
    Ok(())
}
