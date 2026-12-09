//! `WP_REST_Server` (wp-includes/rest-api/class-wp-rest-server.php).
//!
//! One server exists per request (PHP `$wp_rest_server`), created lazily by
//! [`crate::api::rest_get_server`], which then fires `rest_api_init` so routes can be
//! registered. Route handlers are Rust closures ([`RestEndpoint`]); arguments are described
//! with PHP-style schema maps ([`RestArg`]) whose `validate_callback` / `sanitize_callback`
//! are either names (resolved by [`call_arg_callback`]) or closures.

use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::util::{array_values, is_array, to_map, tr, wp_is_numeric_array, wp_parse_list};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// `WP_REST_Server::READABLE`.
pub const READABLE: &str = "GET";
/// `WP_REST_Server::CREATABLE`.
pub const CREATABLE: &str = "POST";
/// `WP_REST_Server::EDITABLE`.
pub const EDITABLE: &str = "POST, PUT, PATCH";
/// `WP_REST_Server::DELETABLE`.
pub const DELETABLE: &str = "DELETE";
/// `WP_REST_Server::ALLMETHODS`.
pub const ALLMETHODS: &str = "GET, POST, PUT, PATCH, DELETE";

/// A route callback. `Err(RfError::Wp(e))` is a returned `WP_Error`.
pub type RestCallback = Rc<dyn Fn(&Ctx, &RestRequest) -> RfResult<RestResponse>>;
/// A permission callback: `Ok(true)` allows, `Ok(false)` (PHP `false`/`null`) forbids,
/// `Err(RfError::Wp(e))` returns that error.
pub type PermissionCallback = Rc<dyn Fn(&Ctx, &RestRequest) -> RfResult<bool>>;
/// An argument `validate_callback` / `sanitize_callback`: `($value, $request, $param)`.
/// Validation results: `Ok(Value::Bool(false))` = invalid, `Err(RfError::Wp)` = error,
/// anything else = valid. Sanitization returns the new value.
pub type ArgCallback = Rc<dyn Fn(&Ctx, &Value, &RestRequest, &str) -> RfResult<Value>>;
/// A route `schema` callback (`get_public_item_schema`).
pub type SchemaCallback = Rc<dyn Fn(&Ctx) -> Value>;
/// A handler-level `validate_callback` (`$request` → bool / WP_Error).
pub type RequestValidateCallback = Rc<dyn Fn(&Ctx, &RestRequest) -> RfResult<bool>>;

/// A boot-time named argument callback (thread-safe) for custom callback names used in
/// arg maps, e.g. `"my_plugin_sanitize"`.
pub type NamedArgCallback =
    Arc<dyn Fn(&Ctx, &Value, &RestRequest, &str) -> RfResult<Value> + Send + Sync>;

/// Boot registry of named argument callbacks (PHP callables given by name). Built-ins
/// (`rest_validate_request_arg`, `absint`, ...) need no registration.
#[derive(Default)]
pub struct ArgCallbackRegistry {
    pub callbacks: HashMap<String, NamedArgCallback>,
}

impl ArgCallbackRegistry {
    /// Register a named callback.
    pub fn register(&mut self, name: &str, f: NamedArgCallback) {
        self.callbacks.insert(name.to_string(), f);
    }
}

/// A `validate_callback` / `sanitize_callback` entry of an argument.
#[derive(Clone, Default)]
pub enum CallbackSpec {
    /// The key is absent (`! array_key_exists()`).
    #[default]
    Unset,
    /// Present but empty (`null` / `false` / `''`).
    Null,
    /// A callable given by name.
    Named(String),
    /// A closure.
    Func(ArgCallback),
}

impl CallbackSpec {
    fn from_value(
        v: &Value,
        resolver: Option<&dyn Fn(&str) -> Option<ArgCallback>>,
    ) -> CallbackSpec {
        match v {
            Value::String(s) if !s.is_empty() => {
                if let Some(r) = resolver
                    && let Some(f) = r(s)
                {
                    return CallbackSpec::Func(f);
                }
                CallbackSpec::Named(s.clone())
            }
            _ if !truthy(v) => CallbackSpec::Null,
            // Array callables (`array( $this, 'method' )`) given as ["Class", "method"].
            Value::Array(a) if a.len() == 2 => {
                let name = format!("{}::{}", to_php_string(&a[0]), to_php_string(&a[1]));
                if let Some(r) = resolver
                    && let Some(f) = r(&name)
                {
                    return CallbackSpec::Func(f);
                }
                CallbackSpec::Named(name)
            }
            _ => CallbackSpec::Null,
        }
    }

    fn is_set(&self) -> bool {
        matches!(self, CallbackSpec::Named(_) | CallbackSpec::Func(_))
    }

    /// The name used when exporting the arg to hook values.
    fn as_value(&self) -> Option<Value> {
        match self {
            CallbackSpec::Unset => None,
            CallbackSpec::Null => Some(Value::Null),
            CallbackSpec::Named(n) => Some(Value::String(n.clone())),
            CallbackSpec::Func(_) => Some(Value::String("__closure".into())),
        }
    }
}

/// One registered argument of an endpoint (`$handler['args'][$key]`).
#[derive(Clone, Default)]
pub struct RestArg {
    /// Every key but the callbacks (`type`, `default`, `required`, `enum`, ...).
    pub schema: Map<String, Value>,
    pub validate_callback: CallbackSpec,
    pub sanitize_callback: CallbackSpec,
}

impl RestArg {
    /// An argument from a PHP-style map; callback names stay names.
    pub fn new(v: Value) -> RestArg {
        RestArg::from_value(&v, None)
    }

    /// An argument from a PHP-style map, resolving callback names with `resolver`.
    pub fn from_value(
        v: &Value,
        resolver: Option<&dyn Fn(&str) -> Option<ArgCallback>>,
    ) -> RestArg {
        let mut schema = to_map(v);
        let validate = schema.shift_remove("validate_callback");
        let sanitize = schema.shift_remove("sanitize_callback");
        RestArg {
            schema,
            validate_callback: validate
                .map(|v| CallbackSpec::from_value(&v, resolver))
                .unwrap_or_default(),
            sanitize_callback: sanitize
                .map(|v| CallbackSpec::from_value(&v, resolver))
                .unwrap_or_default(),
        }
    }

    /// Set a closure validate callback.
    pub fn validate_with(
        mut self,
        f: impl Fn(&Ctx, &Value, &RestRequest, &str) -> RfResult<Value> + 'static,
    ) -> Self {
        self.validate_callback = CallbackSpec::Func(Rc::new(f));
        self
    }

    /// Set a closure sanitize callback.
    pub fn sanitize_with(
        mut self,
        f: impl Fn(&Ctx, &Value, &RestRequest, &str) -> RfResult<Value> + 'static,
    ) -> Self {
        self.sanitize_callback = CallbackSpec::Func(Rc::new(f));
        self
    }

    /// The sanitize callback `sanitize_params()` uses: the explicit one, or
    /// `rest_parse_request_arg` when the key is absent and the arg has a type.
    pub fn effective_sanitize_callback(&self) -> Option<CallbackSpec> {
        match &self.sanitize_callback {
            CallbackSpec::Unset => {
                if self.schema.get("type").is_some_and(truthy) {
                    Some(CallbackSpec::Named("rest_parse_request_arg".into()))
                } else {
                    None
                }
            }
            s if s.is_set() => Some(s.clone()),
            _ => None,
        }
    }

    /// The validate callback `has_valid_params()` uses (`isset( $arg['validate_callback'] )`).
    pub fn validate_callback_spec(&self) -> Option<CallbackSpec> {
        self.validate_callback
            .is_set()
            .then(|| self.validate_callback.clone())
    }

    /// The argument as a PHP-style map (callback names included; closures as `"__closure"`).
    pub fn to_value(&self) -> Value {
        let mut m = self.schema.clone();
        if let Some(v) = self.validate_callback.as_value() {
            m.insert("validate_callback".into(), v);
        }
        if let Some(v) = self.sanitize_callback.as_value() {
            m.insert("sanitize_callback".into(), v);
        }
        Value::Object(m)
    }
}

/// Build endpoint args from a PHP-style `array( $key => array( ... ) )` map.
pub fn args_from_value(
    v: &Value,
    resolver: Option<&dyn Fn(&str) -> Option<ArgCallback>>,
) -> IndexMap<String, RestArg> {
    to_map(v)
        .into_iter()
        .map(|(k, a)| (k, RestArg::from_value(&a, resolver)))
        .collect()
}

/// Call an argument callback (`call_user_func( $callback, $value, $request, $param )`).
pub fn call_arg_callback(
    ctx: &Ctx,
    spec: &CallbackSpec,
    value: &Value,
    req: &RestRequest,
    key: &str,
) -> RfResult<Value> {
    match spec {
        CallbackSpec::Func(f) => f(ctx, value, req, key),
        CallbackSpec::Named(name) => call_named_arg_callback(ctx, name, value, req, key),
        _ => Ok(value.clone()),
    }
}

fn wp(e: WpError) -> RfError {
    RfError::Wp(Box::new(e))
}

/// Built-in named callbacks (PHP functions commonly used as arg callbacks).
fn call_named_arg_callback(
    ctx: &Ctx,
    name: &str,
    value: &Value,
    req: &RestRequest,
    key: &str,
) -> RfResult<Value> {
    if let Some(reg) = ctx.reg::<ArgCallbackRegistry>()
        && let Some(f) = reg.callbacks.get(name)
    {
        return f(ctx, value, req, key);
    }
    let s = || to_php_string(value);
    Ok(match name {
        "rest_validate_request_arg" => {
            match crate::api::rest_validate_request_arg(ctx, value, req, key) {
                Ok(()) => Value::Bool(true),
                Err(e) => return Err(wp(e)),
            }
        }
        "rest_sanitize_request_arg" => {
            crate::api::rest_sanitize_request_arg(ctx, value, req, key).map_err(wp)?
        }
        "rest_parse_request_arg" => {
            crate::api::rest_parse_request_arg(ctx, value, req, key).map_err(wp)?
        }
        "absint" => json!(crate::util::absint(value)),
        "intval" => json!(crate::util::int(value)),
        "floatval" => crate::util::float_value(crate::util::float(value)),
        "boolval" => Value::Bool(truthy(value)),
        "rest_sanitize_boolean" => Value::Bool(crate::schema::rest_sanitize_boolean(value)),
        "rest_is_boolean" => Value::Bool(crate::schema::rest_is_boolean(value)),
        "is_numeric" => Value::Bool(crate::util::is_numeric(value)),
        "is_string" => Value::Bool(value.is_string()),
        "sanitize_key" => json!(rf_formatting::sanitize::sanitize_key(ctx, &s())),
        "sanitize_text_field" => json!(rf_formatting::sanitize::sanitize_text_field(ctx, &s())),
        "sanitize_textarea_field" => {
            json!(rf_formatting::sanitize::sanitize_textarea_field(ctx, &s()))
        }
        "sanitize_title" => json!(rf_formatting::sanitize::sanitize_title(
            ctx,
            &s(),
            "",
            "save"
        )),
        "sanitize_email" => json!(rf_formatting::sanitize::sanitize_email(ctx, &s())),
        "sanitize_user" => json!(rf_formatting::sanitize::sanitize_user(ctx, &s(), false)),
        "sanitize_hex_color" => rf_formatting::sanitize::sanitize_hex_color(&s())
            .map(Value::String)
            .unwrap_or(Value::Null),
        "esc_url_raw" | "sanitize_url" => {
            json!(rf_formatting::escape::sanitize_url(ctx, &s(), None))
        }
        "wp_parse_id_list" => json!(crate::util::wp_parse_id_list(value)),
        "wp_parse_slug_list" => json!(crate::util::wp_parse_slug_list(ctx, value)),
        "wp_parse_list" => Value::Array(wp_parse_list(value)),
        "trim" => json!(s().trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])),
        "strtolower" => json!(s().to_ascii_lowercase()),
        "__return_true" => Value::Bool(true),
        "__return_false" => Value::Bool(false),
        "wp_oembed_ensure_format" => crate::controllers::oembed::wp_oembed_ensure_format(value),
        other => {
            tracing::warn!("rf-rest: unknown arg callback {other}; value passed through");
            value.clone()
        }
    })
}

/// One handler of a route (`$this->endpoints[$route][$i]` after `get_routes()`
/// normalization).
#[derive(Clone)]
pub struct RestEndpoint {
    /// Upper-case methods (`$handler['methods'][$method] = true`).
    pub methods: IndexMap<String, bool>,
    pub callback: Option<RestCallback>,
    pub permission_callback: Option<PermissionCallback>,
    pub args: IndexMap<String, RestArg>,
    pub accept_json: bool,
    pub accept_raw: bool,
    pub show_in_index: bool,
    /// `allow_batch` (e.g. `{"v1": true}`), `None` = not set on the handler.
    pub allow_batch: Option<Value>,
    /// Handler-level `validate_callback` (`has_valid_params()`).
    pub validate_callback: Option<RequestValidateCallback>,
    /// Any other keys of the handler array.
    pub extra: Map<String, Value>,
}

impl std::fmt::Debug for RestEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestEndpoint")
            .field("methods", &self.methods)
            .field("args", &self.args.keys())
            .finish()
    }
}

/// Normalize a `methods` value (`'GET, POST'` or a list) to upper-case keys.
pub fn parse_methods(methods: &Value) -> IndexMap<String, bool> {
    let list: Vec<String> = match methods {
        Value::String(s) => s.split(',').map(str::to_string).collect(),
        Value::Array(_) | Value::Object(_) => {
            array_values(methods).iter().map(to_php_string).collect()
        }
        _ => Vec::new(),
    };
    list.into_iter()
        .map(|m| (m.trim().to_ascii_uppercase(), true))
        .collect()
}

impl RestEndpoint {
    /// A handler for `methods` (e.g. [`READABLE`], [`EDITABLE`]).
    pub fn new(methods: &str) -> RestEndpoint {
        RestEndpoint {
            methods: parse_methods(&Value::String(methods.to_string())),
            callback: None,
            permission_callback: None,
            args: IndexMap::new(),
            accept_json: false,
            accept_raw: false,
            show_in_index: true,
            allow_batch: None,
            validate_callback: None,
            extra: Map::new(),
        }
    }
    /// Set the callback.
    pub fn callback(
        mut self,
        f: impl Fn(&Ctx, &RestRequest) -> RfResult<RestResponse> + 'static,
    ) -> Self {
        self.callback = Some(Rc::new(f));
        self
    }
    /// Set the permission callback.
    pub fn permission(
        mut self,
        f: impl Fn(&Ctx, &RestRequest) -> RfResult<bool> + 'static,
    ) -> Self {
        self.permission_callback = Some(Rc::new(f));
        self
    }
    /// `'permission_callback' => '__return_true'`.
    pub fn public(self) -> Self {
        self.permission(|_, _| Ok(true))
    }
    /// Set the args.
    pub fn args(mut self, args: IndexMap<String, RestArg>) -> Self {
        self.args = args;
        self
    }
    /// Set the args from a PHP-style map.
    pub fn args_value(mut self, args: Value) -> Self {
        self.args = args_from_value(&args, None);
        self
    }
    /// Set `allow_batch`.
    pub fn allow_batch(mut self, v: Value) -> Self {
        self.allow_batch = Some(v);
        self
    }
    /// Set `show_in_index`.
    pub fn show_in_index(mut self, show: bool) -> Self {
        self.show_in_index = show;
        self
    }

    /// The handler as a hook value (`methods`, `args`, flags; callbacks omitted).
    pub fn to_value(&self) -> Value {
        let args: Map<String, Value> = self
            .args
            .iter()
            .map(|(k, a)| (k.clone(), a.to_value()))
            .collect();
        let mut m = Map::new();
        m.insert("methods".into(), json!(self.methods));
        m.insert("accept_json".into(), json!(self.accept_json));
        m.insert("accept_raw".into(), json!(self.accept_raw));
        m.insert("show_in_index".into(), json!(self.show_in_index));
        m.insert(
            "args".into(),
            if args.is_empty() {
                json!([])
            } else {
                Value::Object(args)
            },
        );
        if let Some(b) = &self.allow_batch {
            m.insert("allow_batch".into(), b.clone());
        }
        for (k, v) in &self.extra {
            m.insert(k.clone(), v.clone());
        }
        Value::Object(m)
    }
}

/// The arguments of `register_rest_route()`: one or more handlers plus route options.
#[derive(Clone, Default)]
pub struct RouteArgs {
    pub endpoints: Vec<RestEndpoint>,
    /// Common args merged under each handler's own (`$args['args']`).
    pub args: IndexMap<String, RestArg>,
    /// `schema` route option.
    pub schema: Option<SchemaCallback>,
    /// `allow_batch` route option.
    pub allow_batch: Option<Value>,
    /// Other route options.
    pub options: Map<String, Value>,
}

impl RouteArgs {
    /// Route args with the given handlers.
    pub fn new(endpoints: Vec<RestEndpoint>) -> RouteArgs {
        RouteArgs {
            endpoints,
            ..Default::default()
        }
    }
    /// Set the `schema` route option.
    pub fn schema(mut self, f: impl Fn(&Ctx) -> Value + 'static) -> Self {
        self.schema = Some(Rc::new(f));
        self
    }
    /// Set the `schema` route option from a shared callback.
    pub fn schema_rc(mut self, f: SchemaCallback) -> Self {
        self.schema = Some(f);
        self
    }
    /// Set the `allow_batch` route option.
    pub fn allow_batch(mut self, v: Value) -> Self {
        self.allow_batch = Some(v);
        self
    }
}

/// A registered route (`$this->endpoints[$route]` + `$this->route_options[$route]`).
#[derive(Clone, Default)]
pub struct RouteEntry {
    pub handlers: Vec<Rc<RestEndpoint>>,
    /// `namespace` option (`None` for the built-in `/` and `/batch/v1`).
    pub namespace: Option<String>,
    pub schema: Option<SchemaCallback>,
    pub allow_batch: Option<Value>,
    pub options: Map<String, Value>,
}

/// Routes as returned by `get_routes()`.
pub type Routes = IndexMap<String, Vec<Rc<RestEndpoint>>>;

static ROUTE_RE_CACHE: Lazy<Mutex<HashMap<String, Option<RouteRe>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

#[derive(Clone)]
enum RouteRe {
    Std(regex::Regex),
    Fancy(fancy_regex::Regex),
}

/// `preg_match( '@^' . $route . '$@i', $path, $matches )`: the named groups (PHP semantics:
/// unmatched groups before the last matched group are `''`, trailing ones are omitted), or
/// `None` when the route does not match.
pub fn match_route(route: &str, path: &str) -> Option<Map<String, Value>> {
    let re = {
        let mut cache = ROUTE_RE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(route.to_string())
            .or_insert_with(|| {
                let pat = format!("(?i)^{route}$");
                match regex::Regex::new(&pat) {
                    Ok(r) => Some(RouteRe::Std(r)),
                    Err(_) => fancy_regex::Regex::new(&pat).ok().map(RouteRe::Fancy),
                }
            })
            .clone()?
    };
    let mut groups: Vec<(Option<String>, Option<String>)> = Vec::new();
    match &re {
        RouteRe::Std(r) => {
            let caps = r.captures(path)?;
            for (i, name) in r.capture_names().enumerate().skip(1) {
                groups.push((
                    name.map(str::to_string),
                    caps.get(i).map(|m| m.as_str().to_string()),
                ));
            }
        }
        RouteRe::Fancy(r) => {
            let caps = r.captures(path).ok()??;
            for (i, name) in r.capture_names().enumerate().skip(1) {
                groups.push((
                    name.map(str::to_string),
                    caps.get(i).map(|m| m.as_str().to_string()),
                ));
            }
        }
    }
    let last = groups.iter().rposition(|(_, v)| v.is_some());
    let mut out = Map::new();
    if let Some(last) = last {
        for (name, v) in groups.into_iter().take(last + 1) {
            if let Some(n) = name {
                out.insert(n, Value::String(v.unwrap_or_default()));
            }
        }
    }
    Some(out)
}

/// `preg_replace( '#\(\?P<(\w+?)>.*?\)#', '{$1}', $route )`.
pub fn route_display(route: &str) -> String {
    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\(\?P<(\w+?)>.*?\)").unwrap());
    RE.replace_all(route, "{$1}").into_owned()
}

/// Hook ids of the core default filters that run natively (see `rest_api_default_filters`).
pub(crate) const NATIVE_FILTERS: [&str; 4] = [
    "rest_handle_options_request",
    "rest_send_allow_header",
    "rest_filter_response_fields",
    "rest_add_application_passwords_to_index",
];

/// Are there callbacks on `tag` other than the native core markers?
pub(crate) fn has_external_filter(ctx: &Ctx, tag: &str) -> bool {
    if !has_filter(ctx, tag) {
        return false;
    }
    ctx.hooks
        .borrow()
        .callback_ids(tag)
        .iter()
        .any(|(id, _)| !NATIVE_FILTERS.contains(&id.as_str()))
}

/// Is the native core filter `id` still hooked on `tag` (not removed by `remove_filter`)?
pub(crate) fn native_filter_active(ctx: &Ctx, tag: &str, id: &str) -> bool {
    rf_core::hooks::has_filter_id(ctx, tag, id).is_some()
}

/// The server placeholder passed to Value-based hooks.
pub fn server_hook_value() -> Value {
    json!({"__class": "WP_REST_Server"})
}

/// Convert a filter result to a response (`rest_ensure_response()` on a hook value).
pub fn response_from_hook_value(v: Value) -> Result<RestResponse, WpError> {
    if let Some(e) = rf_auth::users::wp_error_from_value(&v) {
        return Err(e);
    }
    Ok(RestResponse::from_value(v))
}

/// A result (response or WP_Error) as a hook value.
pub fn result_to_hook_value(r: &Result<RestResponse, WpError>) -> Value {
    match r {
        Ok(resp) => resp.to_value(),
        Err(e) => rf_auth::users::wp_error_to_value(e),
    }
}

/// Split an `RfResult<RestResponse>` into the PHP view (response or `WP_Error`), keeping
/// real failures as `Err`.
pub fn split_result(r: RfResult<RestResponse>) -> RfResult<Result<RestResponse, WpError>> {
    match r {
        Ok(resp) => Ok(Ok(resp)),
        Err(RfError::Wp(e)) => Ok(Err(*e)),
        Err(other) => Err(other),
    }
}

/// `WP_REST_Server`.
#[derive(Default)]
pub struct RestServer {
    namespaces: RefCell<IndexMap<String, IndexMap<String, bool>>>,
    endpoints: RefCell<IndexMap<String, RouteEntry>>,
    embed_cache: RefCell<Map<String, Value>>,
    dispatching: Cell<usize>,
}

impl RestServer {
    /// `new WP_REST_Server()`: the index (`/`) and batch (`/batch/v1`) routes.
    pub fn new(ctx: &Ctx) -> RestServer {
        let s = RestServer::default();
        let index = RestEndpoint::new(READABLE)
            .callback(|ctx, req| crate::api::rest_get_server(ctx).get_index(ctx, req))
            .args_value(json!({"context": {"default": "view"}}));
        let max = s.get_max_batch_size(ctx);
        let batch = RestEndpoint::new(CREATABLE)
            .callback(|ctx, req| crate::api::rest_get_server(ctx).serve_batch_request_v1(ctx, req))
            .args_value(json!({
                "validation": {"type": "string", "enum": ["require-all-validate", "normal"], "default": "normal"},
                "requests": {
                    "required": true,
                    "type": "array",
                    "maxItems": max,
                    "items": {
                        "type": "object",
                        "properties": {
                            "method": {"type": "string", "enum": ["POST", "PUT", "PATCH", "DELETE"], "default": "POST"},
                            "path": {"type": "string", "required": true},
                            "body": {"type": "object", "properties": [], "additionalProperties": true},
                            "headers": {
                                "type": "object",
                                "properties": [],
                                "additionalProperties": {"type": ["string", "array"], "items": {"type": "string"}}
                            }
                        }
                    }
                }
            }));
        {
            let mut e = s.endpoints.borrow_mut();
            e.insert(
                "/".into(),
                RouteEntry {
                    handlers: vec![Rc::new(index)],
                    ..Default::default()
                },
            );
            e.insert(
                "/batch/v1".into(),
                RouteEntry {
                    handlers: vec![Rc::new(batch)],
                    ..Default::default()
                },
            );
        }
        s
    }

    /// `check_authentication()`: the `rest_authentication_errors` filter (`null` = no
    /// opinion, `true` = authenticated, `WP_Error` = failure).
    pub fn check_authentication(&self, ctx: &Ctx) -> Value {
        apply_filters(ctx, "rest_authentication_errors", Value::Null, &[])
    }

    /// `register_route( $route_namespace, $route, $route_args, $override )`.
    pub fn register_route(
        &self,
        ctx: &Ctx,
        namespace: &str,
        route: &str,
        args: RouteArgs,
        override_: bool,
    ) {
        let known = self.namespaces.borrow().contains_key(namespace);
        if !known {
            self.namespaces
                .borrow_mut()
                .insert(namespace.to_string(), IndexMap::new());
            let ns = namespace.to_string();
            let handler = RestEndpoint::new(READABLE)
                .callback(|ctx, req| crate::api::rest_get_server(ctx).get_namespace_index(ctx, req))
                .args_value(json!({"namespace": {"default": ns}, "context": {"default": "view"}}));
            self.register_route(
                ctx,
                namespace,
                &format!("/{namespace}"),
                RouteArgs::new(vec![handler]),
                false,
            );
        }
        if let Some(n) = self.namespaces.borrow_mut().get_mut(namespace) {
            n.insert(route.to_string(), true);
        }
        let handlers: Vec<Rc<RestEndpoint>> = args.endpoints.into_iter().map(Rc::new).collect();
        let mut endpoints = self.endpoints.borrow_mut();
        // `empty( $this->endpoints[ $route ] )`: a stored route always holds `namespace`.
        let existing = endpoints.contains_key(route);
        if override_ || !existing {
            endpoints.insert(
                route.to_string(),
                RouteEntry {
                    handlers,
                    namespace: Some(namespace.to_string()),
                    schema: args.schema,
                    allow_batch: args.allow_batch,
                    options: args.options,
                },
            );
        } else if let Some(e) = endpoints.get_mut(route) {
            e.handlers.extend(handlers);
            e.namespace = Some(namespace.to_string());
            if args.schema.is_some() {
                e.schema = args.schema;
            }
            if args.allow_batch.is_some() {
                e.allow_batch = args.allow_batch;
            }
            for (k, v) in args.options {
                e.options.insert(k, v);
            }
        }
        let _ = ctx;
    }

    /// `get_routes( $route_namespace )` (filter `rest_endpoints`, see
    /// `apply_endpoints_filter()`).
    pub fn get_routes(&self, ctx: &Ctx, namespace: &str) -> Routes {
        let endpoints = self.endpoints.borrow();
        let mut routes: Routes = endpoints
            .iter()
            .filter(|(_, e)| namespace.is_empty() || e.namespace.as_deref() == Some(namespace))
            .map(|(r, e)| (r.clone(), e.handlers.clone()))
            .collect();
        drop(endpoints);
        if has_filter(ctx, "rest_endpoints") {
            routes = self.apply_endpoints_filter(ctx, routes);
        }
        routes
    }

    /// The `rest_endpoints` filter on a Value view of the routes: each route maps to a list
    /// of handler descriptors (`methods`, `args`, `show_in_index`, ... and `__handler`, a
    /// reference to the registered handler). Filters may remove routes or handlers, edit
    /// `methods` / `args` / `show_in_index`, or re-key routes; handlers without a valid
    /// `__handler` reference are dropped (closures cannot be created from values).
    fn apply_endpoints_filter(&self, ctx: &Ctx, routes: Routes) -> Routes {
        let mut by_ref: HashMap<String, Rc<RestEndpoint>> = HashMap::new();
        let mut v = Map::new();
        for (route, handlers) in &routes {
            let list: Vec<Value> = handlers
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let r = format!("{route}#{i}");
                    by_ref.insert(r.clone(), h.clone());
                    let mut hv = h.to_value();
                    if let Value::Object(m) = &mut hv {
                        m.insert("__handler".into(), Value::String(r));
                    }
                    hv
                })
                .collect();
            v.insert(route.clone(), Value::Array(list));
        }
        let out = apply_filters(ctx, "rest_endpoints", Value::Object(v), &[]);
        let mut result: Routes = IndexMap::new();
        for (route, handlers) in to_map(&out) {
            let hs = if handlers.get("__handler").is_some() {
                vec![handlers]
            } else {
                array_values(&handlers)
            };
            let mut list = Vec::new();
            for hv in hs {
                let Some(orig) = hv
                    .get("__handler")
                    .and_then(Value::as_str)
                    .and_then(|r| by_ref.get(r))
                else {
                    continue;
                };
                let mut h = (**orig).clone();
                if let Some(m) = hv.get("methods") {
                    h.methods = if m.is_object() {
                        to_map(m)
                            .into_iter()
                            .filter(|(_, v)| truthy(v))
                            .map(|(k, _)| (k.to_ascii_uppercase(), true))
                            .collect()
                    } else {
                        parse_methods(m)
                    };
                }
                if let Some(s) = hv.get("show_in_index") {
                    h.show_in_index = truthy(s);
                }
                if let Some(a) = hv.get("args") {
                    let mut new_args = IndexMap::new();
                    for (k, av) in to_map(a) {
                        let mut arg = RestArg::new(av.clone());
                        if let Some(old) = orig.args.get(&k) {
                            if matches!(
                                av.get("validate_callback").and_then(Value::as_str),
                                Some("__closure")
                            ) {
                                arg.validate_callback = old.validate_callback.clone();
                            }
                            if matches!(
                                av.get("sanitize_callback").and_then(Value::as_str),
                                Some("__closure")
                            ) {
                                arg.sanitize_callback = old.sanitize_callback.clone();
                            }
                        }
                        new_args.insert(k, arg);
                    }
                    h.args = new_args;
                }
                list.push(Rc::new(h));
            }
            result.insert(route, list);
        }
        result
    }

    /// `get_namespaces()`.
    pub fn get_namespaces(&self) -> Vec<String> {
        self.namespaces.borrow().keys().cloned().collect()
    }

    /// `get_route_options( $route )`.
    pub fn get_route_options(&self, route: &str) -> Option<RouteEntry> {
        self.endpoints.borrow().get(route).cloned()
    }

    /// `is_dispatching()`.
    pub fn is_dispatching(&self) -> bool {
        self.dispatching.get() > 0
    }

    /// `dispatch( $request )`.
    pub fn dispatch(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.dispatching.set(self.dispatching.get() + 1);
        let r = self.dispatch_inner(ctx, request);
        self.dispatching.set(self.dispatching.get() - 1);
        r
    }

    /// The `rest_pre_dispatch` filter (native `rest_handle_options_request` first).
    fn pre_dispatch(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Option<Result<RestResponse, WpError>>> {
        let mut result: Option<Result<RestResponse, WpError>> = None;
        if native_filter_active(ctx, "rest_pre_dispatch", "rest_handle_options_request") {
            result = crate::api::rest_handle_options_request(ctx, None, self, request).map(Ok);
        }
        if has_external_filter(ctx, "rest_pre_dispatch") {
            let cur = match &result {
                Some(r) => result_to_hook_value(r),
                None => Value::Null,
            };
            let v = apply_filters(
                ctx,
                "rest_pre_dispatch",
                cur,
                &[server_hook_value(), request.summary_value()],
            );
            result = if truthy(&v) {
                Some(response_from_hook_value(v))
            } else {
                None
            };
        }
        Ok(result)
    }

    fn dispatch_inner(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if let Some(r) = self.pre_dispatch(ctx, request)? {
            return Ok(match r {
                Ok(resp) => resp,
                Err(e) => crate::api::rest_convert_error_to_response(&e),
            });
        }
        let (route, handler) = match self.match_request_to_handler(ctx, request) {
            Ok(m) => m,
            Err(e) => return Ok(crate::api::rest_convert_error_to_response(&e)),
        };
        let mut error: Option<WpError> = None;
        if handler.callback.is_none() {
            error = Some(WpError::with_data(
                "rest_invalid_handler",
                tr(ctx, "The handler for the route is invalid."),
                json!({"status": 500}),
            ));
        }
        if error.is_none() {
            if let Err(e) = request.has_valid_params(ctx)? {
                error = Some(e);
            } else if let Err(e) = request.sanitize_params(ctx)? {
                error = Some(e);
            }
        }
        self.respond_to_request(ctx, request, &route, &handler, error)
    }

    /// `match_request_to_handler( $request )`.
    pub fn match_request_to_handler(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> Result<(String, Rc<RestEndpoint>), WpError> {
        let method = request.get_method();
        let path = request.get_route();
        let probe = rf_core::util::trailingslashit(path.trim_start_matches('/'));
        let mut routes: Routes = IndexMap::new();
        let mut any = false;
        for ns in self.get_namespaces() {
            if probe.starts_with(&ns) {
                any = true;
                for (r, h) in self.get_routes(ctx, &ns) {
                    routes.insert(r, h);
                }
            }
        }
        if !any {
            routes = self.get_routes(ctx, "");
        }
        for (route, handlers) in &routes {
            let Some(args) = match_route(route, &path) else {
                continue;
            };
            for handler in handlers {
                let mut checked = method.clone();
                if method == "HEAD" && !handler.methods.get("HEAD").copied().unwrap_or(false) {
                    checked = "GET".into();
                }
                if !handler.methods.get(&checked).copied().unwrap_or(false) {
                    continue;
                }
                if handler.callback.is_none() {
                    return Ok((route.clone(), handler.clone()));
                }
                request.set_url_params(args.clone());
                request.set_attributes(Some(handler.clone()));
                let mut defaults = Map::new();
                for (arg, opts) in &handler.args {
                    if let Some(d) = opts.schema.get("default").filter(|v| !v.is_null()) {
                        defaults.insert(arg.clone(), d.clone());
                    }
                }
                request.set_default_params(defaults);
                return Ok((route.clone(), handler.clone()));
            }
        }
        Err(WpError::with_data(
            "rest_no_route",
            tr(
                ctx,
                "No route was found matching the URL and request method.",
            ),
            json!({"status": 404}),
        ))
    }

    /// `respond_to_request( $request, $route, $handler, $response )`.
    pub fn respond_to_request(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
        route: &str,
        handler: &Rc<RestEndpoint>,
        error: Option<WpError>,
    ) -> RfResult<RestResponse> {
        // `$response` is null or a WP_Error here.
        let mut response: Option<Result<RestResponse, WpError>> = error.map(Err);
        if has_filter(ctx, "rest_request_before_callbacks") {
            let cur = match &response {
                Some(r) => result_to_hook_value(r),
                None => Value::Null,
            };
            let v = apply_filters(
                ctx,
                "rest_request_before_callbacks",
                cur,
                &[handler.to_value(), request.summary_value()],
            );
            response = if v.is_null() {
                None
            } else {
                Some(response_from_hook_value(v))
            };
        }
        let is_err = matches!(response, Some(Err(_)));
        if !is_err && let Some(perm) = &handler.permission_callback {
            match perm(ctx, request) {
                Ok(true) => {}
                Ok(false) => {
                    response = Some(Err(WpError::with_data(
                        "rest_forbidden",
                        tr(ctx, "Sorry, you are not allowed to do that."),
                        json!({"status": crate::api::rest_authorization_required_code(ctx)}),
                    )));
                }
                Err(RfError::Wp(e)) => response = Some(Err(*e)),
                Err(other) => return Err(other),
            }
        }
        if !matches!(response, Some(Err(_))) {
            let mut dispatched = None;
            if has_filter(ctx, "rest_dispatch_request") {
                let v = apply_filters(
                    ctx,
                    "rest_dispatch_request",
                    Value::Null,
                    &[request.summary_value(), json!(route), handler.to_value()],
                );
                if !v.is_null() {
                    dispatched = Some(response_from_hook_value(v));
                }
            }
            response = Some(match dispatched {
                Some(r) => r,
                None => match &handler.callback {
                    Some(cb) => split_result(cb(ctx, request))?,
                    None => Ok(RestResponse::new(Value::Null)),
                },
            });
        }
        let mut response = response.unwrap_or_else(|| Ok(RestResponse::new(Value::Null)));
        if has_filter(ctx, "rest_request_after_callbacks") {
            let v = apply_filters(
                ctx,
                "rest_request_after_callbacks",
                result_to_hook_value(&response),
                &[handler.to_value(), request.summary_value()],
            );
            response = match (response, response_from_hook_value(v.clone())) {
                (Ok(mut orig), Ok(_)) => {
                    orig.update_from_value(v);
                    Ok(orig)
                }
                (_, other) => other,
            };
        }
        let mut response = match response {
            Ok(r) => r,
            Err(e) => crate::api::rest_convert_error_to_response(&e),
        };
        response.set_matched_route(route);
        response.set_matched_handler(Some(handler.clone()));
        Ok(response)
    }

    /// `rest_post_dispatch` (native `rest_send_allow_header` and `rest_filter_response_fields`
    /// first, then Value-based callbacks).
    pub fn post_dispatch(
        &self,
        ctx: &Ctx,
        mut response: RestResponse,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        if native_filter_active(ctx, "rest_post_dispatch", "rest_send_allow_header") {
            response = crate::api::rest_send_allow_header(ctx, response, self, request)?;
        }
        if native_filter_active(ctx, "rest_post_dispatch", "rest_filter_response_fields") {
            response = crate::api::rest_filter_response_fields(ctx, response, request);
        }
        if has_external_filter(ctx, "rest_post_dispatch") {
            let v = apply_filters(
                ctx,
                "rest_post_dispatch",
                response.to_value(),
                &[server_hook_value(), request.summary_value()],
            );
            match response_from_hook_value(v.clone()) {
                Ok(_) => response.update_from_value(v),
                Err(e) => response = crate::api::rest_convert_error_to_response(&e),
            }
        }
        Ok(response)
    }

    /// `serve_request( $path )`: handles the current HTTP request, sending headers and the
    /// body through `ctx` (`header()` / `echo`). Returns `false` when already dispatching.
    pub fn serve_request(&self, ctx: &Ctx, path: Option<&str>) -> RfResult<bool> {
        if self.is_dispatching() {
            return Ok(false);
        }
        if ctx.current_user_id_if_set() == Some(0) {
            // `$current_user = null`: authentication (e.g. application passwords) runs
            // again, lazily, at the next `wp_get_current_user()` now that the request is
            // known to be a REST request.
            // A determination before `REST_REQUEST` never records an application password
            // status in WordPress (only API requests use them).
            ctx.st::<crate::api::RestAuthStatus>().borrow_mut().app_password_status = None;
            ctx.reset_current_user();
        }
        let jsonp_enabled =
            rf_core::hooks::apply_filters_bool(ctx, "rest_jsonp_enabled", true, &[]);
        let jsonp_callback: Option<Value> = ctx.req.get.get("_jsonp").cloned();
        let jsonp_truthy = jsonp_callback.as_ref().is_some_and(truthy);
        let content_type = if jsonp_truthy && jsonp_enabled {
            "application/javascript"
        } else {
            "application/json"
        };
        let charset = rf_core::options::get_option_str(ctx, "blog_charset");
        self.send_header(
            ctx,
            "Content-Type",
            &format!("{content_type}; charset={charset}"),
        );
        self.send_header(ctx, "X-Robots-Tag", "noindex");
        let api_root = rf_core::links::rest_url(ctx, "");
        if !api_root.is_empty() {
            let root = rf_formatting::escape::sanitize_url(ctx, &api_root, None);
            self.send_header(
                ctx,
                "Link",
                &format!("<{root}>; rel=\"https://api.w.org/\""),
            );
        }
        self.send_header(ctx, "X-Content-Type-Options", "nosniff");
        if jsonp_truthy {
            let cb = to_php_string(jsonp_callback.as_ref().unwrap_or(&Value::Null));
            if !jsonp_enabled {
                ctx.status(400);
                ctx.echo(&rf_core::util::wp_json_encode(
                    &json!({"code": "rest_callback_disabled", "message": tr(ctx, "JSONP support is disabled on this site.")}),
                ));
                return Ok(false);
            }
            if !rf_auth::request::wp_check_jsonp_callback(&cb) {
                ctx.status(400);
                ctx.echo(&rf_core::util::wp_json_encode(
                    &json!({"code": "rest_callback_invalid", "message": tr(ctx, "Invalid JSONP callback function.")}),
                ));
                return Ok(false);
            }
        }
        let path = match path {
            Some(p) if !p.is_empty() && p != "0" => p.to_string(),
            _ => "/".to_string(),
        };
        let request = RestRequest::new(&ctx.req.method, &path);
        request.set_query_params(to_map(&ctx.req.get));
        request.set_body_params(to_map(&ctx.req.post));
        request.set_file_params(ctx.req.files.clone());
        let mut headers = Map::new();
        for (k, v) in &ctx.req.headers {
            headers.insert(k.clone(), Value::String(v.clone()));
        }
        request.set_headers(&headers, true);
        request.set_body(ctx.req.body.clone());
        let mut method_overridden = false;
        if let Some(m) = ctx.req.get.get("_method") {
            request.set_method(&to_php_string(m));
        } else if let Some(m) = ctx.req.headers.get("x-http-method-override") {
            request.set_method(m);
            method_overridden = true;
        }
        let mut expose: Value = json!(["X-WP-Total", "X-WP-TotalPages", "Link"]);
        if has_filter(ctx, "rest_exposed_cors_headers") {
            expose = apply_filters(
                ctx,
                "rest_exposed_cors_headers",
                expose,
                &[request.summary_value()],
            );
        }
        let expose: Vec<String> = array_values(&expose).iter().map(to_php_string).collect();
        self.send_header(ctx, "Access-Control-Expose-Headers", &expose.join(", "));
        let mut allow: Value = json!([
            "Authorization",
            "X-WP-Nonce",
            "Content-Disposition",
            "Content-MD5",
            "Content-Type"
        ]);
        if has_filter(ctx, "rest_allowed_cors_headers") {
            allow = apply_filters(
                ctx,
                "rest_allowed_cors_headers",
                allow,
                &[request.summary_value()],
            );
        }
        let allow: Vec<String> = array_values(&allow).iter().map(to_php_string).collect();
        self.send_header(ctx, "Access-Control-Allow-Headers", &allow.join(", "));

        let auth = self.check_authentication(ctx);
        crate::api::rest_redetermine_pending_user(ctx);
        let result = match rf_auth::users::wp_error_from_value(&auth) {
            Some(e) => crate::api::rest_convert_error_to_response(&e),
            None => self.dispatch(ctx, &request)?,
        };
        let mut result = self.post_dispatch(ctx, result, &request)?;
        if ctx.req.get.get("_envelope").is_some() {
            let embed = ctx
                .req
                .get
                .get("_embed")
                .map(crate::api::rest_parse_embed_param)
                .unwrap_or(Embed::None);
            result = self.envelope_response(ctx, &result, &embed)?;
        }
        let headers = result.get_headers().clone();
        for (k, v) in &headers {
            self.send_header(ctx, k, &to_php_string(v));
        }
        let code = result.get_status();
        ctx.status(code);
        let logged_in = ctx.is_user_logged_in();
        let send_nocache =
            rf_core::hooks::apply_filters_bool(ctx, "rest_send_nocache_headers", logged_in, &[]);
        if send_nocache || (method_overridden && code.to_string().starts_with('4')) {
            for (h, v) in rf_auth::redirect::wp_get_nocache_headers(ctx) {
                if v.is_empty() {
                    ctx.remove_header(&h);
                } else {
                    self.send_header(ctx, &h, &v);
                }
            }
        }
        let served = if has_filter(ctx, "rest_pre_serve_request") {
            let full = has_external_filter(ctx, "rest_pre_serve_request")
                && ctx
                    .hooks
                    .borrow()
                    .callback_ids("rest_pre_serve_request")
                    .iter()
                    .any(|(id, _)| id != "rest_send_cors_headers");
            let args = if full {
                vec![
                    result.to_value(),
                    request.summary_value(),
                    server_hook_value(),
                ]
            } else {
                vec![Value::Null, request.summary_value(), server_hook_value()]
            };
            truthy(&apply_filters(
                ctx,
                "rest_pre_serve_request",
                Value::Bool(false),
                &args,
            ))
        } else {
            false
        };
        if served {
            return Ok(true);
        }
        if request.get_method() == "HEAD" {
            return Ok(true);
        }
        let embed = ctx
            .req
            .get
            .get("_embed")
            .map(crate::api::rest_parse_embed_param)
            .unwrap_or(Embed::None);
        let mut data = self.response_to_data(ctx, &result, &embed)?;
        if has_filter(ctx, "rest_pre_echo_response") {
            data = apply_filters(
                ctx,
                "rest_pre_echo_response",
                data,
                &[server_hook_value(), request.summary_value()],
            );
        }
        if code == 204 || data.is_null() {
            return Ok(true);
        }
        let mut options: i64 = 0;
        if request.has_param("_pretty") {
            options |= 128;
        }
        if has_filter(ctx, "rest_json_encode_options") {
            options = rf_core::hooks::apply_filters_i64(
                ctx,
                "rest_json_encode_options",
                options,
                &[request.summary_value()],
            );
        }
        let body = json_encode_with_options(&data, options);
        if jsonp_truthy {
            let cb = to_php_string(jsonp_callback.as_ref().unwrap_or(&Value::Null));
            ctx.echo(&format!("/**/{cb}({body})"));
        } else {
            ctx.echo(&body);
        }
        Ok(true)
    }

    /// `send_header( $key, $value )` (whitespace runs collapsed; replaces earlier values).
    pub fn send_header(&self, ctx: &Ctx, key: &str, value: &str) {
        static WS: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\s+").unwrap());
        let v = WS.replace_all(value, " ");
        ctx.header(key, &v);
    }

    /// `remove_header( $key )`.
    pub fn remove_header(&self, ctx: &Ctx, key: &str) {
        ctx.remove_header(key);
    }

    /// `response_to_data( $response, $embed )`.
    pub fn response_to_data(
        &self,
        ctx: &Ctx,
        response: &RestResponse,
        embed: &Embed,
    ) -> RfResult<Value> {
        let mut data = response.get_data().clone();
        let links = self.get_compact_response_links(ctx, response)?;
        if !links.is_empty() {
            let mut m = match &data {
                Value::Null => Map::new(),
                Value::Object(_) | Value::Array(_) => to_map(&data),
                _ => Map::new(),
            };
            m.insert("_links".into(), Value::Object(links));
            data = Value::Object(m);
        }
        if !matches!(embed, Embed::None) {
            self.embed_cache.borrow_mut().clear();
            if wp_is_numeric_array(&data) {
                let items = array_values(&data);
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.embed_links(ctx, item, embed)?);
                }
                data = Value::Array(out);
            } else {
                data = self.embed_links(ctx, data, embed)?;
            }
            self.embed_cache.borrow_mut().clear();
        }
        Ok(data)
    }

    /// `get_response_links( $response )`.
    pub fn get_response_links(
        &self,
        ctx: &Ctx,
        response: &RestResponse,
    ) -> RfResult<Map<String, Value>> {
        let mut data = Map::new();
        for (rel, items) in response.get_links() {
            let mut list = Vec::new();
            for item in items {
                let mut attributes = item.attributes.clone();
                attributes.insert("href".into(), Value::String(item.href.clone()));
                if rel == "self"
                    && let Some(h) = self.get_target_hints_for_link(ctx, &attributes)?
                {
                    attributes.insert("targetHints".into(), h);
                }
                list.push(Value::Object(attributes));
            }
            data.insert(rel.clone(), Value::Array(list));
        }
        Ok(data)
    }

    /// `get_target_hints_for_link( $link )`.
    fn get_target_hints_for_link(
        &self,
        ctx: &Ctx,
        link: &Map<String, Value>,
    ) -> RfResult<Option<Value>> {
        if link
            .get("targetHints")
            .and_then(|t| t.get("allow"))
            .is_some()
        {
            return Ok(None);
        }
        let href = link.get("href").map(to_php_string).unwrap_or_default();
        let Some(request) = RestRequest::from_url(ctx, &href) else {
            return Ok(None);
        };
        let Ok((route, handler)) = self.match_request_to_handler(ctx, &request) else {
            return Ok(None);
        };
        if request.has_valid_params(ctx)?.is_err() {
            return Ok(None);
        }
        if request.sanitize_params(ctx)?.is_err() {
            return Ok(None);
        }
        let mut response = RestResponse::new(Value::Null);
        response.set_matched_route(&route);
        response.set_matched_handler(Some(handler));
        let response = crate::api::rest_send_allow_header(ctx, response, self, &request)?;
        let mut hints = Map::new();
        for (name, value) in response.get_headers() {
            let name = RestRequest::canonicalize_header_name(name);
            let parts: Vec<Value> = to_php_string(value)
                .split(',')
                .map(|s| Value::String(s.trim().to_string()))
                .collect();
            hints.insert(name, Value::Array(parts));
        }
        // `if ( $target_hints )`: an empty array is not added.
        Ok((!hints.is_empty()).then_some(Value::Object(hints)))
    }

    /// `get_compact_response_links( $response )`.
    pub fn get_compact_response_links(
        &self,
        ctx: &Ctx,
        response: &RestResponse,
    ) -> RfResult<Map<String, Value>> {
        let mut links = self.get_response_links(ctx, response)?;
        if links.is_empty() {
            return Ok(links);
        }
        let curies = response.get_curies(ctx);
        let mut used: IndexMap<String, Value> = IndexMap::new();
        let rels: Vec<String> = links.keys().cloned().collect();
        for rel in rels {
            for curie in &curies {
                let href = curie.get("href").map(to_php_string).unwrap_or_default();
                let Some(pos) = href.find("{rel}") else {
                    continue;
                };
                let prefix = &href[..pos];
                if !rel.starts_with(prefix) {
                    continue;
                }
                let suffix = &href[pos + 5..];
                let rest = &rel[prefix.len()..];
                let matched = if suffix.is_empty() {
                    (!rest.is_empty()).then(|| rest.to_string())
                } else {
                    rest.rfind(suffix)
                        .filter(|i| *i > 0)
                        .map(|i| rest[..i].to_string())
                };
                if let Some(m) = matched {
                    let name = curie.get("name").map(to_php_string).unwrap_or_default();
                    let new_rel = format!("{name}:{m}");
                    used.insert(name, curie.clone());
                    if let Some(items) = links.shift_remove(&rel) {
                        links.insert(new_rel, items);
                    }
                    break;
                }
            }
        }
        if !used.is_empty() {
            links.insert("curies".into(), Value::Array(used.into_values().collect()));
        }
        Ok(links)
    }

    /// `embed_links( $data, $embed )`.
    fn embed_links(&self, ctx: &Ctx, data: Value, embed: &Embed) -> RfResult<Value> {
        let Some(links) = data.get("_links").filter(|v| truthy(v)).cloned() else {
            return Ok(data);
        };
        let mut embedded = Map::new();
        for (rel, items) in to_map(&links) {
            if let Embed::Rels(list) = embed
                && !list.contains(&rel)
            {
                continue;
            }
            let mut embeds: Vec<Value> = Vec::new();
            for item in array_values(&items) {
                if !item.get("embeddable").is_some_and(truthy) {
                    embeds.push(json!([]));
                    continue;
                }
                let href = item.get("href").map(to_php_string).unwrap_or_default();
                let cached = self.embed_cache.borrow().get(&href).cloned();
                let value = match cached {
                    Some(v) => v,
                    None => {
                        let Some(request) = RestRequest::from_url(ctx, &href) else {
                            embeds.push(json!([]));
                            continue;
                        };
                        if !truthy(&request.get_param("context")) {
                            request.set_param("context", json!("embed"));
                        }
                        if !truthy(&request.get_param("per_page"))
                            && let Ok((_, h)) = self.match_request_to_handler(ctx, &request)
                            && let Some(max) = h
                                .args
                                .get("per_page")
                                .and_then(|a| a.schema.get("maximum"))
                                .filter(|v| !v.is_null())
                        {
                            request.set_param("per_page", json!(crate::util::int(max)));
                        }
                        let response = self.dispatch(ctx, &request)?;
                        let response = self.post_dispatch(ctx, response, &request)?;
                        let v = self.response_to_data(ctx, &response, &Embed::None)?;
                        self.embed_cache
                            .borrow_mut()
                            .insert(href.clone(), v.clone());
                        v
                    }
                };
                embeds.push(value);
            }
            if embeds.iter().any(truthy) {
                embedded.insert(rel, Value::Array(embeds));
            }
        }
        let mut data = data;
        if !embedded.is_empty()
            && let Value::Object(m) = &mut data
        {
            m.insert("_embedded".into(), Value::Object(embedded));
        }
        Ok(data)
    }

    /// `envelope_response( $response, $embed )` (filter `rest_envelope_response`).
    pub fn envelope_response(
        &self,
        ctx: &Ctx,
        response: &RestResponse,
        embed: &Embed,
    ) -> RfResult<RestResponse> {
        let headers: Map<String, Value> = response
            .get_headers()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut envelope = json!({
            "body": self.response_to_data(ctx, response, embed)?,
            "status": response.get_status(),
            "headers": if headers.is_empty() { json!([]) } else { Value::Object(headers) },
        });
        if has_filter(ctx, "rest_envelope_response") {
            envelope = apply_filters(
                ctx,
                "rest_envelope_response",
                envelope,
                &[response.to_value()],
            );
        }
        Ok(match response_from_hook_value(envelope) {
            Ok(r) => r,
            Err(e) => crate::api::rest_convert_error_to_response(&e),
        })
    }

    /// `get_index( $request )`.
    pub fn get_index(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let context = to_php_string(&request.get_param("context"));
        let mut available = Map::new();
        available.insert("name".into(), rf_core::options::get_option(ctx, "blogname"));
        available.insert(
            "description".into(),
            rf_core::options::get_option(ctx, "blogdescription"),
        );
        available.insert("url".into(), rf_core::options::get_option(ctx, "siteurl"));
        available.insert("home".into(), json!(rf_core::links::home_url(ctx, "")));
        available.insert(
            "gmt_offset".into(),
            rf_core::options::get_option(ctx, "gmt_offset"),
        );
        available.insert(
            "timezone_string".into(),
            rf_core::options::get_option(ctx, "timezone_string"),
        );
        available.insert(
            "page_for_posts".into(),
            json!(rf_core::options::get_option_i64(ctx, "page_for_posts")),
        );
        available.insert(
            "page_on_front".into(),
            json!(rf_core::options::get_option_i64(ctx, "page_on_front")),
        );
        available.insert(
            "show_on_front".into(),
            rf_core::options::get_option(ctx, "show_on_front"),
        );
        available.insert("namespaces".into(), json!(self.get_namespaces()));
        available.insert("authentication".into(), json!([]));
        let routes = self.get_routes(ctx, "");
        available.insert(
            "routes".into(),
            self.get_data_for_routes(ctx, &routes, &context),
        );
        if crate::bridges::wp_is_client_side_media_processing_enabled(ctx)
            && rf_models::capabilities::current_user_can(ctx, "upload_files", &[])
        {
            let sizes = crate::bridges::wp_get_registered_image_subsizes(ctx);
            available.insert(
                "image_sizes".into(),
                if to_map(&sizes).is_empty() {
                    json!([])
                } else {
                    sizes
                },
            );
            let threshold = apply_filters(
                ctx,
                "big_image_size_threshold",
                json!(2560),
                &[json!([0, 0]), json!(""), json!(0)],
            );
            available.insert(
                "image_size_threshold".into(),
                json!(crate::util::int(&threshold)),
            );
            let strip = apply_filters(ctx, "image_strip_meta", json!(true), &[]);
            available.insert("image_strip_meta".into(), json!(truthy(&strip)));
            let depth = apply_filters(ctx, "image_max_bit_depth", json!(16), &[json!(16)]);
            available.insert(
                "image_max_bit_depth".into(),
                json!(crate::util::int(&depth)),
            );
        }
        let mut response = RestResponse::new(Value::Object(available));
        let mut fields: Vec<String> = wp_parse_list(&request.get_param("_fields"))
            .iter()
            .map(to_php_string)
            .collect();
        if request.get_param("_fields").is_null() {
            fields.clear();
        }
        if fields.is_empty() {
            fields.push("_links".into());
        }
        if request.has_param("_embed") {
            fields.push("_embedded".into());
        }
        if crate::api::rest_is_field_included("_links", &fields)
            || crate::api::rest_is_field_included("_embedded", &fields)
        {
            response.add_link(
                "help",
                "https://developer.wordpress.org/rest-api/",
                Map::new(),
            );
            self.add_active_theme_link_to_index(ctx, &mut response);
            self.add_site_logo_to_index(ctx, &mut response);
            self.add_site_icon_to_index(ctx, &mut response);
        } else {
            if crate::api::rest_is_field_included("site_logo", &fields) {
                self.add_site_logo_to_index(ctx, &mut response);
            }
            if crate::api::rest_is_field_included("site_icon", &fields)
                || crate::api::rest_is_field_included("site_icon_url", &fields)
            {
                self.add_site_icon_to_index(ctx, &mut response);
            }
        }
        if native_filter_active(ctx, "rest_index", "rest_add_application_passwords_to_index") {
            crate::api::rest_add_application_passwords_to_index(ctx, &mut response);
        }
        if has_external_filter(ctx, "rest_index") {
            let v = apply_filters(
                ctx,
                "rest_index",
                response.to_value(),
                &[request.summary_value()],
            );
            match response_from_hook_value(v.clone()) {
                Ok(_) => response.update_from_value(v),
                Err(e) => return Err(RfError::Wp(Box::new(e))),
            }
        }
        Ok(response)
    }

    fn add_active_theme_link_to_index(&self, ctx: &Ctx, response: &mut RestResponse) {
        use rf_models::capabilities::current_user_can;
        let mut should_add = current_user_can(ctx, "switch_themes", &[])
            || current_user_can(ctx, "manage_network_themes", &[]);
        if !should_add && current_user_can(ctx, "edit_posts", &[]) {
            should_add = true;
        }
        if !should_add {
            for pt in rf_models::post_types::get_post_types_objects(
                ctx,
                &json!({"show_in_rest": true}),
                "and",
            ) {
                if current_user_can(ctx, pt.cap_of("edit_posts"), &[]) {
                    should_add = true;
                    break;
                }
            }
        }
        if should_add {
            let stylesheet = crate::bridges::get_stylesheet(ctx);
            response.add_link(
                "https://api.w.org/active-theme",
                &rf_core::links::rest_url(ctx, &format!("wp/v2/themes/{stylesheet}")),
                Map::new(),
            );
        }
    }

    fn add_site_logo_to_index(&self, ctx: &Ctx, response: &mut RestResponse) {
        let id = crate::bridges::get_theme_mod_custom_logo(ctx);
        self.add_image_to_index(ctx, response, id, "site_logo");
    }

    fn add_site_icon_to_index(&self, ctx: &Ctx, response: &mut RestResponse) {
        let id = crate::util::int(&rf_core::options::get_option_or(ctx, "site_icon", json!(0)));
        self.add_image_to_index(ctx, response, id, "site_icon");
        let url = crate::bridges::get_site_icon_url(ctx, 512);
        if let Value::Object(m) = &mut response.data {
            m.insert("site_icon_url".into(), json!(url));
        }
    }

    fn add_image_to_index(&self, ctx: &Ctx, response: &mut RestResponse, id: i64, kind: &str) {
        if let Value::Object(m) = &mut response.data {
            m.insert(kind.into(), json!(id));
        }
        if id != 0 {
            let route = crate::api::rest_get_route_for_post(ctx, id.max(0) as u64);
            let mut attrs = Map::new();
            attrs.insert("embeddable".into(), json!(true));
            attrs.insert("type".into(), json!(kind));
            response.add_link(
                "https://api.w.org/featuredmedia",
                &rf_core::links::rest_url(ctx, &route),
                attrs,
            );
        }
    }

    /// `get_namespace_index( $request )`.
    pub fn get_namespace_index(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let namespace = to_php_string(&request.get_param("namespace"));
        let routes_in_ns = self.namespaces.borrow().get(&namespace).cloned();
        let Some(routes_in_ns) = routes_in_ns else {
            return Err(RfError::Wp(Box::new(WpError::with_data(
                "rest_invalid_namespace",
                tr(ctx, "The specified namespace could not be found."),
                json!({"status": 404}),
            ))));
        };
        let all = self.get_routes(ctx, "");
        let endpoints: Routes = all
            .into_iter()
            .filter(|(r, _)| routes_in_ns.contains_key(r))
            .collect();
        let context = to_php_string(&request.get_param("context"));
        let data = json!({
            "namespace": namespace,
            "routes": self.get_data_for_routes(ctx, &endpoints, &context),
        });
        let mut response = RestResponse::new(data);
        response.add_link("up", &rf_core::links::rest_url(ctx, "/"), Map::new());
        if has_filter(ctx, "rest_namespace_index") {
            let v = apply_filters(
                ctx,
                "rest_namespace_index",
                response.to_value(),
                &[request.summary_value()],
            );
            response.update_from_value(v);
        }
        Ok(response)
    }

    /// `get_data_for_routes( $routes, $context )` (filters `rest_endpoints_description`,
    /// `rest_route_data`).
    pub fn get_data_for_routes(&self, ctx: &Ctx, routes: &Routes, context: &str) -> Value {
        let allowed = crate::schema::wp_get_json_schema_allowed_keywords(ctx, "rest-api");
        let mut available = Map::new();
        let describe = has_filter(ctx, "rest_endpoints_description");
        for (route, callbacks) in routes {
            let Some(mut data) =
                self.get_data_for_route_with(ctx, route, callbacks, context, &allowed)
            else {
                continue;
            };
            if describe {
                data = apply_filters(ctx, "rest_endpoints_description", data, &[]);
            }
            available.insert(route.clone(), data);
        }
        let mut out = if available.is_empty() {
            json!([])
        } else {
            Value::Object(available)
        };
        if has_filter(ctx, "rest_route_data") {
            let rv: Map<String, Value> = routes
                .iter()
                .map(|(r, hs)| {
                    (
                        r.clone(),
                        Value::Array(hs.iter().map(|h| h.to_value()).collect()),
                    )
                })
                .collect();
            out = apply_filters(ctx, "rest_route_data", out, &[Value::Object(rv)]);
        }
        out
    }

    /// `get_data_for_route( $route, $callbacks, $context )`.
    pub fn get_data_for_route(
        &self,
        ctx: &Ctx,
        route: &str,
        callbacks: &[Rc<RestEndpoint>],
        context: &str,
    ) -> Option<Value> {
        let allowed = crate::schema::wp_get_json_schema_allowed_keywords(ctx, "rest-api");
        self.get_data_for_route_with(ctx, route, callbacks, context, &allowed)
    }

    fn get_data_for_route_with(
        &self,
        ctx: &Ctx,
        route: &str,
        callbacks: &[Rc<RestEndpoint>],
        context: &str,
        allowed: &[String],
    ) -> Option<Value> {
        let mut data = Map::new();
        data.insert("namespace".into(), json!(""));
        let mut methods: Vec<Value> = Vec::new();
        let mut endpoints: Vec<Value> = Vec::new();
        let mut allow_batch = Value::Bool(false);
        let mut schema: Option<Value> = None;
        if let Some(opts) = self.endpoints.borrow().get(route) {
            if let Some(ns) = &opts.namespace {
                data.insert("namespace".into(), json!(ns));
            }
            if let Some(b) = &opts.allow_batch {
                allow_batch = b.clone();
            }
            if context == "help"
                && let Some(s) = &opts.schema
            {
                schema = Some(s.clone()(ctx));
            }
        }
        let display = route_display(route);
        let mut self_link = None;
        for callback in callbacks {
            if !callback.show_in_index {
                continue;
            }
            let ms: Vec<Value> = callback.methods.keys().map(|m| json!(m)).collect();
            methods.extend(ms.iter().cloned());
            let mut ep = Map::new();
            ep.insert("methods".into(), Value::Array(ms));
            let cb_batch = callback
                .allow_batch
                .clone()
                .unwrap_or_else(|| allow_batch.clone());
            if truthy(&cb_batch) {
                ep.insert("allow_batch".into(), cb_batch);
            }
            let mut args = Map::new();
            for (key, arg) in &callback.args {
                let mut a = Map::new();
                for (k, v) in &arg.schema {
                    if allowed.iter().any(|x| x == k) {
                        a.insert(k.clone(), v.clone());
                    }
                }
                a.insert(
                    "required".into(),
                    json!(arg.schema.get("required").is_some_and(truthy)),
                );
                args.insert(key.clone(), Value::Object(a));
            }
            ep.insert(
                "args".into(),
                if args.is_empty() {
                    json!([])
                } else {
                    Value::Object(args)
                },
            );
            endpoints.push(Value::Object(ep));
            if !display.contains('{') {
                self_link =
                    Some(json!({"self": [{"href": rf_core::links::rest_url(ctx, &display)}]}));
            }
        }
        if methods.is_empty() {
            return None;
        }
        data.insert("methods".into(), Value::Array(methods));
        data.insert("endpoints".into(), Value::Array(endpoints));
        if let Some(s) = schema {
            data.insert("schema".into(), s);
        }
        if let Some(l) = self_link {
            data.insert("_links".into(), l);
        }
        Some(Value::Object(data))
    }

    /// `get_max_batch_size()` (filter `rest_get_max_batch_size`).
    pub fn get_max_batch_size(&self, ctx: &Ctx) -> i64 {
        rf_core::hooks::apply_filters_i64(ctx, "rest_get_max_batch_size", 25, &[])
    }

    /// `serve_batch_request_v1( $batch_request )`.
    pub fn serve_batch_request_v1(
        &self,
        ctx: &Ctx,
        batch_request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let mut requests: Vec<Result<RestRequest, WpError>> = Vec::new();
        for args in array_values(&batch_request.get_param("requests")) {
            let path_full = args.get("path").map(to_php_string).unwrap_or_default();
            let Some((path, query)) = parse_url_path_query(&path_full) else {
                requests.push(Err(WpError::with_data(
                    "parse_path_failed",
                    tr(ctx, "Could not parse the path."),
                    json!({"status": 400}),
                )));
                continue;
            };
            let method = args
                .get("method")
                .map(to_php_string)
                .unwrap_or_else(|| "POST".into());
            let single = RestRequest::new(&method, &path);
            if let Some(q) = query.filter(|q| !q.is_empty() && q != "0") {
                single.set_query_params(to_map(&rf_formatting::text::wp_parse_str(ctx, &q)));
            }
            if let Some(body) = args.get("body").filter(|v| truthy(v)) {
                single.set_body_params(to_map(body));
            }
            if let Some(h) = args.get("headers").filter(|v| truthy(v)) {
                single.set_headers(&to_map(h), true);
            }
            requests.push(Ok(single));
        }
        let mut matches: Vec<Result<(String, Rc<RestEndpoint>), WpError>> = Vec::new();
        let mut validation: Vec<Result<(), WpError>> = Vec::new();
        let mut has_error = false;
        for single in &requests {
            let single = match single {
                Err(e) => {
                    has_error = true;
                    matches.push(Err(e.clone()));
                    validation.push(Err(e.clone()));
                    continue;
                }
                Ok(r) => r,
            };
            let m = self.match_request_to_handler(ctx, single);
            let mut error: Option<WpError> = None;
            match &m {
                Err(e) => error = Some(e.clone()),
                Ok((route, handler)) => {
                    let allow = match &handler.allow_batch {
                        Some(b) => b.clone(),
                        None => self
                            .get_route_options(route)
                            .and_then(|o| o.allow_batch)
                            .unwrap_or(Value::Bool(false)),
                    };
                    if !is_array(&allow) || !allow.get("v1").is_some_and(truthy) {
                        error = Some(WpError::with_data(
                            "rest_batch_not_allowed",
                            tr(ctx, "The requested route does not support batch requests."),
                            json!({"status": 400}),
                        ));
                    }
                }
            }
            matches.push(m);
            if error.is_none()
                && let Err(e) = single.has_valid_params(ctx)?
            {
                error = Some(e);
            }
            if error.is_none()
                && let Err(e) = single.sanitize_params(ctx)?
            {
                error = Some(e);
            }
            match error {
                Some(e) => {
                    has_error = true;
                    validation.push(Err(e));
                }
                None => validation.push(Ok(())),
            }
        }
        let mut responses: Vec<Value> = Vec::new();
        if has_error
            && to_php_string(&batch_request.get_param("validation")) == "require-all-validate"
        {
            for v in &validation {
                match v {
                    Err(e) => {
                        let r = crate::api::rest_convert_error_to_response(e);
                        responses.push(self.envelope_response(ctx, &r, &Embed::None)?.data);
                    }
                    Ok(()) => responses.push(Value::Null),
                }
            }
            return Ok(RestResponse::with_status(
                json!({"failed": "validation", "responses": responses}),
                207,
            ));
        }
        for (i, single) in requests.iter().enumerate() {
            let single = match single {
                Err(e) => {
                    let r = crate::api::rest_convert_error_to_response(e);
                    responses.push(self.envelope_response(ctx, &r, &Embed::None)?.data);
                    continue;
                }
                Ok(r) => r,
            };
            let clean = single.clone();
            clean.set_url_params(Map::new());
            clean.set_attributes(None);
            clean.set_default_params(Map::new());
            let mut result = None;
            if has_filter(ctx, "rest_pre_dispatch") {
                let mut pre: Option<Result<RestResponse, WpError>> = None;
                if native_filter_active(ctx, "rest_pre_dispatch", "rest_handle_options_request") {
                    pre = crate::api::rest_handle_options_request(ctx, None, self, &clean).map(Ok);
                }
                if has_external_filter(ctx, "rest_pre_dispatch") {
                    let cur = pre
                        .as_ref()
                        .map(result_to_hook_value)
                        .unwrap_or(Value::Null);
                    let v = apply_filters(
                        ctx,
                        "rest_pre_dispatch",
                        cur,
                        &[server_hook_value(), clean.summary_value()],
                    );
                    pre = if truthy(&v) {
                        Some(response_from_hook_value(v))
                    } else {
                        None
                    };
                }
                result = pre
                    .map(|r| r.unwrap_or_else(|e| crate::api::rest_convert_error_to_response(&e)));
            }
            let result = match result {
                Some(r) => r,
                None => {
                    let error = validation[i].clone().err();
                    match &matches[i] {
                        Err(e) => crate::api::rest_convert_error_to_response(e),
                        Ok((route, handler)) => {
                            let mut error = error;
                            if error.is_none() && handler.callback.is_none() {
                                error = Some(WpError::with_data(
                                    "rest_invalid_handler",
                                    tr(ctx, "The handler for the route is invalid"),
                                    json!({"status": 500}),
                                ));
                            }
                            self.respond_to_request(ctx, single, route, handler, error)?
                        }
                    }
                }
            };
            let result = self.post_dispatch(ctx, result, single)?;
            responses.push(self.envelope_response(ctx, &result, &Embed::None)?.data);
        }
        Ok(RestResponse::with_status(
            json!({"responses": responses}),
            207,
        ))
    }
}

/// The `_embed` parameter (`rest_parse_embed_param()`): `false`, `true` or a list of rels.
#[derive(Debug, Clone, PartialEq)]
pub enum Embed {
    None,
    All,
    Rels(Vec<String>),
}

/// `wp_parse_url( $path )` path and query (None when PHP's parse_url fails).
fn parse_url_path_query(url: &str) -> Option<(String, Option<String>)> {
    if url.starts_with("///") || url.contains("://:") {
        return None;
    }
    let no_frag = url.split('#').next().unwrap_or("");
    let (before, query) = match no_frag.split_once('?') {
        Some((a, b)) => (a, Some(b.to_string())),
        None => (no_frag, None),
    };
    let path = if let Some(i) = before.find("://") {
        let rest = &before[i + 3..];
        rest.find('/')
            .map(|j| rest[j..].to_string())
            .unwrap_or_default()
    } else if let Some(rest) = before.strip_prefix("//") {
        rest.find('/')
            .map(|j| rest[j..].to_string())
            .unwrap_or_default()
    } else {
        before.to_string()
    };
    Some((path, query))
}

/// `wp_json_encode( $data, $options )` with PHP `JSON_*` option bits.
pub fn json_encode_with_options(data: &Value, options: i64) -> String {
    let f = rf_core::util::JsonFlags {
        hex_tag: options & 1 != 0,
        hex_amp: options & 2 != 0,
        hex_apos: options & 4 != 0,
        hex_quot: options & 8 != 0,
        unescaped_slashes: options & 64 != 0,
        pretty_print: options & 128 != 0,
        unescaped_unicode: options & 256 != 0,
        preserve_zero_fraction: options & 1024 != 0,
        unescaped_line_terminators: options & 2048 != 0,
    };
    rf_core::util::php_json_encode(data, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_matching() {
        let m = match_route("/wp/v2/posts/(?P<id>[\\d]+)", "/wp/v2/posts/12").unwrap();
        assert_eq!(m["id"], json!("12"));
        assert!(match_route("/wp/v2/posts/(?P<id>[\\d]+)", "/wp/v2/posts/x").is_none());
        assert!(match_route("/wp/v2/posts", "/WP/V2/POSTS").is_some());
        let m = match_route("/a(?:/(?P<x>\\d+))?(?:/(?P<y>\\w+))?", "/a/b").unwrap();
        assert_eq!(m.get("x"), Some(&json!("")));
        assert_eq!(m["y"], json!("b"));
        let m = match_route("/a(?:/(?P<x>\\d+))?(?:/(?P<y>\\w+))?", "/a/1").unwrap();
        assert!(m.get("y").is_none());
        assert_eq!(
            route_display("/wp/v2/posts/(?P<parent>[\\d]+)/revisions/(?P<id>[\\d]+)"),
            "/wp/v2/posts/{parent}/revisions/{id}"
        );
    }

    #[test]
    fn json_options() {
        assert_eq!(
            json_encode_with_options(&json!({"a": "/"}), 0),
            "{\"a\":\"\\/\"}"
        );
        assert_eq!(
            json_encode_with_options(&json!({"a": 1}), 128),
            "{\n    \"a\": 1\n}"
        );
    }
}
