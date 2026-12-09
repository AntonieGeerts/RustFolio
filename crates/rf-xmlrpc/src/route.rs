//! The `xmlrpc.php` entry script: the RSD document (`xmlrpc.php?rsd`), the GET refusal
//! (`IXR_Server::serve()` → 405) and the POST dispatch through [`WpXmlrpcServer`].

use crate::compat;
use crate::server::WpXmlrpcServer;
use rf_core::hooks::{apply_filters_str, do_action};
use rf_core::{Ctx, Response, RfResult};

/// The body `IXR_Server::serve()` dies with for a non-POST request.
pub const POST_ONLY: &str = "XML-RPC server accepts POST requests only.";

/// `xmlrpc.php` (the whole script).
///
/// * `XMLRPC_REQUEST` is set by the dispatcher (`ReqEnv::xmlrpc_request`); the cookies
///   are ignored (`$_COOKIE = array()`, and `_wp_get_current_user()` forces user 0).
/// * `?rsd` → [`xmlrpc_rsd`].
/// * otherwise `apply_filters( 'wp_xmlrpc_server_class', 'wp_xmlrpc_server' )` (the value
///   is ignored: only the built-in class exists), `new wp_xmlrpc_server()`,
///   `serve_request()`.
pub fn xmlrpc_php(ctx: &Ctx) -> RfResult<Response> {
    ctx.env_mut().xmlrpc_request = true;
    if ctx.current_user_id_if_set() != Some(0) {
        // `_wp_get_current_user()`: `if ( XMLRPC_REQUEST ) wp_set_current_user( 0 );`
        rf_models::users::wp_set_current_user(ctx, 0);
    }
    if ctx.req.get.get("rsd").is_some() {
        return Ok(xmlrpc_rsd(ctx));
    }
    let _ = apply_filters_str(ctx, "wp_xmlrpc_server_class", "wp_xmlrpc_server", &[]);
    let mut server = WpXmlrpcServer::new(ctx);
    ctx.check_exit()?;
    serve_request(ctx, &mut server)
}

/// `wp_xmlrpc_server::serve_request()` → `IXR_Server::serve()` with the raw body
/// (`php://input`, not the trimmed `$HTTP_RAW_POST_DATA`).
pub fn serve_request(ctx: &Ctx, server: &mut WpXmlrpcServer) -> RfResult<Response> {
    if ctx.req.method != "POST" {
        let mut r = Response::text(POST_ONLY, "text/plain;charset=UTF-8");
        r.status = 405;
        r.set_header("Allow", "POST");
        return Ok(r);
    }
    let r = server.serve(ctx, &ctx.req.body)?;
    ctx.check_exit()?;
    Ok(r)
}

/// The Really Simple Discovery document `xmlrpc.php?rsd` (fires `xmlrpc_rsd_apis`).
pub fn xmlrpc_rsd(ctx: &Ctx) -> Response {
    let charset = rf_core::options::get_option_str(ctx, "blog_charset");
    let rpc = rf_core::links::site_url_scheme(ctx, "xmlrpc.php", Some("rpc"));
    let mut body = format!("<?xml version=\"1.0\" encoding=\"{charset}\"?>");
    body.push_str("<rsd version=\"1.0\" xmlns=\"http://archipelago.phrasewise.com/rsd\">\n\t<service>\n\t\t<engineName>WordPress</engineName>\n\t\t<engineLink>https://wordpress.org/</engineLink>\n\t\t<homePageLink>");
    body.push_str(&compat::bloginfo_rss(ctx, "url"));
    body.push_str("</homePageLink>\n\t\t<apis>\n");
    for name in ["WordPress", "Movable Type", "MetaWeblog", "Blogger"] {
        let preferred = if name == "WordPress" { "true" } else { "false" };
        body.push_str(&format!("\t\t\t<api name=\"{name}\" blogID=\"1\" preferred=\"{preferred}\" apiLink=\"{rpc}\" />\n"));
    }
    body.push_str("\t\t\t");
    body.push_str(&ctx.capture(|| do_action(ctx, "xmlrpc_rsd_apis", &[])));
    body.push_str("\t\t</apis>\n\t</service>\n</rsd>\n\t");
    Response::text(body, &format!("text/xml; charset={charset}"))
}

/// `rest_output_rsd()` (`xmlrpc_rsd_apis`): the WP-API entry of the RSD document.
pub fn rest_output_rsd(ctx: &Ctx) {
    let api_root = rf_core::links::rest_url(ctx, "");
    if api_root.is_empty() {
        return;
    }
    ctx.echo(&format!(
        "\t<api name=\"WP-API\" blogID=\"1\" preferred=\"false\" apiLink=\"{}\" />\n\t",
        rf_formatting::escape::esc_url(ctx, &api_root)
    ));
}
