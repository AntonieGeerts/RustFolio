//! rf-xmlrpc — the XML-RPC API of WordPress 7.1.5: `xmlrpc.php`,
//! `class-wp-xmlrpc-server.php`, the IXR library pieces it needs (`class-IXR-*.php`), the
//! pingback server and the outgoing pings of `comment.php` (`pingback()`, `do_all_pings()`,
//! `trackback()`, `generic_ping()`, `do_enclose()`, …). Responses are byte-identical to PHP.
//!
//! # Public API
//!
//! * [`register`]`(b: &mut AppBuilder)` — route, default hooks and registries (see below).
//! * [`route`] — `xmlrpc.php`: [`route::xmlrpc_php`]`(ctx) -> RfResult<Response>`,
//!   [`route::serve_request`], [`route::xmlrpc_rsd`] (the RSD document),
//!   [`route::rest_output_rsd`].
//! * [`server`] — [`WpXmlrpcServer`] (`wp_xmlrpc_server` + `IXR_Server`):
//!   `new(ctx)`, `serve(ctx, body) -> RfResult<Response>`, `call(ctx, method, args)`,
//!   `multi_call`, `list_methods`, `login`, `minimum_args`, `get_custom_fields`,
//!   `set_custom_fields`, `error_response`, `output`, …; [`XmlrpcFunctions`] (plugin method
//!   callbacks for `xmlrpc_methods`), [`server::METHODS`] (the PHP method table).
//! * [`methods`] (`wp.*`), [`legacy`] (`blogger.*`, `metaWeblog.*`, `mt.*`), [`pingback`](mod@pingback)
//!   (`pingback.ping`, `pingback.extensions.getPingbacks`), [`prepare`] (`_prepare_*`) —
//!   inherent methods of [`WpXmlrpcServer`], one per PHP method.
//! * PHP 8 fatal-error emulation for malformed input ([`server::php_fatal_error`], which
//!   produces the `wp_die` → `_xmlrpc_wp_die_handler` 500 fault document,
//!   [`server::php_array_cast`], [`server::php_read_offset`], [`server::php_isset_offset`],
//!   [`server::php_write_offset`], [`server::php_string_arg`], [`server::check_fields`],
//!   [`server::check_post_text_fields`]).
//! * [`ixr`] — `IXR_Value` / `IXR_Message` / `IXR_Error` / `IXR_Date` / `IXR_Base64` /
//!   `IXR_Request` / client response parsing ([`ixr::IxrMessage::parse`],
//!   [`ixr::value_xml`], [`ixr::ixr_request_xml`], [`ixr::IxrError`], [`ixr::IxrDate`]).
//! * [`pings`] — outgoing side: [`pings::pingback`], [`pings::discover_pingback_server_uri`],
//!   [`pings::do_all_pings`], [`pings::do_all_pingbacks`], [`pings::do_all_enclosures`],
//!   [`pings::do_all_trackbacks`], [`pings::do_trackbacks`], [`pings::trackback`],
//!   [`pings::generic_ping`], [`pings::weblog_ping`], [`pings::do_enclose`],
//!   [`pings::trackback_url_list`],
//!   [`pings::WpHttpIxrClient`] (`WP_HTTP_IXR_Client`) and the default filters
//!   (`privacy_ping_filter`, `pingback_ping_source_uri`, `xmlrpc_pingback_error`,
//!   `wp_maybe_disable_*_for_environment`).
//! * [`http`] — minimal WP HTTP API over ureq (`wp_safe_remote_get/post/head`,
//!   `wp_remote_request`, `wp_http_validate_url`, `wp_get_http_headers`), offline-tolerant
//!   (`WP_Error` like PHP when the network is unreachable).
//! * [`bridges`] — [`XmlrpcBridges`], pluggable slots for wave-2 functionality.
//! * [`compat`], [`php`] — local ports of helpers not (yet) provided by other crates
//!   (including [`compat::get_extended`] with PHP's exact trimming, and the `WP_Query`
//!   search port [`compat::wp_query_search_terms`] / [`compat::wp_query_search_sql`] /
//!   [`compat::filter_posts_by_search`] used by `wp.getPosts` `filter[s]`).
//!
//! # Integrator wiring
//!
//! ```ignore
//! rf_xmlrpc::register(b);            // in rustfolio/src/boot.rs (after rf_auth::register)
//! // optional, once the sibling crates exist:
//! let br = b.registry::<rf_xmlrpc::XmlrpcBridges>();
//! br.url_to_postid = Some(Arc::new(|ctx, url| rf_rewrite::url_to_postid(ctx, url)));
//! br.get_term_link = Some(Arc::new(|ctx, t| rf_rewrite::get_term_link(ctx, t)));
//! br.get_page_templates = Some(Arc::new(|ctx| rf_theme::get_page_templates(ctx)));
//! br.wp_upload_bits = Some(Arc::new(|ctx, name, bits| rf_media::wp_upload_bits(ctx, name, bits)));
//! br.wp_generate_attachment_metadata = Some(Arc::new(|ctx, id, file| rf_media::meta(ctx, id, file)));
//! // plugin methods: add the callable to XmlrpcFunctions and map it in `xmlrpc_methods`.
//! b.registry::<rf_xmlrpc::XmlrpcFunctions>().add("my_fn", Arc::new(|ctx, srv, args| Ok(args)));
//! ```
//!
//! [`register`] installs:
//! * route `xmlrpc.php` → [`route::xmlrpc_php`];
//! * `determine_current_user` @`i32::MAX` (`xmlrpc_force_anonymous`): 0 during
//!   `XMLRPC_REQUEST` (`_wp_get_current_user()` skips cookie auth for XML-RPC);
//! * `xmlrpc_rsd_apis` → `rest_output_rsd`; `option_ping_sites` → `privacy_ping_filter`;
//!   `pingback_ping_source_uri`; `xmlrpc_pingback_error`;
//!   `xmlrpc_methods` → `wp_maybe_disable_xmlrpc_pingback_for_environment`;
//! * `do_pings` → `do_all_pings`; `do_all_pings` → `wp_maybe_disable_outgoing_pings_for_environment`
//!   @1, `do_all_pingbacks`, `do_all_enclosures`, `do_all_trackbacks`, `generic_ping` @10;
//! * empty [`XmlrpcBridges`] and [`XmlrpcFunctions`] registries.

pub mod bridges;
pub mod compat;
pub mod http;
pub mod ixr;
pub mod legacy;
pub mod methods;
pub mod php;
pub mod pingback;
pub mod pings;
pub mod prepare;
pub mod route;
pub mod server;

pub use bridges::XmlrpcBridges;
pub use ixr::{IxrDate, IxrError, IxrMessage};
pub use pings::{
    discover_pingback_server_uri, do_all_enclosures, do_all_pingbacks, do_all_pings,
    do_all_trackbacks, do_enclose, do_trackbacks, generic_ping, pingback, trackback, trackback_url_list,
    weblog_ping,
};
pub use server::{WpXmlrpcServer, XmlrpcCallback, XmlrpcFunctions};

use rf_core::routes::Routes;
use rf_core::{AppBuilder, Ctx, RfResult, Value};
use std::sync::Arc;

fn log_err(what: &str, r: RfResult<impl Sized>) {
    if let Err(e) = r {
        tracing::warn!(target: "rf_xmlrpc", "{what}: {e}");
    }
}

/// Install the `xmlrpc.php` route, the default XML-RPC / ping hooks of
/// `default-filters.php` and the [`XmlrpcBridges`] / [`XmlrpcFunctions`] registries.
pub fn register(b: &mut AppBuilder) {
    b.registry::<Routes>()
        .script("xmlrpc.php", Arc::new(route::xmlrpc_php));
    b.registry::<XmlrpcBridges>();
    b.registry::<XmlrpcFunctions>();
    // The HTTP API now lives in rf-core: its error strings are translated by rf-l10n unless
    // the integrator installed a translator.
    if !b.ext.contains::<rf_core::l10n::Translator>() {
        b.ext.insert(rf_core::l10n::Translator(Arc::new(
            |ctx: &Ctx, text: &str, context: &str, domain: &str| {
                if context.is_empty() {
                    rf_l10n::__(ctx, text, domain)
                } else {
                    rf_l10n::_x(ctx, text, context, domain)
                }
            },
        )));
    }

    let h = &mut b.hooks;
    h.add_filter(
        "determine_current_user",
        "xmlrpc_force_anonymous",
        i32::MAX,
        |ctx: &Ctx, v, _| {
            if ctx.env().xmlrpc_request {
                Value::from(0)
            } else {
                v
            }
        },
    );
    h.add_action("xmlrpc_rsd_apis", "rest_output_rsd", 10, |ctx, _| {
        route::rest_output_rsd(ctx)
    });
    h.add_filter(
        "option_ping_sites",
        "privacy_ping_filter",
        10,
        |ctx, v, _| pings::privacy_ping_filter(ctx, v),
    );
    h.add_filter(
        "pingback_ping_source_uri",
        "pingback_ping_source_uri",
        10,
        |ctx, v, _| Value::from(pings::pingback_ping_source_uri(ctx, &php::to_str(&v))),
    );
    h.add_filter(
        "xmlrpc_pingback_error",
        "xmlrpc_pingback_error",
        10,
        |_, v, _| pings::xmlrpc_pingback_error(v),
    );
    h.add_filter(
        "xmlrpc_methods",
        "wp_maybe_disable_xmlrpc_pingback_for_environment",
        10,
        |ctx, v, _| pings::wp_maybe_disable_xmlrpc_pingback_for_environment(ctx, v),
    );
    h.add_action("do_pings", "do_all_pings", 10, |ctx, _| {
        pings::do_all_pings(ctx)
    });
    h.add_action(
        "do_all_pings",
        "wp_maybe_disable_outgoing_pings_for_environment",
        1,
        |ctx, _| pings::wp_maybe_disable_outgoing_pings_for_environment(ctx),
    );
    h.add_action("do_all_pings", "do_all_pingbacks", 10, |ctx, _| {
        log_err("do_all_pingbacks", pings::do_all_pingbacks(ctx))
    });
    h.add_action("do_all_pings", "do_all_enclosures", 10, |ctx, _| {
        log_err("do_all_enclosures", pings::do_all_enclosures(ctx))
    });
    h.add_action("do_all_pings", "do_all_trackbacks", 10, |ctx, _| {
        log_err("do_all_trackbacks", pings::do_all_trackbacks(ctx))
    });
    h.add_action("do_all_pings", "generic_ping", 10, |ctx, _| {
        pings::generic_ping(ctx, 0);
    });
}
