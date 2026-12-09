//! WP-Cron. The `wp-includes/cron.php` port (scheduling API, `spawn_cron()`, `wp_cron()`,
//! the runner) lives in [`rf_core::cron`] and is re-exported here; this module keeps the
//! `wp-cron.php` entry script and wires rf-login's bridges into rf-core's
//! [`rf_core::cron::CronBridges`] (see [`install_cron_bridges`]).

pub use rf_core::cron::*;

use rf_core::{AppBuilder, Ctx, Response, RfResult, Value};
use std::sync::Arc;

/// Install rf-core's [`CronBridges`] (unless the integrator already did): the loopback
/// request goes through [`crate::bridges::LoginBridges::http_post`] when that slot is
/// filled (looked up per request), and `ALTERNATE_WP_CRON` redirects use rf-auth's
/// `wp_redirect()`.
pub fn install_cron_bridges(b: &mut AppBuilder) {
    let cb = b.registry::<CronBridges>();
    if cb.http_post.is_none() {
        cb.http_post = Some(Arc::new(|ctx: &Ctx, url: &str, timeout: f64, sslverify: bool| {
            crate::bridges::bridges(ctx).http_post.map(|f| f(ctx, url, timeout, sslverify))
        }));
    }
    if cb.redirect.is_none() {
        cb.redirect = Some(Arc::new(|ctx: &Ctx, location: &str, status: u16| rf_auth::redirect::wp_redirect(ctx, location, status)));
    }
}

/// The `wp-cron.php` handler.
pub fn wp_cron_php(ctx: &Ctx) -> RfResult<Response> {
    ctx.header("Expires", "Wed, 11 Jan 1984 05:00:00 GMT");
    ctx.header("Cache-Control", "no-cache, must-revalidate, max-age=0");
    let post_empty = match &ctx.req.post {
        Value::Object(m) => m.is_empty(),
        Value::Array(a) => a.is_empty(),
        v => !rf_core::php::truthy(v),
    };
    let r = if !post_empty || ctx.constant_bool("DOING_AJAX", false) {
        Ok(Response::new(200))
    } else {
        run_cron_jobs(ctx, None).map(|_| Response::new(200))
    };
    crate::util::respond(ctx, r)
}
