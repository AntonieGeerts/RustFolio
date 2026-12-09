//! Request dispatch: the equivalent of the web server picking a PHP entry point
//! (index.php, wp-login.php, wp-admin/*.php, xmlrpc.php, wp-cron.php, ...) and PHP running
//! it: `wp-settings.php` ([`crate::bootstrap`]) first, then the script body (the handler a
//! crate registered in [`Routes`]), then the response assembled from what the request
//! echoed, the headers/cookies it set and how it ended (`return`, `exit`, `wp_die()`).
//!
//! Routing (Apache + WordPress' `.htaccess` semantics):
//! * `/wp-admin`, `/wp-admin/network`, `/wp-admin/user` → 301 to the directory URL (mod_dir).
//! * `*.php` with a registered handler → that handler.
//! * `/script.php/extra/path` (PATH_INFO, e.g. `wp-trackback.php/123`,
//!   `index.php/2024/01/post/`) → `script.php`.
//! * `index.php` and every non-file URL → the front controller ([`crate::front`]).
//! * A *missing* file (`.php` or static) → the front controller (nginx `try_files`,
//!   `.htaccess` `RewriteCond !-f`).
//! * A `.php` file that exists in the web root, has no handler and is a WordPress include
//!   (or a directory's "Silence is golden" `index.php`) → what PHP answers when it is run
//!   directly: an empty 200 or 500 ([`php_direct_status`]).
//! * Any other `.php` file that exists in the web root but has no handler → 404 (not ported).
//!
//! [`dispatch`] fires `shutdown` after the response is assembled (`_wp_cron` spawns
//! WP-Cron there); [`handle`] + [`respond`] (used by tests) do not.

use crate::bootstrap;
use rf_core::routes::{Handler, Routes, script_for_path};
use rf_core::{App, Ctx, Request, Response, RfError, RfResult};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

/// What answers a request.
pub enum Target {
    /// A registered entry script (or the front controller).
    Handler(Handler),
    /// `index.php` while no front controller is registered.
    Placeholder,
    /// Unknown `.php` script.
    NotFound,
    /// A missing `.php` file: WordPress' `.htaccess` rules (pretty permalinks) rewrite it to
    /// the front controller; with plain permalinks there are no rules and the server
    /// answers 404 (what the reference install does too).
    Missing(Handler),
    /// A PHP file that is not an entry script (include, class, template, a directory's
    /// "Silence is golden" `index.php`) requested directly: the status PHP answers with and an
    /// empty body (see [`php_direct_status`]).
    Direct(u16),
}

/// `data/php-direct.txt`: what PHP WordPress 7.1.5 answers for a direct request to each of
/// its non-entry PHP files (200 with nothing printed, or 500 for a fatal error with
/// `display_errors` off). Only consulted for files that exist in the web root and have no
/// registered handler.
pub fn php_direct_status(script: &str) -> Option<u16> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static TABLE: OnceLock<HashMap<&'static str, u16>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            include_str!("../data/php-direct.txt")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| {
                    let (status, path) = l.split_once(' ')?;
                    Some((path, status.parse().ok()?))
                })
                .collect()
        })
        .get(script)
        .copied()
}

/// Scripts of [`Target::Direct`] that load WordPress (`wp-settings.php`) when run directly.
const DIRECT_LOADS_WORDPRESS: &[&str] = &["wp-load.php", "wp-config.php"];

/// Resolve a request to `(PHP_SELF script relative to the web root, target)`.
pub fn resolve(app: &App, req: &Request) -> (String, Target) {
    let path = decoded_path(&req.path);
    let routes = app.get::<Routes>();
    let front = || match routes.and_then(|r| r.get("index.php")) {
        Some(h) => ("index.php".to_string(), Target::Handler(h.clone())),
        None => ("index.php".to_string(), Target::Placeholder),
    };
    let Some(script) = script_for_path(&path).or_else(|| path_info_script(app, &path)) else {
        // A missing static file (`/robots.txt`, `/favicon.ico`, `/x.css`): WordPress' front
        // controller serves it (virtual robots.txt / favicon.ico, theme 404).
        // A directory with an index.php (Apache DirectoryIndex): `wp-content/` …
        if path.ends_with('/') {
            let index = format!("{}index.php", path.trim_start_matches('/'));
            if safe_rel(&index)
                && let Some(status) = php_direct_status(&index)
                && app.cfg.web_root.join(&index).is_file()
            {
                return (index, Target::Direct(status));
            }
        }
        let last = path.rsplit('/').next().unwrap_or("");
        if last.contains('.') {
            return match routes.and_then(|r| r.front_handler()) {
                Some(h) => ("index.php".to_string(), Target::Missing(h.clone())),
                None => ("index.php".to_string(), Target::NotFound),
            };
        }
        return front();
    };
    if let Some(h) = routes.and_then(|r| r.get(&script)) {
        return (script, Target::Handler(h.clone()));
    }
    if script == "index.php" {
        return front();
    }
    let exists = safe_rel(&script) && app.cfg.web_root.join(&script).is_file();
    if exists {
        if let Some(status) = php_direct_status(&script) {
            return (script, Target::Direct(status));
        }
        // A real WordPress entry script that no crate handles (yet).
        tracing::debug!("no handler registered for {script}");
        return (script, Target::NotFound);
    }
    // Missing file: WordPress' rewrite rules send it to index.php (theme 404).
    match routes.and_then(|r| r.front_handler()) {
        Some(h) => ("index.php".to_string(), Target::Missing(h.clone())),
        None => ("index.php".to_string(), Target::NotFound),
    }
}

/// The entry script of a PATH_INFO URL (`/wp-trackback.php/123` → `wp-trackback.php`): the
/// first `*.php` path segment that is a registered script or an existing file.
fn path_info_script(app: &App, path: &str) -> Option<String> {
    let p = path.trim_start_matches('/');
    let mut end = 0;
    for seg in p.split('/') {
        end += seg.len();
        if seg.len() > 4 && seg.to_ascii_lowercase().ends_with(".php") && end < p.len() {
            let script = &p[..end];
            let routed = app.get::<Routes>().is_some_and(|r| r.get(script).is_some());
            if routed || (safe_rel(script) && app.cfg.web_root.join(script).is_file()) {
                return Some(script.to_string());
            }
        }
        end += 1;
    }
    None
}

/// Serve one dynamic request.
pub fn dispatch(app: Arc<App>, req: Request) -> Response {
    if let Some(r) = directory_redirect(&req) {
        return r;
    }
    let ctx = Ctx::new(app, req);
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| handle(&ctx)));
    let result = match result {
        Ok(r) => r,
        Err(p) => {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            Err(RfError::other(format!("panic: {msg}")))
        }
    };
    let mut resp = respond(&ctx, result);
    shutdown(&ctx, &mut resp);
    resp
}

/// Serve a request while no `wp-config.php` exists (rf-install's setup-config.php flow).
pub fn dispatch_no_config(app: Arc<App>, req: Request) -> Response {
    let ctx = Ctx::new(app, req);
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| rf_install::no_config::handle(&ctx)))
        .unwrap_or_else(|_| Err(RfError::other("panic in setup-config")));
    respond(&ctx, result)
}

/// `shutdown_action_hook()`: `do_action( 'shutdown' )` once the response is complete
/// (`_wp_cron()` spawns WP-Cron here). Output printed by shutdown callbacks is appended.
pub fn shutdown(ctx: &Ctx, resp: &mut Response) {
    if ctx.st::<WordPressNotLoaded>().borrow().0 {
        return;
    }
    let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
        rf_core::hooks::do_action(ctx, "shutdown", &[]);
    }));
    if r.is_err() {
        tracing::error!("panic in a shutdown callback");
    }
    while ctx.ob_level() > 1 {
        ctx.ob_end_flush();
    }
    let out = ctx.take_output();
    if !out.is_empty() && ctx.req.method != "HEAD" {
        resp.body.extend_from_slice(out.as_bytes());
    }
}

/// Per-request marker: the entry script did not load WordPress (no `shutdown` action).
#[derive(Default)]
struct WordPressNotLoaded(bool);

/// Entry scripts that do not load WordPress (`wp-settings.php`).
const NO_BOOTSTRAP_SCRIPTS: &[&str] = &["wp-admin/load-scripts.php", "wp-admin/load-styles.php"];

/// Bootstrap + run the handler for an existing context (used by [`dispatch`] and tests).
pub fn handle(ctx: &Ctx) -> RfResult<Response> {
    let (script, target) = resolve(&ctx.app, &ctx.req);
    // load-scripts.php / load-styles.php never load wp-settings.php (only script-loader.php
    // with no-op stubs): no plugins, hooks, cookies or headers of a WordPress request.
    let direct_without_wp = matches!(target, Target::Direct(_)) && !DIRECT_LOADS_WORDPRESS.contains(&script.as_str());
    if NO_BOOTSTRAP_SCRIPTS.contains(&script.as_str()) || direct_without_wp {
        ctx.st::<WordPressNotLoaded>().borrow_mut().0 = true;
    } else {
        bootstrap::bootstrap(ctx, &script)?;
    }
    match target {
        Target::Handler(h) => h(ctx),
        Target::Placeholder => Ok(placeholder(ctx)),
        Target::NotFound => Ok(not_found(ctx)),
        // nginx `try_files $uri $uri/ /index.php?$args` (and Apache with WordPress'
        // .htaccess): every missing file goes to the front controller, whatever the
        // permalink structure (WordPress answers `/robots.txt`, `/favicon.ico` itself).
        Target::Missing(h) => h(ctx),
        Target::Direct(status) => Ok(Response::new(status)),
    }
}

/// Turn a handler result into the HTTP response: exit/halt responses, buffered output
/// (including rf-assets' own buffer), pending headers/cookies/status, default Content-Type.
pub fn respond(ctx: &Ctx, result: RfResult<Response>) -> Response {
    let mut resp = match result {
        Ok(r) => r,
        Err(RfError::Halt(r)) => *r,
        Err(RfError::Wp(e)) => match wp_error_die(ctx, &e) {
            Some(r) => r,
            None => return error_response(ctx, RfError::Wp(e)),
        },
        Err(e) => {
            tracing::error!("{} {} failed: {e}", ctx.req.method, ctx.req.request_uri());
            return error_response(ctx, e);
        }
    };
    // Output echoed but not consumed by the handler (PHP sends it before the handler's own
    // body would be printed). Close open buffers like PHP does at shutdown.
    while ctx.ob_level() > 1 {
        ctx.ob_end_flush();
    }
    let pending = ctx.take_output();
    if !pending.is_empty() {
        let mut body = pending.into_bytes();
        body.extend_from_slice(&resp.body);
        resp.body = body;
    }
    resp = merge_out(ctx, resp);
    with_default_content_type(resp)
}

/// A `WP_Error` that reached the dispatcher: `wp_die( $error )` with the status from its
/// data (`response` / `status`, default 500), like the PHP code paths that end in
/// `wp_die( $wp_error )`.
fn wp_error_die(ctx: &Ctx, e: &rf_core::WpError) -> Option<Response> {
    let data = e.get_error_data(None).cloned().unwrap_or(rf_core::Value::Null);
    let status = data
        .get("response")
        .or_else(|| data.get("status"))
        .map(rf_core::php::value_intval)
        .or_else(|| data.is_number().then(|| rf_core::php::value_intval(&data)))
        .filter(|s| (100..600).contains(s))
        .unwrap_or(500) as u16;
    match rf_auth::wp_die(ctx, e.clone(), "", rf_auth::DieArgs::status(status)) {
        RfError::Halt(r) => Some(*r),
        _ => None,
    }
}

/// The fatal-error response ("There has been a critical error on this website."): what the
/// request printed is dropped, like WordPress' fatal error handler does.
pub fn error_response(ctx: &Ctx, e: RfError) -> Response {
    tracing::debug!("critical error page for: {e}");
    while ctx.ob_level() > 1 {
        ctx.ob_end_clean();
    }
    ctx.take_output();
    ctx.out.borrow_mut().headers.clear();
    let mut r = Response::html(CRITICAL_ERROR);
    r.status = 500;
    with_default_content_type(r)
}

/// [`Ctx::finalize`] that tolerates already-finalized responses: `ctx.exit()` responses
/// come back from `check_exit()` finalized, and finalizing twice would duplicate
/// `Set-Cookie`/`Link`. Pending headers are consumed.
fn merge_out(ctx: &Ctx, mut resp: Response) -> Response {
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
    resp
}

fn with_default_content_type(mut r: Response) -> Response {
    // PHP's default_mimetype/default_charset.
    if r.header("content-type").is_none() && r.status != 204 && r.status != 304 {
        r.headers.push(("Content-Type".into(), "text/html; charset=UTF-8".into()));
    }
    r
}

/// Apache mod_dir: a directory URL without its trailing slash → 301 to the slashed URL.
fn directory_redirect(req: &Request) -> Option<Response> {
    let path = decoded_path(&req.path);
    if !matches!(path.as_str(), "/wp-admin" | "/wp-admin/network" | "/wp-admin/user") {
        return None;
    }
    // Apache sends an absolute Location (and no X-Redirect-By: WordPress is not involved).
    let scheme = if req.https { "https" } else { "http" };
    let mut loc = if req.host.is_empty() {
        format!("{}/", req.path)
    } else {
        format!("{scheme}://{}{}/", req.host, req.path)
    };
    if !req.query_string.is_empty() {
        loc.push('?');
        loc.push_str(&req.query_string);
    }
    let mut r = Response::new(301);
    r.set_header("Location", &loc);
    let body = format!(
        "<!DOCTYPE HTML PUBLIC \"-//IETF//DTD HTML 2.0//EN\">\n<html><head>\n<title>301 Moved Permanently</title>\n</head><body>\n<h1>Moved Permanently</h1>\n<p>The document has moved <a href=\"{}\">here</a>.</p>\n</body></html>\n",
        rf_core::escape::esc_html(&loc)
    );
    r.body = body.into_bytes();
    r.set_header("Content-Type", "text/html; charset=iso-8859-1");
    Some(r)
}

/// The URL path, percent-decoded (`$_SERVER['PHP_SELF']` is decoded).
pub fn decoded_path(raw: &str) -> String {
    let p = raw.split('?').next().unwrap_or("");
    let d = percent_encoding::percent_decode_str(p).decode_utf8_lossy().into_owned();
    if d.is_empty() { "/".into() } else { d }
}

fn safe_rel(script: &str) -> bool {
    std::path::Path::new(script)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Interim page for what the front controller cannot render yet (theme templates, feeds:
/// wave 3). The status set by `WP::handle_404()` is kept.
pub fn placeholder(ctx: &Ctx) -> Response {
    let name = rf_core::options::get_option_str(ctx, "blogname");
    Response::html(format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"UTF-8\"><title>{}</title></head><body><h1>{}</h1><p>RustFolio: no front controller registered yet ({}).</p></body></html>\n",
        rf_formatting::escape::esc_html(ctx, &name),
        rf_formatting::escape::esc_html(ctx, &name),
        rf_formatting::escape::esc_html(ctx, &ctx.req.request_uri()),
    ))
}

/// WordPress-like 404 for an unknown script (no theme available to render `404.php`).
fn not_found(ctx: &Ctx) -> Response {
    rf_auth::redirect::nocache_headers(ctx);
    let title = rf_l10n::__(ctx, "Page not found", "default");
    let name = rf_core::options::get_option_str(ctx, "blogname");
    let mut r = Response::html(format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"UTF-8\"><title>{} &#8211; {}</title></head><body><h1>{}</h1></body></html>\n",
        rf_formatting::escape::esc_html(ctx, &title),
        rf_formatting::escape::esc_html(ctx, &name),
        rf_formatting::escape::esc_html(ctx, &title),
    ));
    r.status = 404;
    r
}

const CRITICAL_ERROR: &str = "<!DOCTYPE html>\n<html lang=\"en-US\">\n<head>\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n\t<meta name=\"viewport\" content=\"width=device-width\">\n\t<meta name='robots' content='max-image-preview:large, noindex, follow' />\n\t<title>WordPress &rsaquo; Error</title>\n</head>\n<body id=\"error-page\">\n\t<div class=\"wp-die-message\"><p>There has been a critical error on this website.</p><p><a href=\"https://wordpress.org/documentation/article/faq-troubleshooting/\">Learn more about troubleshooting WordPress.</a></p></div></body>\n</html>\n";

/// Who may see `/rustfolio-status.php`: requests from the loopback interface, or a user
/// with `manage_options`.
pub fn status_allowed(ctx: &Ctx) -> bool {
    let loopback = ctx.req.remote_addr.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
        std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
        v4 => v4.is_loopback(),
    });
    loopback || rf_models::capabilities::current_user_can(ctx, "manage_options", &[])
}

/// Opt-in diagnostics route (`RUSTFOLIO_DEBUG_ROUTES=1`): `/rustfolio-status.php` reports
/// the request flags and the bootstrap actions as JSON, to loopback clients and
/// administrators ([`status_allowed`]); everyone else gets a 403. Not a WordPress endpoint.
pub fn register_debug_routes(b: &mut rf_core::AppBuilder) {
    b.registry::<Routes>().script(
        "rustfolio-status.php",
        Arc::new(|ctx: &Ctx| {
            if !status_allowed(ctx) {
                let mut r = Response::json(&serde_json::json!({"code": "rustfolio_forbidden", "message": "Sorry, you are not allowed to do that."}));
                r.status = 403;
                return Ok(r);
            }
            let env = ctx.env().clone();
            let actions = [
                "muplugins_loaded",
                "plugins_loaded",
                "sanitize_comment_cookies",
                "setup_theme",
                "after_setup_theme",
                "set_current_user",
                "init",
                "wp_loaded",
            ];
            let mut fired = serde_json::Map::new();
            for a in actions {
                fired.insert(a.into(), serde_json::json!(rf_core::hooks::did_action(ctx, a)));
            }
            let v = serde_json::json!({
                "pagenow": env.pagenow,
                "is_admin": env.is_admin,
                "doing_ajax": env.doing_ajax,
                "installing": env.installing,
                "user_id": ctx.current_user_id(),
                "blogname": rf_core::options::get_option_str(ctx, "blogname"),
                "locale": rf_l10n::get_locale(ctx),
                "actions": fired,
                "elapsed_ms": (now_f64() - ctx.request_time_float) * 1000.0,
            });
            Ok(Response::json(&v))
        }),
    );
}

fn now_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
