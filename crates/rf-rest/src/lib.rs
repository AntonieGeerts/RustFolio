//! rf-rest: the WordPress REST API.
//!
//! Ports `WP_REST_Server` ([`server`]), `WP_REST_Request` ([`request`]),
//! `WP_REST_Response` ([`response`]), rest-api.php ([`api`], [`schema`]),
//! `WP_REST_Controller` ([`controller`]), `register_rest_field()` / `WP_REST_Meta_Fields`
//! ([`fields`]), the settings registry ([`settings`]) and the core controllers
//! ([`controllers`]).
//!
//! The server is created per request (`rest_get_server()`), fires `rest_api_init`, on which
//! [`register`] hooks `create_initial_rest_routes()` (priority 99) and the default filters.
//! Functionality owned by sibling crates is reached through the pluggable slots in
//! [`bridges::RestBridges`].
//!
//! # Public API
//!
//! * Entry points ([`api`]): `rest_api_loaded(ctx) -> RfResult<Option<Response>>` (front
//!   controller: `/wp-json/...`, `/index.php/wp-json/...` and `?rest_route=`; `None` when the
//!   request is not a REST request), `serve_request(ctx, route) -> RfResult<Response>`,
//!   `serve_request_with_method(ctx, route, method)`, `rest_get_server(ctx) -> Rc<RestServer>`,
//!   `rest_do_request(ctx, &RestRequest) -> RfResult<RestResponse>`, `rest_do_request_path`,
//!   `rest_preload_api_request(ctx, memo, &path)`, `register_rest_route(ctx, ns, route,
//!   RouteArgs, override)`, `rest_ensure_response`, `rest_convert_error_to_response`,
//!   `rest_send_cors_headers`, `rest_handle_options_request`, `rest_send_allow_header`,
//!   `rest_filter_response_fields`, `rest_is_field_included`, `rest_cookie_check_errors`,
//!   `rest_application_password_check_errors`, `rest_get_avatar_urls`, `rest_parse_date`,
//!   `rest_get_route_for_post/term/post_type_items/taxonomy_items`,
//!   `rest_get_queried_resource_route`, `rest_output_link_wp_head`, `rest_output_link_header`,
//!   `rest_output_rsd`.
//! * Server ([`server`]): `RestServer::{register_route, get_routes, dispatch,
//!   match_request_to_handler, respond_to_request, serve_request, response_to_data(ctx, &res,
//!   &Embed), get_index, get_namespace_index, get_data_for_routes, serve_batch_request_v1,
//!   envelope_response}`; route building with `RestEndpoint::new(methods).callback(..)
//!   .permission(..).public().args(..)`, `RouteArgs::new(endpoints).schema_rc(..)
//!   .allow_batch(..)`, `RestArg::new(schema).validate_with(..).sanitize_with(..)`,
//!   `args_from_value`, and named PHP callbacks via `ArgCallbackRegistry`.
//! * Request/response ([`request`], [`response`]): `RestRequest` (params by type, headers,
//!   JSON body parsing, `has_valid_params`, `sanitize_params`, `from_url`), `RestResponse`
//!   (`header`, `link_header`, `add_link(s)`, matched route/handler).
//! * JSON schema ([`schema`]): `rest_validate_value_from_schema`,
//!   `rest_sanitize_value_from_schema`, `rest_filter_response_by_context`,
//!   `rest_get_endpoint_args_for_schema`, `rest_default_additional_properties_to_false`,
//!   `rest_get_allowed_schema_keywords`, `wp_prepare_json_schema_for_client`, `rest_is_*`.
//! * Controllers ([`controller`], [`controllers`]): `trait RestController` (base-controller
//!   helpers), `PostsController` (posts / pages / any show_in_rest type, attachments,
//!   wp_block), `RevisionsController`, `AutosavesController`, `PostTypesController`,
//!   `PostStatusesController`, `TaxonomiesController`, `TermsController`,
//!   `UsersController`, `ApplicationPasswordsController`, `CommentsController`,
//!   `SearchController` (+ `trait SearchHandler`), `BlockTypesController`,
//!   `BlockRendererController`, oEmbed routes, `settings::SettingsController`.
//! * Fields and settings ([`fields`], [`settings`]): `register_rest_field(_boot)`,
//!   `MetaFields::{post, term, user, comment}`, `register_setting(_boot)`,
//!   `unregister_setting`, `get_registered_settings`, `register_initial_settings`.
//!
//! # Wiring the integrator must do
//!
//! 1. Call [`register`] at boot (after rf-models / rf-auth / rf-blocks).
//! 2. Front controller: on `parse_request` (front end only) call
//!    `api::rest_api_loaded(ctx)`; return its response when `Some`. It emulates WordPress'
//!    order: the current user is determined first (as in `init`), then `REST_REQUEST` is set,
//!    then `serve_request()` re-determines a logged-out user lazily (application passwords).
//! 3. Fill [`bridges::RestBridges`] slots: `posts_query` (rf-query `WP_Query`),
//!    `setup_postdata` (rf-query), `stylesheet` / `custom_logo` / `page_templates` (rf-theme),
//!    `media: Arc<dyn MediaHandler>` (rf-media: uploads, `sideload_from_url`, edit,
//!    post-process, sideload, `media_details`), `site_icon_url`, `oembed_response_data` /
//!    `post_embed_html` / `oembed_proxy` (rf-media embeds), `avatar_url`, `queried_object`
//!    (rf-query), `sample_permalink` (wp-admin `get_sample_permalink()`, needs rf-rewrite's
//!    `get_permalink( $post, true )`), `url_to_postid` / `author_posts_url` / `term_link` /
//!    `preview_post_link` (rf-rewrite), `parent_controllers` and `controller_routes` (wave-3
//!    controllers: themes, plugins, widgets, menus, templates, global styles, fonts, ...).
//! 4. rf-models' `ContentBridges::get_permalink` must be filled by rf-rewrite (the rf-models
//!    fallback is wrong for built-in non-post types and hierarchical query-var links).
//! 5. Filters owned by siblings that change REST output: `the_content` →
//!    `prepend_attachment` (attachments' `description.rendered`), `get_the_excerpt` →
//!    `wp_trim_excerpt`, block library registrations (footnotes meta, site logo/icon
//!    settings, render callbacks for `/block-renderer`), `rf_core::options::OptionSanitizer`
//!    → rf-formatting's `sanitize_option`.

#![recursion_limit = "512"]
// `RfError` (rf-core) is large; slot types are spelled out where they are documented.
#![allow(clippy::result_large_err, clippy::type_complexity)]

pub mod api;
pub mod bridges;
pub mod controller;
pub mod controllers;
pub mod fields;
pub mod request;
pub mod response;
pub mod schema;
pub mod server;
pub mod settings;
pub mod util;

use rf_core::{AppBuilder, Value};

/// Hook ids of the default filters `rest_api_default_filters()` adds; rf-rest runs them
/// natively (see [`server`]), the hook entries are markers so `remove_filter()` works.
fn rest_api_default_filters(ctx: &rf_core::Ctx) {
    use rf_core::hooks::add_filter;
    if rf_auth::request::wp_is_serving_rest_request(ctx) {
        add_filter(
            ctx,
            "deprecated_function_trigger_error",
            "__return_false",
            10,
            |_, _, _| Value::Bool(false),
        );
        add_filter(
            ctx,
            "deprecated_argument_trigger_error",
            "__return_false",
            10,
            |_, _, _| Value::Bool(false),
        );
        add_filter(
            ctx,
            "doing_it_wrong_trigger_error",
            "__return_false",
            10,
            |_, _, _| Value::Bool(false),
        );
    }
    add_filter(
        ctx,
        "rest_pre_serve_request",
        "rest_send_cors_headers",
        10,
        |ctx, v, _| api::rest_send_cors_headers(ctx, v),
    );
    add_filter(
        ctx,
        "rest_post_dispatch",
        "rest_send_allow_header",
        10,
        |_, v, _| v,
    );
    add_filter(
        ctx,
        "rest_post_dispatch",
        "rest_filter_response_fields",
        10,
        |_, v, _| v,
    );
    add_filter(
        ctx,
        "rest_pre_dispatch",
        "rest_handle_options_request",
        10,
        |_, v, _| v,
    );
    add_filter(
        ctx,
        "rest_index",
        "rest_add_application_passwords_to_index",
        10,
        |_, v, _| v,
    );
}

/// Install rf-rest: registries, the default-filters.php REST hooks and the route
/// registration on `rest_api_init`.
///
/// Integrators should additionally fill [`bridges::RestBridges`] and route requests with a
/// `rest_route` (pretty `/wp-json/...` or `?rest_route=`) to [`api::rest_api_loaded`] /
/// [`api::serve_request`].
pub fn register(b: &mut AppBuilder) {
    b.registry::<server::ArgCallbackRegistry>();
    b.registry::<bridges::RestBridges>();
    b.registry::<fields::RestFieldRegistry>();
    b.registry::<settings::SettingsBootRegistry>();
    b.registry::<rf_core::options::SettingSanitizerResolver>().0.push(settings::sanitizer_resolver());
    b.registry::<controllers::search::SearchHandlerRegistry>();
    b.hooks.add_filter(
        "rest_wp_navigation_item_schema",
        "WP_Navigation_Fallback::update_wp_navigation_post_schema",
        10,
        |_, v, _| controllers::update_wp_navigation_post_schema(v),
    );
    wp_register_persisted_preferences_meta(b);

    for action in [
        "auth_cookie_malformed",
        "auth_cookie_expired",
        "auth_cookie_bad_username",
        "auth_cookie_bad_hash",
        "auth_cookie_valid",
    ] {
        let a = action.to_string();
        b.hooks
            .add_action(action, "rest_cookie_collect_status", 10, move |ctx, _| {
                api::rest_cookie_collect_status(ctx, &a)
            });
    }
    b.hooks.add_action(
        "application_password_failed_authentication",
        "rest_application_password_collect_status",
        10,
        |ctx, args| {
            api::rest_application_password_collect_status(
                ctx,
                args.first().cloned().unwrap_or(Value::Null),
                None,
            )
        },
    );
    b.hooks.add_action(
        "application_password_did_authenticate",
        "rest_application_password_collect_status",
        10,
        |ctx, args| {
            api::rest_application_password_collect_status(
                ctx,
                args.first().cloned().unwrap_or(Value::Null),
                args.get(1),
            )
        },
    );
    b.hooks.add_filter(
        "rest_authentication_errors",
        "rest_application_password_check_errors",
        90,
        |ctx, v, _| api::rest_application_password_check_errors(ctx, v),
    );
    b.hooks.add_filter(
        "rest_authentication_errors",
        "rest_cookie_check_errors",
        100,
        |ctx, v, _| api::rest_cookie_check_errors(ctx, v),
    );

    b.hooks
        .add_action("rest_api_init", "rest_api_default_filters", 10, |ctx, _| {
            rest_api_default_filters(ctx)
        });
    b.hooks.add_action(
        "rest_api_init",
        "register_initial_settings",
        10,
        |ctx, _| settings::register_initial_settings(ctx),
    );
    b.hooks
        .add_action("rest_api_init", "wp_oembed_register_route", 10, |ctx, _| {
            controllers::oembed::wp_oembed_register_route(ctx)
        });
    b.hooks.add_filter(
        "rest_pre_serve_request",
        "_oembed_rest_pre_serve_request",
        10,
        controllers::oembed::oembed_rest_pre_serve_request,
    );
    b.hooks.add_action(
        "rest_api_init",
        "create_initial_rest_routes",
        99,
        |ctx, _| controllers::create_initial_rest_routes(ctx),
    );

    b.hooks
        .add_action("wp_head", "rest_output_link_wp_head", 10, |ctx, _| {
            api::rest_output_link_wp_head(ctx)
        });
    b.hooks.add_action(
        "template_redirect",
        "rest_output_link_header",
        11,
        |ctx, _| api::rest_output_link_header(ctx),
    );
    b.hooks
        .add_action("xmlrpc_rsd_apis", "rest_output_rsd", 10, |ctx, _| {
            api::rest_output_rsd(ctx)
        });
}

/// `wp_register_persisted_preferences_meta()` (user.php, hooked to `init`): the
/// `{prefix}persisted_preferences` user meta exposed as `meta.persisted_preferences`.
/// Not registered by rf-models (wave 1), so rf-rest does it at boot.
pub fn wp_register_persisted_preferences_meta(b: &mut AppBuilder) {
    let key = format!("{}persisted_preferences", b.cfg.table_prefix);
    rf_models::meta::register_meta(
        b,
        "user",
        &key,
        rf_models::meta::RegisterMetaArgs {
            r#type: "object".into(),
            single: true,
            show_in_rest: rf_core::json!({
                "name": "persisted_preferences",
                "type": "object",
                "schema": {
                    "type": "object",
                    "context": ["edit"],
                    "properties": {
                        "_modified": {
                            "description": "The date and time the preferences were updated.",
                            "type": "string",
                            "format": "date-time",
                            "readonly": false
                        }
                    },
                    "additionalProperties": true
                }
            }),
            ..Default::default()
        },
    );
}
