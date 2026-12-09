//! Per-request bootstrap — the request half of `wp-settings.php` (the process half, loading
//! the includes and `default-filters.php`, is [`crate::boot`]).
//!
//! ```text
//! wp-settings.php                         RustFolio
//! ---------------------------------------------------------------------------------
//! entry-script define()s, vars.php        request_env()   → ctx.env_mut()
//!                                         glue::sync_request_flags()
//! wp_maintenance()                        wp_maintenance()
//! wp_not_installed()                      wp_not_installed()
//! mu-plugins, do_action muplugins_loaded  (no mu-plugins) muplugins_loaded
//! wp_cookie_constants/wp_ssl_constants    computed lazily by rf-auth (ReqEnv.force_ssl_admin)
//! active plugins: include; plugin_loaded  Plugin::load(); plugin_loaded
//! do_action plugins_loaded                plugins_loaded
//! wp_magic_quotes()                       — (crates read the raw request; unslashed)
//! do_action sanitize_comment_cookies      sanitize_comment_cookies
//! do_action setup_theme                   rf_theme::wp_settings_theme_setup():
//! load_default_textdomain()                 (lazy: rf-l10n ensure_boot on first lookup)
//! theme functions.php                       setup_theme, template globals, functions.php,
//! do_action after_setup_theme               after_setup_theme
//! $wp->init() → wp_get_current_user()     current_user_id(); set_current_user
//! do_action init                          init
//! do_action wp_loaded                     wp_loaded
//! ```
//!
//! `ctx.check_exit()` after every action: a callback that `exit`s (e.g. `wp_redirect(); exit;`
//! on `init`) ends the request exactly like PHP.

use crate::glue;
use rf_core::hooks::{apply_filters, did_action, do_action};
use rf_core::{Ctx, ReqEnv, RfResult, Value};
use serde_json::json;

/// Entry scripts that `define( 'WP_INSTALLING', true )` before loading WordPress.
const INSTALLING_SCRIPTS: &[&str] =
    &["wp-activate.php", "wp-admin/install.php", "wp-admin/setup-config.php", "wp-admin/upgrade.php"];

/// `wp-admin/` scripts that load `wp-load.php` themselves instead of `wp-admin/admin.php`
/// (so `WP_ADMIN` is not defined while WordPress loads).
const ADMIN_NON_ADMIN_SCRIPTS: &[&str] = &[
    "wp-admin/install.php",
    "wp-admin/setup-config.php",
    "wp-admin/upgrade.php",
    "wp-admin/maint/repair.php",
    "wp-admin/load-scripts.php",
    "wp-admin/load-styles.php",
];

/// The request flags WordPress derives from the entry script (its `define()`s before
/// `require wp-load.php`) and `vars.php` (`$pagenow`).
///
/// `script` is the executed PHP file relative to the web root (`index.php` for pretty
/// permalinks, `wp-admin/index.php` for `/wp-admin/`), i.e. `$_SERVER['PHP_SELF']`
/// without the leading slash.
pub fn request_env(ctx: &Ctx, script: &str) -> ReqEnv {
    let script = script.trim_start_matches('/');
    let req = &ctx.req;
    let get = |k: &str| req.query(k).unwrap_or("");
    let request = |k: &str| req.param(k).unwrap_or("");

    let mut env = ReqEnv::default();
    let in_admin_dir = script.starts_with("wp-admin/");
    env.is_admin = in_admin_dir && !ADMIN_NON_ADMIN_SCRIPTS.contains(&script);
    env.is_network_admin = env.is_admin && script.starts_with("wp-admin/network/");
    env.is_user_admin = env.is_admin && script.starts_with("wp-admin/user/");
    env.installing = INSTALLING_SCRIPTS.contains(&script);
    env.setup_config = script == "wp-admin/setup-config.php";
    env.doing_ajax = script == "wp-admin/admin-ajax.php"
        || (script == "wp-admin/async-upload.php" && request("action") == "upload-attachment");
    env.doing_cron = script == "wp-cron.php";
    env.xmlrpc_request = script == "xmlrpc.php";
    env.iframe_request = match script {
        "wp-admin/media-upload.php" => req.query("inline").is_none(),
        "wp-admin/press-this.php" | "wp-admin/customize.php" => true,
        "wp-admin/plugin-install.php" => get("tab") == "plugin-information",
        "wp-admin/network/plugin-install.php" => get("tab") == "plugin-information",
        "wp-admin/network/theme-install.php" => get("tab") == "theme-information",
        "wp-admin/update.php" | "wp-admin/network/update.php" => {
            matches!(get("action"), "update-selected" | "activate-plugin" | "update-selected-themes")
        }
        _ => false,
    };
    // REST_REQUEST is defined by rest_api_loaded() on `parse_request`, not while loading;
    // the REST handler (rf-rest) sets it through glue::set_rest_request().
    env.rest_request = false;
    env.pagenow = pagenow(&env, script);
    env
}

/// `vars.php`: `$pagenow` from `$_SERVER['PHP_SELF']`.
pub fn pagenow(env: &ReqEnv, script: &str) -> String {
    let php_self = format!("/{}", script.trim_start_matches('/'));
    if env.is_admin {
        let lower = php_self.to_ascii_lowercase();
        let marker = if env.is_network_admin {
            "/wp-admin/network"
        } else if env.is_user_admin {
            "/wp-admin/user"
        } else {
            "/wp-admin"
        };
        let rest = match lower.find(marker) {
            Some(i) => &php_self[i + marker.len()..],
            None => "",
        };
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        let mut p = rest.trim_matches('/').to_string();
        if let Some(q) = p.find('?') {
            p.truncate(q);
        }
        if p.is_empty() || p == "index" || p == "index.php" {
            return "index.php".into();
        }
        let first = p.split('/').next().unwrap_or("").to_ascii_lowercase();
        if first.ends_with(".php") {
            first
        } else {
            format!("{first}.php")
        }
    } else {
        // #([^/]+\.php)([?/].*?)?$#i
        let last_php = php_self
            .split('/')
            .rfind(|seg| seg.len() > 4 && seg.to_ascii_lowercase().ends_with(".php"));
        match last_php {
            Some(seg) => seg.to_ascii_lowercase(),
            None => "index.php".into(),
        }
    }
}

/// The per-request part of `wp-settings.php` for `script` (see the module docs).
pub fn bootstrap(ctx: &Ctx, script: &str) -> RfResult<()> {
    let env = request_env(ctx, script);
    let installing = env.installing;
    *ctx.env_mut() = env;
    glue::sync_request_flags(ctx);
    if installing {
        glue::install_schema_translator(ctx);
    }

    wp_maintenance(ctx)?;
    wp_not_installed(ctx)?;

    // Must-use plugins are PHP files: none can run. The action still fires.
    action(ctx, "muplugins_loaded", &[])?;

    // wp_recovery_mode()->initialize() (single site, fatal error handler enabled): only its
    // cron event matters without PHP fatals to recover from.
    if !ctx.cfg().constant_bool("WP_DISABLE_FATAL_ERROR_HANDLER", false) {
        schedule_if_missing(ctx, "recovery_mode_clean_expired_keys", "daily");
    }

    // wp_get_active_and_valid_plugins(): Rust plugins listed in `active_plugins`.
    if !ctx.app.plugins.is_empty() && !installing {
        let plugins = ctx.app.plugins.clone();
        let dir = ctx.cfg().plugins_dir();
        for p in plugins.iter() {
            if rf_core::plugin::is_plugin_active(ctx, p.file()) {
                p.load(ctx);
                ctx.check_exit()?;
                let path = dir.join(p.file()).to_string_lossy().into_owned();
                action(ctx, "plugin_loaded", &[json!(path)])?;
            }
        }
    }
    action(ctx, "plugins_loaded", &[])?;
    action(ctx, "sanitize_comment_cookies", &[])?;
    // setup_theme, the template globals, the active theme's functions.php,
    // after_setup_theme (rf-theme; also syncs rf-themejson's theme environment).
    rf_theme::wp_settings_theme_setup(ctx);
    ctx.check_exit()?;

    // $wp->init(): wp_get_current_user() → _wp_get_current_user() → wp_set_current_user()
    // fires `set_current_user` the first time the user is determined. rf-core's
    // current_user_id() determines lazily without firing it, so fire it here when nothing
    // did yet (a plugin may already have called wp_set_current_user()).
    ctx.current_user_id();
    if did_action(ctx, "set_current_user") == 0 {
        action(ctx, "set_current_user", &[])?;
    }

    action(ctx, "init", &[])?;
    action(ctx, "wp_loaded", &[])?;
    Ok(())
}

/// `if ( ! wp_next_scheduled( $hook ) && ! wp_installing() ) wp_schedule_event( time(),
/// $recurrence, $hook );` — the recurring core events WordPress (re)schedules on page loads.
pub fn schedule_if_missing(ctx: &Ctx, hook: &str, recurrence: &str) {
    if ctx.installing() {
        return;
    }
    let none = json!([]);
    if matches!(rf_core::cron::wp_next_scheduled(ctx, hook, &none), Ok(None)) {
        let _ = rf_core::cron::wp_schedule_event(ctx, &json!(ctx.time()), recurrence, hook, &none, false);
    }
}

fn action(ctx: &Ctx, tag: &str, args: &[Value]) -> RfResult<()> {
    do_action(ctx, tag, args);
    ctx.check_exit()
}

/// `wp_is_maintenance_mode()`: `ABSPATH/.maintenance` with `$upgrading` less than ten
/// minutes old (and the `enable_maintenance_mode` filter).
pub fn wp_is_maintenance_mode(ctx: &Ctx) -> bool {
    if ctx.installing() {
        return false;
    }
    let path = ctx.cfg().web_root.join(".maintenance");
    let Ok(src) = std::fs::read_to_string(&path) else {
        return false;
    };
    // `<?php $upgrading = 1700000000; ?>`; anything we cannot evaluate counts as unset
    // (null → `time() - null >= 600` → not in maintenance).
    let upgrading = src.find("$upgrading").and_then(|i| {
        let rest = src[i + "$upgrading".len()..].trim_start().strip_prefix('=')?.trim_start();
        let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        n.parse::<i64>().ok()
    });
    let Some(upgrading) = upgrading else {
        return false;
    };
    if ctx.time() - upgrading >= 600 {
        return false;
    }
    // Scraping for fatal errors (wp_scrape_key/wp_scrape_nonce).
    if let (Some(key), Some(nonce)) = (ctx.req.param("wp_scrape_key"), ctx.req.param("wp_scrape_nonce")) {
        let nonce_ok = nonce.trim().parse::<i64>().ok() == Some(upgrading);
        if nonce_ok && rf_core::util::md5_hex(upgrading.to_string().as_bytes()) == key {
            return false;
        }
    }
    rf_core::php::truthy(&apply_filters(ctx, "enable_maintenance_mode", json!(true), &[json!(upgrading)]))
}

/// `wp_maintenance()`: 503 "Briefly unavailable for scheduled maintenance".
pub fn wp_maintenance(ctx: &Ctx) -> RfResult<()> {
    if !wp_is_maintenance_mode(ctx) {
        return Ok(());
    }
    // WP_CONTENT_DIR/maintenance.php is a PHP drop-in: cannot run; WordPress' default page.
    ctx.header("Retry-After", "600");
    let msg = rf_l10n::__(ctx, "Briefly unavailable for scheduled maintenance. Check back in a minute.", "default");
    let title = rf_l10n::__(ctx, "Maintenance", "default");
    Err(rf_auth::wp_die(ctx, msg, &title, rf_auth::die::DieArgs::status(503)))
}

/// `wp_not_installed()`: redirect to `wp-admin/install.php` when the blog is not installed.
pub fn wp_not_installed(ctx: &Ctx) -> RfResult<()> {
    if ctx.installing() || rf_schema::is_blog_installed(ctx)? {
        return Ok(());
    }
    rf_auth::redirect::nocache_headers(ctx);
    let scheme = if ctx.req.https { "https" } else { "http" };
    let base = format!("{scheme}://{}{}", ctx.req.host, guess_url_dir(&ctx.req.path));
    let link = format!("{}/wp-admin/install.php", rf_schema::install::wp_guess_url(ctx, &base));
    rf_auth::redirect::wp_redirect(ctx, &link, 302)?;
    ctx.exit(None);
    ctx.check_exit()
}

/// `wp_guess_url()`'s directory part for a request path: everything before `/wp-admin/`,
/// `/wp-login.php` or the last path segment.
fn guess_url_dir(path: &str) -> String {
    let path = path.split('?').next().unwrap_or("");
    if let Some(i) = path.find("/wp-admin/") {
        return path[..i].to_string();
    }
    if let Some(i) = path.find("/wp-login.php") {
        return path[..i].to_string();
    }
    match path.rfind('/') {
        Some(i) => path[..i].to_string(),
        None => String::new(),
    }
}

/// `define( 'REST_REQUEST', true )` (rest_api_loaded()): set the flag and resync the crates.
pub fn set_rest_request(ctx: &Ctx) {
    ctx.env_mut().rest_request = true;
    glue::sync_request_flags(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_admin(net: bool, user: bool) -> ReqEnv {
        ReqEnv { is_admin: true, is_network_admin: net, is_user_admin: user, ..Default::default() }
    }

    #[test]
    fn pagenow_like_vars_php() {
        let front = ReqEnv::default();
        assert_eq!(pagenow(&front, "index.php"), "index.php");
        assert_eq!(pagenow(&front, "wp-login.php"), "wp-login.php");
        assert_eq!(pagenow(&front, "WP-Login.PHP"), "wp-login.php");
        assert_eq!(pagenow(&front, "xmlrpc.php"), "xmlrpc.php");
        let a = env_admin(false, false);
        assert_eq!(pagenow(&a, "wp-admin/index.php"), "index.php");
        assert_eq!(pagenow(&a, "wp-admin/edit.php"), "edit.php");
        assert_eq!(pagenow(&a, "wp-admin/Options-General.php"), "options-general.php");
        assert_eq!(pagenow(&env_admin(true, false), "wp-admin/network/sites.php"), "sites.php");
        assert_eq!(pagenow(&env_admin(true, false), "wp-admin/network/index.php"), "index.php");
        assert_eq!(pagenow(&env_admin(false, true), "wp-admin/user/profile.php"), "profile.php");
    }

    #[test]
    fn guess_url_dir_strips_script() {
        assert_eq!(guess_url_dir("/wp-admin/edit.php"), "");
        assert_eq!(guess_url_dir("/blog/wp-admin/"), "/blog");
        assert_eq!(guess_url_dir("/blog/index.php"), "/blog");
        assert_eq!(guess_url_dir("/"), "");
    }
}
