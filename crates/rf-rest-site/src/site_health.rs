//! `WP_REST_Site_Health_Controller` (`wp-site-health/v1`).
//!
//! The tests themselves belong to `WP_Site_Health` (wp-admin). The ones that only need
//! wp-includes APIs are ported here (`dotorg_communication`, `https_status`,
//! `authorization_header`); the others (`background_updates`, `loopback_requests`,
//! `page_cache`, `directory_sizes`) come from a [`SiteHealthSlot`] backend, with a plain
//! fallback that reports the test as unavailable.

use crate::base::*;
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::response::RestResponse;
use rf_rest::server::{RestEndpoint, RouteArgs};
use std::rc::Rc;
use std::sync::Arc;

/// A `WP_Site_Health` implementation (wp-admin) for the tests not ported here.
pub trait SiteHealthBackend: Send + Sync {
    /// `WP_Site_Health::get_test_{$test}()` (`background_updates`, `loopback_requests`,
    /// `page_cache`, and optionally the ported ones); `None` falls back to this crate.
    fn test(&self, ctx: &Ctx, test: &str) -> Option<Value>;
    /// `WP_Debug_Data::get_sizes()`.
    fn get_sizes(&self, ctx: &Ctx) -> Option<Map<String, Value>>;
}

/// Slot for the wp-admin `WP_Site_Health` / `WP_Debug_Data` port.
#[derive(Default)]
pub struct SiteHealthSlot {
    pub backend: Option<Arc<dyn SiteHealthBackend>>,
}

fn backend(ctx: &Ctx) -> Option<Arc<dyn SiteHealthBackend>> {
    ctx.reg::<SiteHealthSlot>().and_then(|s| s.backend.clone())
}

fn external_link(ctx: &Ctx, url: &str, label: &str) -> String {
    format!(
        "<p><a href=\"{}\" target=\"_blank\">{}<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>",
        rf_formatting::escape::esc_url(ctx, url),
        label,
        t(ctx, "(opens in a new tab)")
    )
}

fn base_result(ctx: &Ctx, label: &str, status: &str, description: &str, test: &str) -> Map<String, Value> {
    obj(json!({
        "label": t(ctx, label),
        "status": status,
        "badge": {"label": t(ctx, "Security"), "color": "blue"},
        "description": format!("<p>{}</p>", t(ctx, description)),
        "actions": "",
        "test": test
    }))
}

fn append(r: &mut Map<String, Value>, key: &str, s: &str) {
    let cur = r.get(key).map(to_php_string).unwrap_or_default();
    r.insert(key.into(), json!(cur + s));
}

/// `gethostbyname( $host )`.
fn gethostbyname(host: &str) -> String {
    use std::net::ToSocketAddrs;
    (host, 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.find(|a| a.is_ipv4()))
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| host.to_string())
}

/// `WP_Site_Health::get_test_dotorg_communication()`.
pub fn get_test_dotorg_communication(ctx: &Ctx) -> Value {
    let mut r = base_result(ctx, "Can communicate with WordPress.org", "", "Communicating with the WordPress servers is used to check for new versions, and to both install and update WordPress core, themes or plugins.", "dotorg_communication");
    let args = rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() };
    match rf_core::http_api::wp_remote_get(ctx, "https://api.wordpress.org", args) {
        Ok(_) => {
            r.insert("status".into(), json!("good"));
        }
        Err(e) => {
            r.insert("status".into(), json!("critical"));
            r.insert("label".into(), json!(t(ctx, "Could not reach WordPress.org")));
            let msg = t(ctx, "Your site is unable to reach WordPress.org at %1$s, and returned the error: %2$s")
                .replacen("%1$s", &gethostbyname("api.wordpress.org"), 1)
                .replacen("%2$s", e.get_error_message(), 1);
            append(&mut r, "description", &format!("<p><span class=\"dashicons error\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span> {msg}</p>", t(ctx, "Error")));
            r.insert("actions".into(), json!(external_link(ctx, &t(ctx, "https://wordpress.org/support/forums/"), &t(ctx, "Get help resolving this issue."))));
        }
    }
    Value::Object(r)
}

/// `WP_Site_Health::get_test_authorization_header()`.
pub fn get_test_authorization_header(ctx: &Ctx) -> Value {
    let mut r = base_result(ctx, "The Authorization header is working as expected", "good", "The Authorization header is used by third-party applications you have approved for this site. Without this header, those apps cannot connect to your site.", "authorization_header");
    match rf_auth::authenticate::php_auth_credentials(ctx) {
        None => {
            r.insert("label".into(), json!(t(ctx, "The authorization header is missing")));
        }
        Some((u, p)) if u != "user" || p != "pwd" => {
            r.insert("label".into(), json!(t(ctx, "The authorization header is invalid")));
        }
        _ => return Value::Object(r),
    }
    r.insert("status".into(), json!("recommended"));
    append(&mut r, "description", &format!("<p>{}</p>", t(ctx, "If you are still seeing this warning after having tried the actions below, you may need to contact your hosting provider for further assistance.")));
    // got_mod_rewrite(): never Apache here.
    let got_rewrite = rf_core::php::truthy(&apply_filters(ctx, "got_rewrite", json!(false), &[]));
    let action = if got_rewrite {
        format!("<p><a href=\"{}\">{}</a></p>", rf_formatting::escape::esc_url(ctx, &rf_core::links::admin_url(ctx, "options-permalink.php")), t(ctx, "Flush permalinks"))
    } else {
        let url = t(ctx, "https://developer.wordpress.org/rest-api/frequently-asked-questions/#why-is-authentication-not-working");
        format!(
            "<p><a href=\"{url}\" target=\"_blank\">{}<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>",
            t(ctx, "Learn how to configure the Authorization header."),
            t(ctx, "(opens in a new tab)")
        )
    };
    append(&mut r, "actions", &action);
    Value::Object(r)
}

fn scheme_is_https(url: &str) -> bool {
    url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"))
}

/// `wp_get_https_detection_errors()` is empty: a request to the HTTPS home URL succeeds.
fn wp_is_https_supported(ctx: &Ctx) -> bool {
    let home = rf_core::links::home_url(ctx, "/");
    let https = match home.split_once("://") {
        Some((_, rest)) => format!("https://{rest}"),
        None => return false,
    };
    let args = rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() };
    matches!(rf_core::http_api::wp_remote_get(ctx, &https, args), Ok(r) if r.code == 200)
}

/// `WP_Site_Health::get_test_https_status()`.
pub fn get_test_https_status(ctx: &Ctx) -> Value {
    let default_update_url = t(ctx, "https://developer.wordpress.org/advanced-administration/security/https/");
    let mut r = base_result(
        ctx,
        "Your website is using an active HTTPS connection",
        "good",
        "An HTTPS connection is a more secure way of browsing the web. Many services now have HTTPS as a requirement. HTTPS allows you to take advantage of new features that can increase site speed, improve search rankings, and gain the trust of your visitors by helping to protect their online privacy.",
        "https_status",
    );
    r.insert("actions".into(), json!(external_link(ctx, &default_update_url, &t(ctx, "Learn more about why you should use HTTPS"))));
    let home_https = scheme_is_https(&rf_core::links::home_url(ctx, ""));
    let site_https = scheme_is_https(&rf_core::links::site_url(ctx, ""));
    if home_https && site_https {
        return Value::Object(r);
    }
    r.insert("status".into(), json!("recommended"));
    r.insert("label".into(), json!(t(ctx, "Your website does not use HTTPS")));
    let general = rf_core::links::admin_url(ctx, "options-general.php");
    let esc = |s: String| rf_formatting::escape::esc_url(ctx, &s);
    let ssl = rf_core::links::is_ssl(ctx);
    let desc = if site_https {
        let fmt = if ssl {
            "You are accessing this website using HTTPS, but your <a href=\"%s\">Site Address</a> is not set up to use HTTPS by default."
        } else {
            "Your <a href=\"%s\">Site Address</a> is not set up to use HTTPS."
        };
        t(ctx, fmt).replacen("%s", &esc(format!("{general}#home")), 1)
    } else {
        let fmt = if ssl {
            "You are accessing this website using HTTPS, but your <a href=\"%1$s\">WordPress Address</a> and <a href=\"%2$s\">Site Address</a> are not set up to use HTTPS by default."
        } else {
            "Your <a href=\"%1$s\">WordPress Address</a> and <a href=\"%2$s\">Site Address</a> are not set up to use HTTPS."
        };
        t(ctx, fmt).replacen("%1$s", &esc(format!("{general}#siteurl")), 1).replacen("%2$s", &esc(format!("{general}#home")), 1)
    };
    r.insert("description".into(), json!(format!("<p>{desc}</p>")));
    if wp_is_https_supported(ctx) {
        append(&mut r, "description", &format!("<p>{}</p>", t(ctx, "HTTPS is already supported for your website.")));
    } else {
        let update_url = to_php_string(&apply_filters(ctx, "wp_update_https_url", json!(std::env::var("WP_UPDATE_HTTPS_URL").unwrap_or_else(|_| default_update_url.clone())), &[]));
        if update_url != default_update_url {
            append(&mut r, "description", &external_link(ctx, &update_url, &t(ctx, "Talk to your web host about supporting HTTPS for your website.")));
        } else {
            append(&mut r, "description", &format!("<p>{}</p>", t(ctx, "Talk to your web host about supporting HTTPS for your website.")));
        }
    }
    Value::Object(r)
}

/// `WP_REST_Site_Health_Controller`.
#[derive(Default)]
pub struct SiteHealthController {
    schema: SchemaCache,
}

impl RestController for SiteHealthController {
    fn namespace(&self) -> String {
        "wp-site-health/v1".into()
    }
    fn rest_base(&self) -> String {
        "tests".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/site_health.json"))
    }
}

/// `validate_request_permission( $check )`.
fn validate_request_permission(ctx: &Ctx, check: &str) -> bool {
    let cap = apply_filters(ctx, &format!("site_health_test_rest_capability_{check}"), json!("view_site_health_checks"), &[json!(check)]);
    can(ctx, &to_php_string(&cap))
}

fn unavailable(ctx: &Ctx, test: &str) -> RfResult<RestResponse> {
    let _ = ctx;
    err("rest_site_health_test_unavailable", format!("The {test} test is not available."), 500)
}

fn run_test(ctx: &Ctx, test: &str) -> RfResult<RestResponse> {
    if let Some(b) = backend(ctx)
        && let Some(v) = b.test(ctx, test)
    {
        return Ok(RestResponse::new(v));
    }
    let v = match test {
        "dotorg_communication" => get_test_dotorg_communication(ctx),
        "https_status" => get_test_https_status(ctx),
        "authorization_header" => get_test_authorization_header(ctx),
        _ => return unavailable(ctx, test),
    };
    Ok(RestResponse::new(v))
}

impl SiteHealthController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        for (path, check) in [
            ("background-updates", "background_updates"),
            ("loopback-requests", "loopback_requests"),
            ("https-status", "https_status"),
            ("dotorg-communication", "dotorg_communication"),
            ("authorization-header", "authorization_header"),
        ] {
            let e = RestEndpoint::new("GET").callback(move |ctx, _| run_test(ctx, check)).permission(move |ctx, _| Ok(validate_request_permission(ctx, check)));
            route(ctx, "wp-site-health/v1", &format!("/tests/{path}"), RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
        }
        let e = RestEndpoint::new("GET")
            .callback(|ctx, _| Self::get_directory_sizes(ctx))
            .permission(|ctx, _| Ok(validate_request_permission(ctx, "directory_sizes")));
        route(ctx, "wp-site-health/v1", "/directory-sizes", RouteArgs::new(vec![e]));
        let e = RestEndpoint::new("GET").callback(|ctx, _| run_test(ctx, "page_cache")).permission(|ctx, _| Ok(validate_request_permission(ctx, "page_cache")));
        route(ctx, "wp-site-health/v1", "/tests/page-cache", RouteArgs::new(vec![e]));
    }

    /// `get_directory_sizes()`.
    pub fn get_directory_sizes(ctx: &Ctx) -> RfResult<RestResponse> {
        let Some(sizes) = backend(ctx).and_then(|b| b.get_sizes(ctx)) else {
            return err("not_available", t(ctx, "Directory sizes could not be returned."), 500);
        };
        let mut all = Map::new();
        all.insert("raw".into(), json!(0));
        let field = |v: &Value| match v {
            Value::String(s) => json!(rf_formatting::sanitize::sanitize_text_field(ctx, s)),
            v => json!(rf_rest::util::int(v)),
        };
        for (name, value) in sizes {
            let mut d = Map::new();
            if let Some(s) = value.get("size").filter(|v| !v.is_null()) {
                d.insert("size".into(), field(s));
            }
            if let Some(s) = value.get("debug").filter(|v| !v.is_null()) {
                d.insert("debug".into(), field(s));
            }
            if let Some(s) = value.get("raw").filter(|v| rf_core::php::truthy(v)) {
                d.insert("raw".into(), json!(rf_rest::util::int(s)));
            }
            all.insert(rf_formatting::sanitize::sanitize_text_field(ctx, &name), map_or_list(d));
        }
        if all.get("total_size").and_then(|v| v.get("debug")) == Some(&json!("not available")) {
            return err("not_available", t(ctx, "Directory sizes could not be returned."), 500);
        }
        Ok(RestResponse::new(Value::Object(all)))
    }
}
