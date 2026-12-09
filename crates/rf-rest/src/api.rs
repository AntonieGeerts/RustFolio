//! wp-includes/rest-api.php: registration functions, request entry points, default
//! filters, authentication checks and helpers.

use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{Embed, RestServer, RouteArgs, server_hook_value};
use crate::util::{array_values, to_map, tr, wp_is_numeric_array, wp_parse_list};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, has_filter};
use rf_core::http::Response;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};
use std::rc::Rc;

/// Per-request holder of the REST server (`$GLOBALS['wp_rest_server']`).
#[derive(Default)]
pub struct RestServerSlot(pub Option<Rc<RestServer>>);

/// Per-request authentication status collected from hooks
/// (`$wp_rest_auth_cookie`, `$wp_rest_application_password_status`,
/// `$wp_rest_application_password_uuid`).
#[derive(Default, Clone)]
pub struct RestAuthStatus {
    /// `true` (valid auth cookie), a failure kind (`malformed`, `expired`, ...) or `None`.
    pub auth_cookie: Option<Value>,
    /// The `WP_User` / `WP_Error` value from the application-password hooks.
    pub app_password_status: Option<Value>,
    pub app_password_uuid: Option<String>,
    /// Legacy flag: `serve_request()` now resets `$current_user` with
    /// `Ctx::reset_current_user()` (rf-auth determines it again lazily); when something sets
    /// this flag, [`rest_redetermine_pending_user`] still re-runs `determine_current_user`.
    pub user_pending: bool,
}

/// Emulates the lazy `wp_get_current_user()` after `serve_request()` set
/// `$current_user = null`: runs `determine_current_user` again (now with `REST_REQUEST`, so
/// application passwords apply) the first time rf-rest needs the user.
pub fn rest_redetermine_pending_user(ctx: &Ctx) {
    let pending = std::mem::take(&mut ctx.st::<RestAuthStatus>().borrow_mut().user_pending);
    if !pending {
        return;
    }
    let v = rf_core::hooks::apply_filters(ctx, "determine_current_user", Value::Bool(false), &[]);
    let id = rf_core::php::absint(&v);
    if id > 0 {
        rf_auth::authenticate::wp_set_current_user(ctx, id);
    }
}

/// `rest_get_server()`: the request's server, created on first use (fires
/// `rest_api_init`).
pub fn rest_get_server(ctx: &Ctx) -> Rc<RestServer> {
    if let Some(s) = ctx.st::<RestServerSlot>().borrow().0.clone() {
        return s;
    }
    if has_filter(ctx, "wp_rest_server_class") {
        let class = apply_filters_str(ctx, "wp_rest_server_class", "WP_REST_Server", &[]);
        if class != "WP_REST_Server" {
            tracing::warn!(
                "rf-rest: wp_rest_server_class {class} is not supported; using WP_REST_Server"
            );
        }
    }
    let s = Rc::new(RestServer::new(ctx));
    ctx.st::<RestServerSlot>().borrow_mut().0 = Some(s.clone());
    do_action(ctx, "rest_api_init", &[server_hook_value()]);
    s
}

/// The server if one was created for this request.
pub fn rest_get_server_if_exists(ctx: &Ctx) -> Option<Rc<RestServer>> {
    ctx.st::<RestServerSlot>().borrow().0.clone()
}

/// `_doing_it_wrong()` for REST registration (logged; fires `doing_it_wrong_run`).
fn doing_it_wrong(ctx: &Ctx, function: &str, message: &str, version: &str) {
    do_action(
        ctx,
        "doing_it_wrong_run",
        &[json!(function), json!(message), json!(version)],
    );
    tracing::debug!("{function} was called incorrectly. {message} (since {version})");
}

/// `register_rest_route( $route_namespace, $route, $args, $override )`.
pub fn register_rest_route(
    ctx: &Ctx,
    namespace: &str,
    route: &str,
    args: RouteArgs,
    override_: bool,
) -> bool {
    if namespace.is_empty() {
        doing_it_wrong(
            ctx,
            "register_rest_route",
            "Routes must be namespaced with plugin or theme name and version.",
            "4.4.0",
        );
        return false;
    }
    if route.is_empty() {
        doing_it_wrong(
            ctx,
            "register_rest_route",
            "Route must be specified.",
            "4.4.0",
        );
        return false;
    }
    let clean_namespace = namespace.trim_matches('/');
    if clean_namespace != namespace {
        doing_it_wrong(
            ctx,
            "register_rest_route",
            "Namespace must not start or end with a slash.",
            "5.4.2",
        );
    }
    if rf_core::hooks::did_action(ctx, "rest_api_init") == 0 {
        doing_it_wrong(
            ctx,
            "register_rest_route",
            "REST API routes must be registered on the rest_api_init action.",
            "5.1.0",
        );
    }
    let mut args = args;
    let common = std::mem::take(&mut args.args);
    for ep in args.endpoints.iter_mut() {
        if !common.is_empty() {
            let mut merged = common.clone();
            for (k, v) in std::mem::take(&mut ep.args) {
                merged.insert(k, v);
            }
            ep.args = merged;
        }
        if ep.permission_callback.is_none() && !ep.extra.contains_key("permission_callback") {
            doing_it_wrong(
                ctx,
                "register_rest_route",
                &format!(
                    "The REST API route definition for {clean_namespace}/{} is missing the required permission_callback argument. For REST API routes that are intended to be public, use __return_true as the permission callback.",
                    route.trim_matches('/')
                ),
                "5.5.0",
            );
        }
    }
    let full_route = format!("/{}/{}", clean_namespace, route.trim_matches('/'));
    rest_get_server(ctx).register_route(ctx, clean_namespace, &full_route, args, override_);
    true
}

/// `rest_do_request( $request )`.
pub fn rest_do_request(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    rest_get_server(ctx).dispatch(ctx, request)
}

/// `rest_do_request( '/path' )` (`rest_ensure_request()` with a string: a GET request).
pub fn rest_do_request_path(ctx: &Ctx, path: &str) -> RfResult<RestResponse> {
    rest_do_request(ctx, &RestRequest::new("GET", path))
}

/// `rest_ensure_response( $response )` for callback results.
pub fn rest_ensure_response(r: RfResult<RestResponse>) -> RfResult<RestResponse> {
    r
}

/// `rest_ensure_response( $data )` for plain data.
pub fn rest_ensure_response_data(data: Value) -> RestResponse {
    RestResponse::new(data)
}

/// `rest_convert_error_to_response( $error )`.
pub fn rest_convert_error_to_response(error: &WpError) -> RestResponse {
    let status = error
        .get_error_data(None)
        .filter(|d| d.is_object() || d.is_array())
        .and_then(|d| d.get("status"))
        .map(crate::util::absint)
        .unwrap_or(500) as u16;
    let mut errors: Vec<Value> = Vec::new();
    for (code, messages) in &error.errors {
        let data = error.error_data.get(code).cloned().unwrap_or(Value::Null);
        let additional = crate::util::wp_error_additional_data(error, code);
        for message in messages {
            let mut e = json!({"code": code, "message": message, "data": data});
            if !additional.is_empty() {
                e["additional_data"] = Value::Array(additional.clone());
            }
            errors.push(e);
        }
    }
    if errors.is_empty() {
        errors.push(json!({"code": "", "message": "", "data": null}));
    }
    let mut data = errors.remove(0);
    if !errors.is_empty()
        && let Value::Object(m) = &mut data
    {
        m.insert("additional_errors".into(), Value::Array(errors));
    }
    RestResponse::with_status(data, status)
}

/// `rest_authorization_required_code()`.
pub fn rest_authorization_required_code(ctx: &Ctx) -> u16 {
    if ctx.is_user_logged_in() { 403 } else { 401 }
}

/// `rest_send_cors_headers( $value )` (a `rest_pre_serve_request` filter).
pub fn rest_send_cors_headers(ctx: &Ctx, value: Value) -> Value {
    let origin = get_http_origin(ctx);
    if !origin.is_empty() {
        let origin = if origin != "null" {
            rf_formatting::escape::sanitize_url(ctx, &origin, None)
        } else {
            origin
        };
        ctx.header("Access-Control-Allow-Origin", &origin);
        ctx.header(
            "Access-Control-Allow-Methods",
            "OPTIONS, GET, POST, PUT, PATCH, DELETE",
        );
        ctx.header("Access-Control-Allow-Credentials", "true");
        ctx.add_header("Vary", "Origin");
    } else if ctx.req.method == "GET" && !ctx.is_user_logged_in() {
        ctx.add_header("Vary", "Origin");
    }
    value
}

/// `get_http_origin()` (filter `http_origin`).
pub fn get_http_origin(ctx: &Ctx) -> String {
    let origin = ctx.req.header("origin").unwrap_or("").to_string();
    apply_filters_str(ctx, "http_origin", origin, &[])
}

/// `rest_handle_options_request( $response, $handler, $request )`.
pub fn rest_handle_options_request(
    ctx: &Ctx,
    response: Option<RestResponse>,
    server: &RestServer,
    request: &RestRequest,
) -> Option<RestResponse> {
    if response.is_some() || request.get_method() != "OPTIONS" {
        return response;
    }
    let mut response = RestResponse::new(Value::Null);
    let mut data = json!([]);
    for (route, endpoints) in server.get_routes(ctx, "") {
        let Some(args) = crate::server::match_route(&route, &request.get_route()) else {
            continue;
        };
        for endpoint in &endpoints {
            request.set_url_params(args.clone());
            request.set_attributes(Some(endpoint.clone()));
        }
        data = server
            .get_data_for_route(ctx, &route, &endpoints, "help")
            .unwrap_or(Value::Null);
        response.set_matched_route(&route);
        break;
    }
    response.set_data(data);
    Some(response)
}

/// `rest_send_allow_header( $response, $server, $request )`.
pub fn rest_send_allow_header(
    ctx: &Ctx,
    mut response: RestResponse,
    server: &RestServer,
    request: &RestRequest,
) -> RfResult<RestResponse> {
    let matched = response.get_matched_route().to_string();
    if matched.is_empty() {
        return Ok(response);
    }
    let routes = server.get_routes(ctx, "");
    let mut allowed: indexmap::IndexMap<String, bool> = indexmap::IndexMap::new();
    if let Some(handlers) = routes.get(&matched) {
        for h in handlers {
            for m in h.methods.keys() {
                let ok = match &h.permission_callback {
                    Some(p) => match p(ctx, request) {
                        Ok(b) => b,
                        Err(RfError::Wp(_)) => false,
                        Err(other) => return Err(other),
                    },
                    None => true,
                };
                allowed.insert(m.clone(), ok);
            }
        }
    }
    let list: Vec<String> = allowed
        .into_iter()
        .filter(|(_, v)| *v)
        .map(|(k, _)| k.to_ascii_uppercase())
        .collect();
    if !list.is_empty() {
        response.header("Allow", list.join(", "), true);
    }
    Ok(response)
}

/// `_rest_array_intersect_key_recursive( $array1, $array2 )`.
fn rest_array_intersect_key_recursive(a: &Value, keys: &Map<String, Value>) -> Value {
    if !matches!(a, Value::Object(_) | Value::Array(_)) {
        return Value::Null;
    }
    let mut out = Map::new();
    for (k, v) in to_map(a) {
        let Some(sub) = keys.get(&k) else { continue };
        if matches!(v, Value::Object(_) | Value::Array(_))
            && let Value::Object(sm) = sub
        {
            out.insert(k, rest_array_intersect_key_recursive(&v, sm));
        } else {
            out.insert(k, v);
        }
    }
    if out.is_empty() {
        return json!([]);
    }
    if matches!(a, Value::Array(_)) && crate::util::wp_is_numeric_array(&Value::Object(out.clone()))
    {
        return Value::Object(out);
    }
    Value::Object(out)
}

/// `rest_filter_response_fields( $response, $server, $request )`.
pub fn rest_filter_response_fields(
    ctx: &Ctx,
    mut response: RestResponse,
    request: &RestRequest,
) -> RestResponse {
    let _ = ctx;
    let f = request.get_param("_fields");
    if f.is_null() || response.is_error() {
        return response;
    }
    let fields: Vec<String> = wp_parse_list(&f)
        .iter()
        .map(|v| to_php_string(v).trim().to_string())
        .collect();
    if fields.is_empty() {
        return response;
    }
    let mut keyed = Map::new();
    'outer: for field in &fields {
        let parts: Vec<&str> = field.split('.').collect();
        let mut path: Vec<&str> = Vec::new();
        for next in &parts[..parts.len() - 1] {
            // Skip any sub-properties if their parent prop is already marked for inclusion.
            let cur = get_path(&keyed, &path);
            if cur.and_then(|m| m.get(*next)) == Some(&Value::Bool(true)) {
                continue 'outer;
            }
            let m = get_path_mut(&mut keyed, &path);
            if !m.contains_key(*next) {
                m.insert((*next).to_string(), Value::Object(Map::new()));
            }
            path.push(next);
        }
        let last = parts[parts.len() - 1];
        get_path_mut(&mut keyed, &path).insert(last.to_string(), Value::Bool(true));
    }
    let data = response.get_data().clone();
    let new_data = if wp_is_numeric_array(&data) {
        Value::Array(
            array_values(&data)
                .iter()
                .map(|item| rest_array_intersect_key_recursive(item, &keyed))
                .collect(),
        )
    } else {
        rest_array_intersect_key_recursive(&data, &keyed)
    };
    response.set_data(new_data);
    response
}

fn get_path<'a>(m: &'a Map<String, Value>, path: &[&str]) -> Option<&'a Map<String, Value>> {
    let mut cur = m;
    for p in path {
        cur = cur.get(*p)?.as_object()?;
    }
    Some(cur)
}

fn get_path_mut<'a>(m: &'a mut Map<String, Value>, path: &[&str]) -> &'a mut Map<String, Value> {
    let mut cur = m;
    for p in path {
        let entry = cur
            .entry((*p).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        cur = entry.as_object_mut().expect("object");
    }
    cur
}

/// `rest_is_field_included( $field, $fields )`.
pub fn rest_is_field_included(field: &str, fields: &[String]) -> bool {
    if fields.iter().any(|f| f == field) {
        return true;
    }
    for accepted in fields {
        if accepted.starts_with(&format!("{field}.")) {
            return true;
        }
        if field.starts_with(&format!("{accepted}.")) {
            return true;
        }
    }
    false
}

/// `rest_output_link_wp_head()` (prints the `<link rel="https://api.w.org/">` tags).
pub fn rest_output_link_wp_head(ctx: &Ctx) {
    let api_root = rf_core::links::rest_url(ctx, "");
    if api_root.is_empty() {
        return;
    }
    ctx.echo(&format!(
        "<link rel=\"https://api.w.org/\" href=\"{}\" />",
        rf_formatting::escape::esc_url(ctx, &api_root)
    ));
    let resource = rest_get_queried_resource_route(ctx);
    if !resource.is_empty() {
        ctx.echo(&format!(
            "<link rel=\"alternate\" title=\"{}\" type=\"application/json\" href=\"{}\" />",
            crate::util::tr_x(ctx, "JSON", "REST API resource link name"),
            rf_formatting::escape::esc_url(ctx, &rf_core::links::rest_url(ctx, &resource))
        ));
    }
}

/// `rest_output_link_header()` (Link headers on front-end responses).
pub fn rest_output_link_header(ctx: &Ctx) {
    let api_root = rf_core::links::rest_url(ctx, "");
    if api_root.is_empty() {
        return;
    }
    ctx.add_header(
        "Link",
        &format!(
            "<{}>; rel=\"https://api.w.org/\"",
            rf_formatting::escape::sanitize_url(ctx, &api_root, None)
        ),
    );
    let resource = rest_get_queried_resource_route(ctx);
    if !resource.is_empty() {
        ctx.add_header(
            "Link",
            &format!(
                "<{}>; rel=\"alternate\"; title=\"{}\"; type=\"application/json\"",
                rf_formatting::escape::sanitize_url(
                    ctx,
                    &rf_core::links::rest_url(ctx, &resource),
                    None
                ),
                crate::util::tr_x(ctx, "JSON", "REST API resource link name")
            ),
        );
    }
}

/// `rest_output_rsd()`.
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

/// `rest_cookie_check_errors( $result )` (`rest_authentication_errors` @100).
pub fn rest_cookie_check_errors(ctx: &Ctx, result: Value) -> Value {
    if truthy(&result) {
        return result;
    }
    let status = ctx.st::<RestAuthStatus>().borrow().auth_cookie.clone();
    if status != Some(Value::Bool(true)) {
        // is_user_logged_in() → wp_get_current_user() (lazy after serve_request()).
        rest_redetermine_pending_user(ctx);
        if ctx.is_user_logged_in() {
            return result;
        }
    }
    let mut nonce: Option<String> = None;
    let req_nonce = ctx
        .req
        .post
        .get("_wpnonce")
        .or_else(|| ctx.req.get.get("_wpnonce"));
    if let Some(n) = req_nonce {
        nonce = Some(to_php_string(n));
    } else if let Some(h) = ctx.req.headers.get("x-wp-nonce") {
        nonce = Some(h.clone());
    }
    let Some(nonce) = nonce else {
        rf_auth::authenticate::wp_set_current_user(ctx, 0);
        return Value::Bool(true);
    };
    if rf_auth::nonces::wp_verify_nonce(ctx, &nonce, "wp_rest").is_none() {
        rf_core::hooks::add_filter(
            ctx,
            "rest_send_nocache_headers",
            "__return_true",
            20,
            |_, _, _| Value::Bool(true),
        );
        return rf_auth::users::wp_error_to_value(&WpError::with_data(
            "rest_cookie_invalid_nonce",
            tr(ctx, "Cookie check failed"),
            json!({"status": 403}),
        ));
    }
    let n = rf_auth::nonces::wp_create_nonce(ctx, "wp_rest");
    ctx.header("X-WP-Nonce", &n);
    Value::Bool(true)
}

/// `rest_cookie_collect_status()` (on `auth_cookie_*` actions).
pub fn rest_cookie_collect_status(ctx: &Ctx, action: &str) {
    let v = if action == "auth_cookie_valid" {
        Value::Bool(true)
    } else {
        Value::String(action.get(12..).unwrap_or("").to_string())
    };
    ctx.st::<RestAuthStatus>().borrow_mut().auth_cookie = Some(v);
}

/// `rest_application_password_collect_status( $user_or_error, $app_password )`.
pub fn rest_application_password_collect_status(
    ctx: &Ctx,
    user_or_error: Value,
    app_password: Option<&Value>,
) {
    let st = ctx.st::<RestAuthStatus>();
    let mut s = st.borrow_mut();
    s.app_password_status = Some(user_or_error);
    s.app_password_uuid = app_password
        .and_then(|a| a.get("uuid"))
        .filter(|v| truthy(v))
        .map(to_php_string);
}

/// `rest_get_authenticated_app_password()`.
pub fn rest_get_authenticated_app_password(ctx: &Ctx) -> Option<String> {
    ctx.st::<RestAuthStatus>()
        .borrow()
        .app_password_uuid
        .clone()
}

/// `rest_application_password_check_errors( $result )` (`rest_authentication_errors` @90).
pub fn rest_application_password_check_errors(ctx: &Ctx, result: Value) -> Value {
    if truthy(&result) {
        return result;
    }
    let status = ctx
        .st::<RestAuthStatus>()
        .borrow()
        .app_password_status
        .clone();
    let Some(status) = status else { return result };
    if let Some(mut e) = rf_auth::users::wp_error_from_value(&status) {
        let mut data = e.get_error_data(None).cloned().unwrap_or(json!({}));
        if !data.is_object() {
            data = json!({});
        }
        if data.get("status").is_none() {
            data["status"] = json!(401);
        }
        crate::util::wp_error_add_data(&mut e, data, None);
        return rf_auth::users::wp_error_to_value(&e);
    }
    if rf_auth::users::is_wp_user(&status) {
        return Value::Bool(true);
    }
    result
}

/// `rest_add_application_passwords_to_index( $response )`.
pub fn rest_add_application_passwords_to_index(ctx: &Ctx, response: &mut RestResponse) {
    if !rf_auth::app_passwords::wp_is_application_passwords_available(ctx) {
        return;
    }
    if let Value::Object(m) = &mut response.data {
        let mut auth = match m.get("authentication") {
            Some(Value::Object(a)) => a.clone(),
            _ => Map::new(),
        };
        auth.insert(
            "application-passwords".into(),
            json!({"endpoints": {"authorization": rf_core::links::admin_url(ctx, "authorize-application.php")}}),
        );
        m.insert("authentication".into(), Value::Object(auth));
    }
}

/// `rest_get_avatar_sizes()` (filter `rest_avatar_sizes`).
pub fn rest_get_avatar_sizes(ctx: &Ctx) -> Vec<i64> {
    let v = apply_filters(ctx, "rest_avatar_sizes", json!([24, 48, 96]), &[]);
    array_values(&v).iter().map(crate::util::int).collect()
}

/// `rest_get_avatar_urls( $id_or_email )`.
pub fn rest_get_avatar_urls(ctx: &Ctx, id_or_email: &crate::bridges::AvatarFor) -> Value {
    let mut urls = Map::new();
    for size in rest_get_avatar_sizes(ctx) {
        urls.insert(
            size.to_string(),
            match crate::bridges::get_avatar_url_opt(ctx, id_or_email, size) {
                Some(u) => Value::String(u),
                None => Value::Bool(false),
            },
        );
    }
    Value::Object(urls)
}

static DATE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\d{4}-\d{2}-\d{2}[Tt ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}(?::\d{2})?)?$")
        .unwrap()
});

/// `rest_parse_date( $date, $force_utc )`: a unix timestamp or `None` (`false`).
pub fn rest_parse_date(ctx: &Ctx, date: &str, force_utc: bool) -> Option<i64> {
    static TZ: Lazy<Regex> = Lazy::new(|| Regex::new(r"[+-]\d+:?\d+$").unwrap());
    let date = if force_utc {
        TZ.replace(date, "+00:00").into_owned()
    } else {
        date.to_string()
    };
    if !DATE_RE.is_match(&date) {
        return None;
    }
    rf_l10n::strtotime(&date, ctx.time())
}

/// `rest_parse_hex_color( $color )`.
pub fn rest_parse_hex_color(color: &str) -> Option<String> {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^#([A-Fa-f0-9]{3}){1,2}$").unwrap());
    RE.is_match(color).then(|| color.to_string())
}

/// `gmdate( 'Y-m-d H:i:s', $ts )`.
pub fn gmdate_mysql(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_default()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// `rest_get_date_with_gmt( $date, $is_utc )`: `(local, utc)` or `None`.
pub fn rest_get_date_with_gmt(ctx: &Ctx, date: &str, is_utc: bool) -> Option<(String, String)> {
    static TZ: Lazy<Regex> = Lazy::new(|| Regex::new(r"(Z|[+-]\d{2}(:\d{2})?)$").unwrap());
    let has_timezone = TZ.is_match(date);
    let ts = rest_parse_date(ctx, date, false)?;
    if !is_utc && !has_timezone {
        let local = gmdate_mysql(ts);
        let utc = rf_l10n::get_gmt_from_date(ctx, &local, "Y-m-d H:i:s");
        Some((local, utc))
    } else {
        let utc = gmdate_mysql(ts);
        let local = rf_l10n::get_date_from_gmt(ctx, &utc, "Y-m-d H:i:s");
        Some((local, utc))
    }
}

/// `rest_validate_request_arg( $value, $request, $param )`.
pub fn rest_validate_request_arg(
    ctx: &Ctx,
    value: &Value,
    request: &RestRequest,
    param: &str,
) -> Result<(), WpError> {
    let Some(args) = request.arg_schema(param) else {
        return Ok(());
    };
    crate::schema::rest_validate_value_from_schema_map(ctx, value, &args, param)
}

/// `rest_sanitize_request_arg( $value, $request, $param )`.
pub fn rest_sanitize_request_arg(
    ctx: &Ctx,
    value: &Value,
    request: &RestRequest,
    param: &str,
) -> Result<Value, WpError> {
    let Some(args) = request.arg_schema(param) else {
        return Ok(value.clone());
    };
    crate::schema::rest_sanitize_value_from_schema_map(ctx, value, &args, param)
}

/// `rest_parse_request_arg( $value, $request, $param )`.
pub fn rest_parse_request_arg(
    ctx: &Ctx,
    value: &Value,
    request: &RestRequest,
    param: &str,
) -> Result<Value, WpError> {
    rest_validate_request_arg(ctx, value, request, param)?;
    rest_sanitize_request_arg(ctx, value, request, param)
}

/// `rest_is_ip_address( $ip )`.
pub fn rest_is_ip_address(ip: &str) -> Option<String> {
    static V4: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"^(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)$").unwrap()
    });
    if V4.is_match(ip) || check_ipv6(ip) {
        Some(ip.to_string())
    } else {
        None
    }
}

/// `WpOrg\Requests\Ipv6::check_ipv6()`.
fn check_ipv6(ip: &str) -> bool {
    // Uncompress `::`, then validate groups (the last may be an IPv4 address).
    let (ipv6, ipv4) = match ip.rfind(':') {
        Some(i) if ip[i + 1..].contains('.') => (&ip[..=i], Some(&ip[i + 1..])),
        _ => (ip, None),
    };
    if let Some(v4) = ipv4 {
        let parts: Vec<&str> = v4.split('.').collect();
        if parts.len() != 4
            || parts
                .iter()
                .any(|p| p.parse::<u16>().map_or(true, |n| n > 255) || p.is_empty())
        {
            return false;
        }
    }
    let ipv6 = if ipv4.is_some() {
        ipv6.trim_end_matches(':').to_string() + if ipv6.ends_with("::") { ":" } else { "" }
    } else {
        ipv6.to_string()
    };
    let max_groups = if ipv4.is_some() { 6 } else { 8 };
    let groups: Vec<&str>;
    let expanded: String;
    if let Some(pos) = ipv6.find("::") {
        if ipv6[pos + 2..].contains("::") {
            return false;
        }
        let left: Vec<&str> = if pos == 0 {
            vec![]
        } else {
            ipv6[..pos].split(':').collect()
        };
        let right: Vec<&str> = if pos + 2 >= ipv6.len() {
            vec![]
        } else {
            ipv6[pos + 2..].split(':').collect()
        };
        if left.len() + right.len() >= max_groups {
            return false;
        }
        let fill = max_groups - left.len() - right.len();
        let mut all: Vec<String> = left.iter().map(|s| s.to_string()).collect();
        all.extend(std::iter::repeat_n("0".to_string(), fill));
        all.extend(right.iter().map(|s| s.to_string()));
        expanded = all.join(":");
        groups = expanded.split(':').collect();
    } else {
        groups = ipv6.split(':').collect();
    }
    groups.len() == max_groups
        && groups
            .iter()
            .all(|g| !g.is_empty() && g.len() <= 4 && g.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// `rest_parse_embed_param( $embed )`.
pub fn rest_parse_embed_param(embed: &Value) -> Embed {
    if !truthy(embed) || *embed == json!("true") || *embed == json!("1") {
        return Embed::All;
    }
    let rels: Vec<String> = wp_parse_list(embed).iter().map(to_php_string).collect();
    if rels.is_empty() {
        return Embed::All;
    }
    Embed::Rels(rels)
}

/// `rest_get_route_for_post( $post )`.
pub fn rest_get_route_for_post(ctx: &Ctx, post_id: u64) -> String {
    let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id) else {
        return String::new();
    };
    rest_get_route_for_post_obj(ctx, &post)
}

/// `rest_get_route_for_post( $post )` with a loaded post.
pub fn rest_get_route_for_post_obj(ctx: &Ctx, post: &rf_models::Post) -> String {
    let base = rest_get_route_for_post_type_items(ctx, &post.post_type);
    if base.is_empty() {
        return String::new();
    }
    let route = format!("{base}/{}", post.id);
    if has_filter(ctx, "rest_route_for_post") {
        return apply_filters_str(
            ctx,
            "rest_route_for_post",
            route,
            &[crate::util::post_hook_value(post)],
        );
    }
    route
}

/// `rest_get_route_for_post_type_items( $post_type )`.
pub fn rest_get_route_for_post_type_items(ctx: &Ctx, post_type: &str) -> String {
    let Some(pt) = rf_models::post_types::get_post_type_object(ctx, post_type) else {
        return String::new();
    };
    if !pt.show_in_rest {
        return String::new();
    }
    let ns = if pt.rest_namespace.is_empty() {
        "wp/v2".to_string()
    } else {
        pt.rest_namespace.clone()
    };
    let base = if pt.rest_base.is_empty() {
        pt.name.clone()
    } else {
        pt.rest_base.clone()
    };
    let route = format!("/{ns}/{base}");
    if has_filter(ctx, "rest_route_for_post_type_items") {
        return apply_filters_str(
            ctx,
            "rest_route_for_post_type_items",
            route,
            &[pt.to_value()],
        );
    }
    route
}

/// `rest_get_route_for_term( $term )`.
pub fn rest_get_route_for_term(ctx: &Ctx, term_id: u64) -> String {
    let Ok(Some(term)) = rf_models::terms::get_term(ctx, term_id, "") else {
        return String::new();
    };
    let base = rest_get_route_for_taxonomy_items(ctx, &term.taxonomy);
    if base.is_empty() {
        return String::new();
    }
    let route = format!("{base}/{}", term.term_id);
    if has_filter(ctx, "rest_route_for_term") {
        return apply_filters_str(
            ctx,
            "rest_route_for_term",
            route,
            &[crate::util::term_hook_value(&term)],
        );
    }
    route
}

/// `rest_get_route_for_taxonomy_items( $taxonomy )`.
pub fn rest_get_route_for_taxonomy_items(ctx: &Ctx, taxonomy: &str) -> String {
    let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, taxonomy) else {
        return String::new();
    };
    if !tax.show_in_rest {
        return String::new();
    }
    let ns = if tax.rest_namespace.is_empty() {
        "wp/v2".to_string()
    } else {
        tax.rest_namespace.clone()
    };
    let base = if tax.rest_base.is_empty() {
        tax.name.clone()
    } else {
        tax.rest_base.clone()
    };
    let route = format!("/{ns}/{base}");
    if has_filter(ctx, "rest_route_for_taxonomy_items") {
        return apply_filters_str(
            ctx,
            "rest_route_for_taxonomy_items",
            route,
            &[rf_models::taxonomies::taxonomy_to_value(&tax)],
        );
    }
    route
}

/// `rest_get_queried_resource_route()` (the queried object comes from the
/// [`crate::bridges::RestBridges::queried_object`] slot).
pub fn rest_get_queried_resource_route(ctx: &Ctx) -> String {
    use crate::bridges::QueriedObject;
    let route = match crate::bridges::queried_object(ctx) {
        QueriedObject::Post(id) => rest_get_route_for_post(ctx, id),
        QueriedObject::Term(id) => rest_get_route_for_term(ctx, id),
        QueriedObject::Author(id) => format!("/wp/v2/users/{id}"),
        QueriedObject::None => String::new(),
    };
    apply_filters_str(ctx, "rest_queried_resource_route", route, &[])
}

/// `wp_is_rest_endpoint()`.
pub fn wp_is_rest_endpoint(ctx: &Ctx) -> bool {
    let mut is = rf_auth::request::wp_is_serving_rest_request(ctx);
    if !is {
        is = rest_get_server_if_exists(ctx).is_some_and(|s| s.is_dispatching());
    }
    rf_core::hooks::apply_filters_bool(ctx, "wp_is_rest_endpoint", is, &[])
}

/// `rest_preload_api_request( $memo, $path )`. `path` is a path string or
/// `[path, method]`.
pub fn rest_preload_api_request(ctx: &Ctx, memo: Value, path: &Value) -> RfResult<Value> {
    let mut memo = if memo.is_object() || memo.is_array() {
        to_map(&memo)
    } else {
        Map::new()
    };
    if !truthy(path) {
        return Ok(Value::Object(memo));
    }
    let mut method = "GET".to_string();
    let mut path_s = to_php_string(path);
    if let Value::Array(a) = path
        && a.len() == 2
    {
        method = to_php_string(&a[1]);
        path_s = to_php_string(&a[0]);
        if method != "GET" && method != "OPTIONS" {
            method = "GET".into();
        }
    }
    let mut path_s = rf_core::util::untrailingslashit(&path_s);
    if path_s.is_empty() {
        path_s = "/".into();
    }
    let (p, q) = match path_s.split_once('?') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (path_s.clone(), None),
    };
    let mut p_path = p.clone();
    if !p_path.is_empty() && p_path != "/" {
        p_path = rf_core::util::untrailingslashit(&p_path);
        path_s = if path_s.contains('?') {
            format!("{p_path}?{}", q.clone().unwrap_or_default())
        } else {
            p_path.clone()
        };
    }
    let request = RestRequest::new(&method, &p_path);
    if let Some(q) = q.as_ref().filter(|q| !q.is_empty()) {
        request.set_query_params(to_map(&rf_core::http::parse_str(q)));
    }
    let response = rest_do_request(ctx, &request)?;
    if response.status == 200 {
        let server = rest_get_server(ctx);
        let response = server.post_dispatch(ctx, response, &request)?;
        let embed = if request.has_param("_embed") {
            rest_parse_embed_param(&request.get_param("_embed"))
        } else {
            Embed::None
        };
        let data = server.response_to_data(ctx, &response, &embed)?;
        let data = match data {
            Value::Object(_) | Value::Array(_) => data,
            Value::Null => json!([]),
            other => json!([other]),
        };
        let headers: Map<String, Value> = response
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let entry = json!({"body": data, "headers": if headers.is_empty() { json!([]) } else { Value::Object(headers) }});
        if method == "OPTIONS" {
            let mut o = memo.get("OPTIONS").map(to_map).unwrap_or_default();
            o.insert(path_s, entry);
            memo.insert("OPTIONS".into(), Value::Object(o));
        } else {
            memo.insert(path_s, entry);
        }
    }
    Ok(Value::Object(memo))
}

/// The REST route requested by the current HTTP request (`$wp->query_vars['rest_route']`):
/// `$_POST` / `$_GET` `rest_route`, or the path under `/<prefix>/` (or
/// `/index.php/<prefix>/`) when pretty permalinks are enabled.
pub fn rest_route_from_request(ctx: &Ctx) -> Option<Value> {
    if let Some(v) = ctx
        .req
        .post
        .get("rest_route")
        .or_else(|| ctx.req.get.get("rest_route"))
    {
        return Some(v.clone());
    }
    if rf_core::options::get_option_str(ctx, "permalink_structure").is_empty() {
        return None;
    }
    let home_path = rf_core::links::home_path(ctx);
    let home_path = home_path.trim_end_matches('/');
    let path = rf_core::util::urldecode(&ctx.req.path);
    let rel = path
        .strip_prefix(home_path)
        .unwrap_or(&path)
        .trim_start_matches('/');
    let rel = rel.strip_prefix("index.php/").unwrap_or(rel);
    let prefix = rf_core::links::rest_url_prefix(ctx);
    let rest = rel.strip_prefix(prefix.as_str())?;
    if rest.is_empty() || rest == "/" {
        return Some(json!("/"));
    }
    if !rest.starts_with('/') {
        return None;
    }
    Some(json!(rest))
}

/// `rest_api_loaded()`: serve the REST request if the current HTTP request is one.
/// Returns the complete HTTP response (`die()`), or `None` when not a REST request.
pub fn rest_api_loaded(ctx: &Ctx) -> RfResult<Option<Response>> {
    let Some(route) = rest_route_from_request(ctx) else {
        return Ok(None);
    };
    if !truthy(&route) || ctx.is_admin() {
        return Ok(None);
    }
    if rest_get_server_if_exists(ctx).is_some_and(|s| s.is_dispatching()) {
        return Ok(None);
    }
    let Value::String(route) = route else {
        let e = WpError::with_data(
            "rest_path_invalid_type",
            tr(ctx, "The REST route parameter must be a string."),
            json!({"status": 400}),
        );
        return Err(rf_auth::die::wp_die(ctx, e, "", 400u16));
    };
    let mut route = rf_core::util::untrailingslashit(&route);
    if route.is_empty() {
        route = "/".into();
    }
    serve_request(ctx, &route).map(Some)
}

/// Serve `route` as a REST request (front controller entry): sets `REST_REQUEST`, builds
/// the server, runs `serve_request()` and returns the finished HTTP response.
pub fn serve_request(ctx: &Ctx, route: &str) -> RfResult<Response> {
    // WordPress always determines the current user during `init` (e.g. `kses_init()`),
    // i.e. before `REST_REQUEST` is defined in `parse_request` (rf-auth would otherwise
    // guess "REST" from the URL and apply application passwords already).
    if ctx.current_user_id_if_set().is_none() {
        rf_auth::request::update_request_flags(ctx, |f| f.rest_request = Some(false));
        ctx.current_user_id();
    }
    ctx.env_mut().rest_request = true;
    rf_auth::request::update_request_flags(ctx, |f| f.rest_request = Some(true));
    let server = rest_get_server(ctx);
    match server.serve_request(ctx, Some(route)) {
        Ok(_) => {}
        Err(RfError::Halt(r)) => return Ok(*r),
        Err(e) => return Err(e),
    }
    let body = ctx.take_output();
    let mut resp = Response::new(200);
    resp.body = body.into_bytes();
    Ok(ctx.finalize(resp))
}

/// `serve_request()` with an explicit method (for callers that build the route and method
/// themselves); the method replaces the HTTP method before the `_method` override.
pub fn serve_request_with_method(ctx: &Ctx, route: &str, method: &str) -> RfResult<Response> {
    if method.eq_ignore_ascii_case(&ctx.req.method) {
        return serve_request(ctx, route);
    }
    let mut req = ctx.req.clone();
    req.method = method.to_ascii_uppercase();
    let sub = Ctx::new(ctx.app.clone(), req);
    serve_request(&sub, route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_to_response() {
        let mut e = WpError::with_data("a", "A", json!({"status": 404}));
        e.add("b", "B", None);
        let r = rest_convert_error_to_response(&e);
        assert_eq!(r.status, 404);
        assert_eq!(
            r.data,
            json!({"code":"a","message":"A","data":{"status":404},"additional_errors":[{"code":"b","message":"B","data":null}]})
        );
        assert_eq!(
            rest_convert_error_to_response(&WpError::new("x", "X")).status,
            500
        );
    }

    #[test]
    fn fields_included() {
        let f = vec!["a.b".to_string(), "c".to_string()];
        assert!(rest_is_field_included("a", &f));
        assert!(rest_is_field_included("a.b.c", &f));
        assert!(rest_is_field_included("c.d", &f));
        assert!(!rest_is_field_included("b", &f));
    }

    #[test]
    fn ip_and_colors() {
        assert!(rest_is_ip_address("127.0.0.1").is_some());
        assert!(rest_is_ip_address("::1").is_some());
        assert!(rest_is_ip_address("2001:db8::ff00:42:8329").is_some());
        assert!(rest_is_ip_address("::ffff:192.0.2.128").is_some());
        assert!(rest_is_ip_address("1:2:3:4:5:6:7:8:9").is_none());
        assert!(rest_is_ip_address("300.1.1.1").is_none());
        assert!(rest_parse_hex_color("#fff").is_some());
        assert!(rest_parse_hex_color("#ffff").is_none());
    }

    #[test]
    fn embed_param() {
        assert_eq!(rest_parse_embed_param(&json!("")), Embed::All);
        assert_eq!(rest_parse_embed_param(&json!("1")), Embed::All);
        assert_eq!(
            rest_parse_embed_param(&json!("author,wp:term")),
            Embed::Rels(vec!["author".into(), "wp:term".into()])
        );
    }
}
