//! Small shared helpers for the controllers of this crate (route building, errors,
//! capability checks), on top of rf-rest's `WP_REST_Controller` infrastructure.

use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_rest::api::{register_rest_route, rest_authorization_required_code};
use rf_rest::controller::RestController;
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{RestArg, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use std::rc::Rc;

pub use rf_rest::controller::{context_of, rest_error, wp_err};
pub use rf_rest::util::tr;

/// `__( $text )`.
pub fn t(ctx: &Ctx, s: &str) -> String {
    tr(ctx, s)
}

/// `_x( $text, $context )`.
pub fn tx(ctx: &Ctx, s: &str, context: &str) -> String {
    rf_l10n::_x(ctx, s, context, "default")
}

/// `'schema' => array( $this, 'get_item_schema' )`.
pub fn item_schema_cb<C: RestController + 'static>(c: &Rc<C>) -> SchemaCallback {
    let c = c.clone();
    Rc::new(move |ctx: &Ctx| c.get_item_schema(ctx))
}

/// `'schema' => array( $this, 'get_public_item_schema' )`.
pub fn public_schema_cb<C: RestController + 'static>(c: &Rc<C>) -> SchemaCallback {
    let c = c.clone();
    Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx))
}

/// An endpoint with a callback and a permission callback bound to a controller.
pub fn ep<C: 'static>(
    c: &Rc<C>,
    methods: &str,
    cb: fn(&C, &Ctx, &RestRequest) -> RfResult<RestResponse>,
    perm: fn(&C, &Ctx, &RestRequest) -> RfResult<bool>,
) -> RestEndpoint {
    let (c1, c2) = (c.clone(), c.clone());
    RestEndpoint::new(methods)
        .callback(move |ctx, r| cb(&c1, ctx, r))
        .permission(move |ctx, r| perm(&c2, ctx, r))
}

/// `register_rest_route( $namespace, $route, $args )`.
pub fn route(ctx: &Ctx, namespace: &str, path: &str, args: RouteArgs) {
    register_rest_route(ctx, namespace, path, args, false);
}

/// Route-level `args` from a PHP-style map.
pub fn route_args(endpoints: Vec<RestEndpoint>, args: Value, schema: Option<SchemaCallback>) -> RouteArgs {
    let mut ra = RouteArgs::new(endpoints);
    ra.args = args_from_value(&args, None);
    if let Some(s) = schema {
        ra = ra.schema_rc(s);
    }
    ra
}

/// Endpoint args from a PHP-style map.
pub fn args(v: Value) -> indexmap::IndexMap<String, RestArg> {
    args_from_value(&v, None)
}

/// `rest_authorization_required_code()`.
pub fn auth_code(ctx: &Ctx) -> u16 {
    rest_authorization_required_code(ctx)
}

/// `current_user_can( $cap, ...$args )`.
pub fn can(ctx: &Ctx, cap: &str) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[])
}

/// `current_user_can( $cap, $id )`.
pub fn can_id(ctx: &Ctx, cap: &str, id: u64) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[json!(id)])
}

/// `Err( new WP_Error( $code, $message, array( 'status' => $status ) ) )`.
pub fn err<T>(code: &str, message: String, status: u16) -> RfResult<T> {
    rest_error(code, message, status)
}

/// A `WP_Error` with a status.
pub fn wp_error(code: &str, message: String, status: u16) -> WpError {
    WpError::with_data(code, message, json!({"status": status}))
}

/// `rest_is_field_included( $field, $fields )`.
pub fn inc(fields: &[String], field: &str) -> bool {
    rf_rest::api::rest_is_field_included(field, fields)
}

/// Set `$data[ $a ][ $b ] = $v`.
pub fn set2(data: &mut Map<String, Value>, a: &str, b: &str, v: Value) {
    let e = data.entry(a.to_string()).or_insert_with(|| json!({}));
    if !e.is_object() {
        *e = json!({});
    }
    if let Value::Object(m) = e {
        m.insert(b.to_string(), v);
    }
}

/// `rest_url( $path )`.
pub fn rest_url(ctx: &Ctx, path: &str) -> String {
    rf_core::links::rest_url(ctx, path)
}

/// A `_links` entry `array( 'href' => $href )`.
pub fn link(href: String) -> Value {
    json!({ "href": href })
}

/// `apply_filters( $hook, $response, $item, $request )` for `rest_prepare_*` filters
/// (only run when a callback is attached).
pub fn filter_response(ctx: &Ctx, hook: &str, response: RestResponse, item: Value, request: &RestRequest) -> RestResponse {
    if !rf_core::hooks::has_filter(ctx, hook) {
        return response;
    }
    let v = rf_core::hooks::apply_filters(ctx, hook, response.to_value(), &[item, request.summary_value()]);
    RestResponse::from_value(v)
}

/// A request param as a PHP string.
pub fn param(request: &RestRequest, key: &str) -> String {
    to_php_string(&request.get_param(key))
}

/// `! empty( $request[ $key ] )`.
pub fn param_set(request: &RestRequest, key: &str) -> bool {
    truthy(&request.get_param(key))
}

/// `get_post_types( array( 'show_in_rest' => true ), 'objects' )` any `edit_posts` cap.
pub fn can_edit_any_rest_post_type(ctx: &Ctx) -> bool {
    rf_models::post_types::get_post_types_objects(ctx, &json!({"show_in_rest": true}), "and")
        .iter()
        .any(|t| rf_models::capabilities::current_user_can(ctx, t.cap_of("edit_posts"), &[]))
}

/// `rest_ensure_response( $data )` with the given status.
pub fn response(data: Value, status: u16) -> RestResponse {
    RestResponse::with_status(data, status)
}

/// `(object) array()` / empty PHP array serialised as `[]`.
pub fn empty_list() -> Value {
    Value::Array(Vec::new())
}

/// A PHP array that JSON-encodes as `{}` when non-empty and `[]` when empty.
pub fn map_or_list(m: Map<String, Value>) -> Value {
    if m.is_empty() { Value::Array(Vec::new()) } else { Value::Object(m) }
}

/// A literal PHP schema/args array given as JSON, with every string `description` (and
/// the `title` of `links` entries) run through `__()`, as the PHP source does.
pub fn jschema(ctx: &Ctx, raw: &str) -> Value {
    let mut v: Value = serde_json::from_str(raw).expect("valid schema JSON");
    translate_descriptions(ctx, &mut v);
    v
}

fn translate_descriptions(ctx: &Ctx, v: &mut Value) {
    match v {
        Value::Object(m) => {
            let is_link = m.contains_key("rel");
            for (k, x) in m.iter_mut() {
                if (k == "description" || (is_link && k == "title"))
                    && let Value::String(s) = x
                {
                    *s = t(ctx, s);
                } else {
                    translate_descriptions(ctx, x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| translate_descriptions(ctx, x)),
        _ => {}
    }
}

/// `$data` as a JSON object map.
pub fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// Run a parent controller callback with temporarily changed request params (`Some`:
/// `set_param()`, `None`: `unset_param()`), then restore the request.
///
/// The parent builds its pagination `Link` header from the (changed) query params; every
/// link is rebuilt like `add_query_arg( 'page', $n, add_query_arg( urlencode_deep(
/// $request->get_query_params() ), $base ) )` with the original params, so the header is
/// the one PHP sends (the subclass overrides the PHP parent calls internally).
pub fn with_params(request: &RestRequest, changes: &[(&str, Option<Value>)], parent: impl FnOnce() -> RfResult<RestResponse>) -> RfResult<RestResponse> {
    let (query, body, url, defaults) = (request.get_query_params(), request.get_body_params(), request.get_url_params(), request.get_default_params());
    for (k, v) in changes {
        match v {
            Some(v) => request.set_param(k, v.clone()),
            None => request.unset_param(k),
        }
    }
    let changed = request.get_query_params();
    let res = parent();
    request.set_query_params(query.clone());
    request.set_body_params(body);
    request.set_url_params(url);
    request.set_default_params(defaults);
    let mut res = res?;
    if changed != query
        && let Some(link) = res.headers.get("Link").map(to_php_string)
    {
        static LINK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"<([^>]*)>").expect("regex"));
        let fixed = LINK.replace_all(&link, |c: &regex::Captures| format!("<{}>", relink(&c[1], &query))).into_owned();
        res.headers.insert("Link".into(), Value::String(fixed));
    }
    Ok(res)
}

/// A pagination link built from the `changed` query params, rebuilt from `original`:
/// `$base` is the link without its query args (only `rest_route`, which `rest_url()` adds
/// with plain permalinks, belongs to it).
fn relink(url: &str, original: &Map<String, Value>) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut page = None;
    let mut kept = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        match rf_core::util::urldecode(raw_key).as_str() {
            "page" => page = Some(rf_core::util::urldecode(raw_value)),
            "rest_route" => kept.push(pair),
            _ => {}
        }
    }
    let base = if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) };
    let enc = rf_rest::util::to_map(&rf_rest::util::urlencode_deep(&Value::Object(original.clone())));
    let base = rf_rest::util::add_query_args(&enc, &base);
    match page {
        Some(p) => rf_rest::util::add_query_arg("page", &p, &base),
        None => base,
    }
}
