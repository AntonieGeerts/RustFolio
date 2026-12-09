//! The "no config" mode: what a RustFolio server does while there is no `wp-config.php`.
//!
//! WordPress handles this in `wp-load.php`: every request without a configuration file is
//! redirected to `wp-admin/setup-config.php` (or, when the request URI already mentions
//! `setup-config`, answered with the "There doesn't seem to be a wp-config.php file" error
//! page). setup-config.php itself runs without a database.
//!
//! RustFolio reads its database settings from `wp-config.php` at boot, so the server must
//! boot differently when the file is missing:
//!
//! 1. At startup, `rf_install::config::locate_wp_config(&web_root)` → `None`: build the App
//!    with [`no_config_builder`] (no database), run the usual crate registrations
//!    (`register_all`; they work without a database) plus [`crate::register`], keep
//!    `let signal = rf_install::config::reload_signal(&mut b)` and `build()`.
//! 2. Serve static files as usual; send every dynamic request to [`handle`] instead of the
//!    normal dispatch/bootstrap (which would need the database).
//! 3. setup-config.php raises `signal` after writing `wp-config.php` (and whenever it finds
//!    one). Before dispatching each request, the server checks `signal.take()`; when set,
//!    it re-runs its normal boot (`Config::load()` + `Db::connect()` + `register_all`) and
//!    atomically swaps the App (e.g. `RwLock<Arc<App>>` / `ArcSwap`). If the new boot
//!    fails (e.g. the database became unreachable), keep the no-config App and log.
//!    Requests already running keep their `Arc<App>`.

use crate::common::{__, sprintf};
use crate::config::request_reload;
use rf_core::{AppBuilder, Config, Ctx, Response, RfResult};
use std::path::PathBuf;

/// An [`AppBuilder`] for the no-config mode: no database, the given web root, no constants.
/// `RUSTFOLIO_LISTEN` is honoured like [`Config::load`].
pub fn no_config_builder(web_root: PathBuf) -> AppBuilder {
    let cfg = Config::parse_wp_config("", web_root);
    AppBuilder::new(cfg, None)
}

/// The script a request runs (`$_SERVER['PHP_SELF']` relative to the web root):
/// `wp-admin/setup-config.php`, `wp-login.php`, … and `index.php` for every other URL.
pub fn script_for_request(ctx: &Ctx) -> String {
    let path = percent_encoding::percent_decode_str(&ctx.req.path)
        .decode_utf8_lossy()
        .into_owned();
    rf_core::routes::script_for_path(&path).unwrap_or_else(|| "index.php".to_string())
}

/// Handle a dynamic request in no-config mode.
///
/// * `wp-admin/setup-config.php` → [`crate::setup_config::handle`].
/// * Anything else → the `wp-load.php` behaviour: a `302` to `<guessed URL>/wp-admin/setup-config.php`,
///   or the "There doesn't seem to be a wp-config.php file" error page when the request URI
///   contains `setup-config`.
///
/// When a configuration file has appeared meanwhile (written by hand, or by a concurrent
/// request), the reload signal is raised and the request is redirected to itself so it is
/// served by the reloaded App.
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    let script = script_for_request(ctx);
    if script == crate::setup_config::SCRIPT {
        return crate::setup_config::handle(ctx);
    }
    if crate::config::locate_wp_config(&ctx.cfg().web_root).is_some() || configured_path_exists(ctx)
    {
        request_reload(ctx);
        let mut r = Response::new(302);
        r.set_header("Location", &ctx.req.request_uri());
        return Ok(r);
    }
    wp_load_without_config(ctx, &script)
}

fn configured_path_exists(ctx: &Ctx) -> bool {
    ctx.reg::<crate::InstallSettings>()
        .and_then(|s| s.config_path.as_ref())
        .is_some_and(|p| p.exists())
}

/// wp-load.php when no `wp-config.php` exists.
pub fn wp_load_without_config(ctx: &Ctx, script: &str) -> RfResult<Response> {
    {
        let mut env = ctx.env_mut();
        env.pagenow = script
            .rsplit('/')
            .next()
            .unwrap_or("index.php")
            .to_ascii_lowercase();
    }
    crate::common::sync_request_flags(ctx);
    crate::common::install_language_attributes_base(ctx);
    let path = format!(
        "{}/wp-admin/setup-config.php",
        crate::common::wp_guess_url(ctx, script)
    );
    if !ctx.req.request_uri().contains("setup-config") {
        // header( 'Location: ' . $path ); exit; — PHP's default 302, no X-Redirect-By.
        let mut r = Response::new(302);
        r.set_header("Location", &path);
        r.set_header("Content-Type", "text/html; charset=UTF-8");
        return Ok(r);
    }
    let code = "<code>wp-config.php</code>";
    let mut die = format!(
        "<p>{}</p>",
        sprintf(
            &__(
                ctx,
                "There doesn't seem to be a %s file. It is needed before the installation can continue."
            ),
            &[code]
        )
    );
    die.push_str(&format!(
        "<p>{}</p>",
        sprintf(
            &__(
                ctx,
                "Need more help? <a href=\"%1$s\">Read the support article on %2$s</a>."
            ),
            &[
                &__(
                    ctx,
                    "https://developer.wordpress.org/advanced-administration/wordpress/wp-config/"
                ),
                code
            ],
        )
    ));
    die.push_str(&format!(
        "<p>{}</p>",
        sprintf(
            &__(ctx, "You can create a %s file through a web interface, but this doesn't work for all server setups. The safest way is to manually create the file."),
            &[code]
        )
    ));
    die.push_str(&format!(
        "<p><a href=\"{path}\" class=\"button button-large\">{}</a></p>",
        __(ctx, "Create a Configuration File")
    ));
    // wp-load.php dies before wp-settings.php.
    Err(crate::common::early_wp_die(
        ctx,
        die,
        &__(ctx, "WordPress &rsaquo; Error"),
        Default::default(),
    ))
}
