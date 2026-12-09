//! The WordPress HTTP API as used by the XML-RPC server and the outgoing pings. The port
//! lives in [`rf_core::http_api`]; this module re-exports it and routes requests through
//! the [`crate::bridges::XmlrpcBridges::http_transport`] slot when that is installed.
#![allow(clippy::result_large_err)] // WpError is the PHP WP_Error; boxing it would only add noise.

use rf_core::{Ctx, WpError};

pub use rf_core::http_api::{
    HttpArgs, HttpResponse, HttpTransport, TransportFn, block_request, default_user_agent, ureq_transport, wp_http_validate_url,
};

/// WordPress version reported in the HTTP user agent (`get_bloginfo( 'version' )`).
pub const WP_VERSION: &str = rf_core::WP_VERSION;

/// `WP_Http::request( $url, $args )` through [`rf_core::http_api::wp_remote_request_via`]
/// with the `XmlrpcBridges::http_transport` slot (else rf-core's transport).
pub fn wp_remote_request(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    let transport = ctx.reg::<crate::bridges::XmlrpcBridges>().and_then(|b| b.http_transport.clone());
    rf_core::http_api::wp_remote_request_via(ctx, url, args, transport.as_ref())
}

/// `wp_safe_remote_request()` with a method.
fn safe(ctx: &Ctx, url: &str, mut args: HttpArgs, method: &str) -> Result<HttpResponse, WpError> {
    args.method = method.to_string();
    args.reject_unsafe_urls = Some(true);
    wp_remote_request(ctx, url, args)
}

/// `wp_safe_remote_get( $url, $args )`.
pub fn wp_safe_remote_get(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    safe(ctx, url, args, "GET")
}

/// `wp_safe_remote_post( $url, $args )`.
pub fn wp_safe_remote_post(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    safe(ctx, url, args, "POST")
}

/// `wp_safe_remote_head( $url, $args )`.
pub fn wp_safe_remote_head(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    safe(ctx, url, args, "HEAD")
}

/// `wp_get_http_headers( $url )`: the headers of a HEAD request (`None` on error).
pub fn wp_get_http_headers(ctx: &Ctx, url: &str) -> Option<Vec<(String, String)>> {
    wp_safe_remote_head(ctx, url, HttpArgs::default()).ok().map(|r| r.headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_url() {
        let app = rf_core::testing::offline_app();
        let ctx = Ctx::cli(app);
        // Offline app: get_option() has no DB; only exercise the pure checks.
        assert!(wp_http_validate_url(&ctx, "").is_none());
        assert!(wp_http_validate_url(&ctx, "123").is_none());
        assert!(wp_http_validate_url(&ctx, "ftp://example.com/").is_none());
        assert!(wp_http_validate_url(&ctx, "http://user:pw@example.com/").is_none());
    }
}
