//! `wp-signup.php` and `wp-activate.php` on a single site: both redirect to the
//! registration URL (multisite sign-ups are not part of RustFolio).

use crate::util::{network_home_url, wp_registration_url};
use rf_core::hooks::add_filter;
use rf_core::{Ctx, Response, RfResult, Value};

fn redirect_and_die(ctx: &Ctx, location: &str) -> RfResult<Response> {
    rf_auth::redirect::wp_redirect(ctx, location, 302)?;
    Err(rf_auth::redirect::exit())
}

/// The `wp-signup.php` handler (`! is_multisite()` branch).
pub fn wp_signup_php(ctx: &Ctx) -> RfResult<Response> {
    let r = signup_inner(ctx);
    crate::util::respond(ctx, r)
}

fn signup_inner(ctx: &Ctx) -> RfResult<Response> {
    add_filter(ctx, "wp_robots", "wp_robots_no_robots", 10, |c, v, _| crate::robots::wp_robots_no_robots(c, v));
    rf_auth::redirect::nocache_headers(ctx);
    if let (Value::Array(illegal), Some(new)) =
        (rf_core::options::get_site_option(ctx, "illegal_names", Value::Bool(false)), ctx.req.query("new"))
        && illegal.iter().any(|v| v.as_str() == Some(new)) {
            return redirect_and_die(ctx, &network_home_url(ctx, ""));
        }
    redirect_and_die(ctx, &wp_registration_url(ctx))
}

/// The `wp-activate.php` handler (`! is_multisite()` branch).
pub fn wp_activate_php(ctx: &Ctx) -> RfResult<Response> {
    let r = redirect_and_die(ctx, &wp_registration_url(ctx));
    crate::util::respond(ctx, r)
}
