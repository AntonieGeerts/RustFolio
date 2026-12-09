//! `WP_REST_Request` (wp-includes/rest-api/class-wp-rest-request.php).
//!
//! The request behaves like the PHP object handle: every method takes `&self` and mutation
//! goes through interior mutability, so controllers can receive `&RestRequest` and still call
//! `set_param()` (as `create_item()` does with `context`). `clone()` is PHP's `clone`.

use crate::server::RestEndpoint;
use crate::util::{is_php_int_key, tr};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::http::UploadedFile;
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The parameter sources of a request, in PHP's `$this->params` order.
#[derive(Debug, Clone, Default)]
pub struct ParamStore {
    /// `URL` (route regex named groups).
    pub url: Map<String, Value>,
    /// `GET` (query string).
    pub get: Map<String, Value>,
    /// `POST` (form body).
    pub post: Map<String, Value>,
    /// `JSON` (decoded JSON body; `None` until parsed / when not JSON).
    pub json: Option<Value>,
    /// `defaults` (from the matched handler's args).
    pub defaults: Map<String, Value>,
}

impl ParamStore {
    fn source(&self, t: &str) -> Option<&Map<String, Value>> {
        match t {
            "URL" => Some(&self.url),
            "GET" => Some(&self.get),
            "POST" => Some(&self.post),
            "defaults" => Some(&self.defaults),
            _ => None,
        }
    }

    /// `$this->params[$type][$key]` (the JSON source may be a list or scalar).
    fn lookup(&self, t: &str, key: &str) -> Option<&Value> {
        if t == "JSON" {
            return match &self.json {
                Some(Value::Object(m)) => m.get(key),
                Some(Value::Array(a)) => key
                    .parse::<usize>()
                    .ok()
                    .filter(|_| is_php_int_key(key))
                    .and_then(|i| a.get(i)),
                _ => None,
            };
        }
        self.source(t).and_then(|m| m.get(key))
    }

    /// `is_array( $this->params[ $type ] )`.
    fn is_array(&self, t: &str) -> bool {
        if t == "JSON" {
            return matches!(self.json, Some(Value::Object(_)) | Some(Value::Array(_)));
        }
        self.source(t).is_some()
    }

    fn set(&mut self, t: &str, key: &str, value: Value) {
        match t {
            "URL" => {
                self.url.insert(key.to_string(), value);
            }
            "GET" => {
                self.get.insert(key.to_string(), value);
            }
            "POST" => {
                self.post.insert(key.to_string(), value);
            }
            "defaults" => {
                self.defaults.insert(key.to_string(), value);
            }
            "JSON" => match &mut self.json {
                Some(Value::Object(m)) => {
                    m.insert(key.to_string(), value);
                }
                Some(Value::Array(a)) => {
                    let mut m: Map<String, Value> = a
                        .drain(..)
                        .enumerate()
                        .map(|(i, v)| (i.to_string(), v))
                        .collect();
                    m.insert(key.to_string(), value);
                    self.json = Some(Value::Object(m));
                }
                other => {
                    let mut m = Map::new();
                    m.insert(key.to_string(), value);
                    *other = Some(Value::Object(m));
                }
            },
            _ => {}
        }
    }

    fn unset(&mut self, t: &str, key: &str) {
        match t {
            "URL" => {
                self.url.shift_remove(key);
            }
            "GET" => {
                self.get.shift_remove(key);
            }
            "POST" => {
                self.post.shift_remove(key);
            }
            "defaults" => {
                self.defaults.shift_remove(key);
            }
            "JSON" => {
                if let Some(Value::Object(m)) = &mut self.json {
                    m.shift_remove(key);
                }
            }
            _ => {}
        }
    }

    /// All entries of one source (`(array) $this->params[$type]`).
    fn entries(&self, t: &str) -> Vec<(String, Value)> {
        if t == "JSON" {
            return match &self.json {
                Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                Some(Value::Array(a)) => a
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i.to_string(), v.clone()))
                    .collect(),
                Some(Value::Null) | None => Vec::new(),
                Some(other) => vec![("0".to_string(), other.clone())],
            };
        }
        self.source(t)
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }
}

/// Parsed `Content-Type` header (`WP_REST_Request::get_content_type()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentType {
    pub value: String,
    pub r#type: String,
    pub subtype: String,
    pub parameters: String,
}

/// `WP_REST_Request`.
#[derive(Default)]
pub struct RestRequest {
    method: RefCell<String>,
    route: RefCell<String>,
    headers: RefCell<IndexMap<String, Vec<String>>>,
    body: RefCell<Vec<u8>>,
    params: RefCell<ParamStore>,
    files: RefCell<Vec<UploadedFile>>,
    attributes: RefCell<Option<Rc<RestEndpoint>>>,
    parsed_json: Cell<bool>,
    parsed_body: Cell<bool>,
}

impl Clone for RestRequest {
    fn clone(&self) -> Self {
        RestRequest {
            method: RefCell::new(self.method.borrow().clone()),
            route: RefCell::new(self.route.borrow().clone()),
            headers: RefCell::new(self.headers.borrow().clone()),
            body: RefCell::new(self.body.borrow().clone()),
            params: RefCell::new(self.params.borrow().clone()),
            files: RefCell::new(self.files.borrow().clone()),
            attributes: RefCell::new(self.attributes.borrow().clone()),
            parsed_json: Cell::new(self.parsed_json.get()),
            parsed_body: Cell::new(self.parsed_body.get()),
        }
    }
}

impl std::fmt::Debug for RestRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestRequest")
            .field("method", &*self.method.borrow())
            .field("route", &*self.route.borrow())
            .field("params", &*self.params.borrow())
            .finish()
    }
}

static JSON_MEDIA_TYPE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(^|\s|,)application/([\w!#\$&\-\^\.\+]+\+)?json(\+oembed)?($|\s|;|,)").unwrap()
});

/// `wp_is_json_media_type( $media_type )`.
pub fn wp_is_json_media_type(media_type: &str) -> bool {
    JSON_MEDIA_TYPE.is_match(media_type)
}

/// PHP `json_decode( $body, true )` error (code, message) for an invalid document.
fn json_error_for(body: &[u8]) -> (i64, &'static str) {
    if std::str::from_utf8(body).is_err() {
        return (
            5,
            "Malformed UTF-8 characters, possibly incorrectly encoded",
        );
    }
    let s = String::from_utf8_lossy(body);
    // Unescaped control characters inside strings.
    let mut in_str = false;
    let mut esc = false;
    for c in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            } else if (c as u32) < 0x20 {
                return (3, "Control character error, possibly incorrectly encoded");
            }
        } else if c == '"' {
            in_str = true;
        }
    }
    (4, "Syntax error")
}

impl RestRequest {
    /// `new WP_REST_Request( $method, $route )`.
    pub fn new(method: &str, route: &str) -> Self {
        let r = RestRequest::default();
        r.set_method(method);
        r.set_route(route);
        r
    }

    /// `get_method()`.
    pub fn get_method(&self) -> String {
        self.method.borrow().clone()
    }
    /// `set_method()` (upper-cased).
    pub fn set_method(&self, method: &str) {
        *self.method.borrow_mut() = method.to_ascii_uppercase();
    }
    /// `is_method( $method )`.
    pub fn is_method(&self, method: &str) -> bool {
        *self.method.borrow() == method.to_ascii_uppercase()
    }

    /// `get_headers()`.
    pub fn get_headers(&self) -> IndexMap<String, Vec<String>> {
        self.headers.borrow().clone()
    }
    /// `WP_REST_Request::canonicalize_header_name()`.
    pub fn canonicalize_header_name(key: &str) -> String {
        key.to_ascii_lowercase().replace('-', "_")
    }
    /// `get_header( $key )` (multiple values joined with `,`).
    pub fn get_header(&self, key: &str) -> Option<String> {
        self.headers
            .borrow()
            .get(&Self::canonicalize_header_name(key))
            .map(|v| v.join(","))
    }
    /// `get_header_as_array( $key )`.
    pub fn get_header_as_array(&self, key: &str) -> Option<Vec<String>> {
        self.headers
            .borrow()
            .get(&Self::canonicalize_header_name(key))
            .cloned()
    }
    /// `set_header( $key, $value )`.
    pub fn set_header(&self, key: &str, value: Vec<String>) {
        self.headers
            .borrow_mut()
            .insert(Self::canonicalize_header_name(key), value);
    }
    /// `add_header( $key, $value )`.
    pub fn add_header(&self, key: &str, value: Vec<String>) {
        self.headers
            .borrow_mut()
            .entry(Self::canonicalize_header_name(key))
            .or_default()
            .extend(value);
    }
    /// `remove_header( $key )`.
    pub fn remove_header(&self, key: &str) {
        self.headers
            .borrow_mut()
            .shift_remove(&Self::canonicalize_header_name(key));
    }
    /// `set_headers( $headers, $override )` with PHP header values (string or list).
    pub fn set_headers(&self, headers: &Map<String, Value>, override_: bool) {
        if override_ {
            self.headers.borrow_mut().clear();
        }
        for (k, v) in headers {
            let vals = match v {
                Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
                Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
                Value::Null => Vec::new(),
                other => vec![rf_core::php::to_php_string(other)],
            };
            self.set_header(k, vals);
        }
    }

    /// `get_content_type()`.
    pub fn get_content_type(&self) -> Option<ContentType> {
        let value = self.get_header("Content-Type")?;
        if value.is_empty() || value == "0" {
            return None;
        }
        let (mut value, mut parameters) = (value.clone(), String::new());
        if let Some(pos) = value.find(';')
            && pos > 0
        {
            parameters = value[pos + 1..].to_string();
            value = value[..pos].to_string();
        }
        let value = value.to_ascii_lowercase();
        let (t, sub) = value.split_once('/')?;
        Some(ContentType {
            value: value.trim().to_string(),
            r#type: t.trim().to_string(),
            subtype: sub.trim().to_string(),
            parameters: parameters.trim().to_string(),
        })
    }

    /// `is_json_content_type()`.
    pub fn is_json_content_type(&self) -> bool {
        self.get_content_type()
            .is_some_and(|c| wp_is_json_media_type(&c.value))
    }

    /// `get_parameter_order()` without the `rest_request_parameter_order` filter.
    fn parameter_order_raw(&self) -> Vec<&'static str> {
        let mut order = Vec::new();
        if self.is_json_content_type() {
            order.push("JSON");
        }
        let _ = self.parse_json_params();
        let method = self.get_method();
        let body_empty = {
            let b = self.body.borrow();
            b.is_empty() || b.as_slice() == b"0"
        };
        if method != "POST" && !body_empty {
            self.parse_body_params();
        }
        if matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE") {
            order.push("POST");
        }
        order.push("GET");
        order.push("URL");
        order.push("defaults");
        order
    }

    /// `get_parameter_order()` (filter `rest_request_parameter_order`, applied when a
    /// context is given and callbacks are registered; they receive the order and a summary
    /// of the request).
    pub fn get_parameter_order(&self, ctx: Option<&Ctx>) -> Vec<String> {
        let order: Vec<String> = self
            .parameter_order_raw()
            .into_iter()
            .map(str::to_string)
            .collect();
        match ctx {
            Some(ctx) if rf_core::hooks::has_filter(ctx, "rest_request_parameter_order") => {
                let v = rf_core::hooks::apply_filters(
                    ctx,
                    "rest_request_parameter_order",
                    json!(order),
                    &[self.summary_value()],
                );
                crate::util::array_values(&v)
                    .iter()
                    .map(rf_core::php::to_php_string)
                    .collect()
            }
            _ => order,
        }
    }

    fn order(&self) -> Vec<&'static str> {
        self.parameter_order_raw()
    }

    /// `get_param( $key )`: the first source (in parameter order) where the key is set
    /// (non-null). Returns `Value::Null` when absent.
    pub fn get_param(&self, key: &str) -> Value {
        let order = self.order();
        let p = self.params.borrow();
        for t in order {
            if let Some(v) = p.lookup(t, key)
                && !v.is_null()
            {
                return v.clone();
            }
        }
        Value::Null
    }

    /// `$request[ $key ]` as an `Option` (`None` when not set).
    pub fn param(&self, key: &str) -> Option<Value> {
        let v = self.get_param(key);
        (!v.is_null()).then_some(v)
    }

    /// `$request[ $key ]` as a string (`""` when not set).
    pub fn param_str(&self, key: &str) -> String {
        rf_core::php::to_php_string(&self.get_param(key))
    }

    /// `isset( $request[ $key ] )` (`offsetExists`).
    pub fn isset(&self, key: &str) -> bool {
        !self.get_param(key).is_null()
    }

    /// `! empty( $request[ $key ] )`.
    pub fn not_empty(&self, key: &str) -> bool {
        rf_core::php::truthy(&self.get_param(key))
    }

    /// `has_param( $key )` (`array_key_exists`, so explicit nulls count).
    pub fn has_param(&self, key: &str) -> bool {
        let order = self.order();
        let p = self.params.borrow();
        for t in order {
            if p.is_array(t) && p.lookup(t, key).is_some() {
                return true;
            }
        }
        false
    }

    /// `set_param( $key, $value )`.
    pub fn set_param(&self, key: &str, value: Value) {
        let order = self.order();
        let mut p = self.params.borrow_mut();
        let mut found = false;
        for t in &order {
            if *t != "defaults" && p.is_array(t) && p.lookup(t, key).is_some() {
                p.set(t, key, value.clone());
                found = true;
            }
        }
        if !found && let Some(first) = order.first() {
            p.set(first, key, value);
        }
    }

    /// `offsetUnset( $key )`.
    pub fn unset_param(&self, key: &str) {
        let order = self.order();
        let mut p = self.params.borrow_mut();
        for t in order {
            p.unset(t, key);
        }
    }

    /// `get_params()`: all parameters merged (later sources in the order lose). `rest_route`
    /// is removed when pretty permalinks are off.
    pub fn get_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut order = self.order();
        order.reverse();
        let p = self.params.borrow();
        let mut out = Map::new();
        for t in order {
            for (k, v) in p.entries(t) {
                out.insert(k, v);
            }
        }
        if rf_core::options::get_option_str(ctx, "permalink_structure").is_empty() {
            out.shift_remove("rest_route");
        }
        out
    }

    /// `get_url_params()`.
    pub fn get_url_params(&self) -> Map<String, Value> {
        self.params.borrow().url.clone()
    }
    /// `set_url_params()`.
    pub fn set_url_params(&self, params: Map<String, Value>) {
        self.params.borrow_mut().url = params;
    }
    /// `get_query_params()`.
    pub fn get_query_params(&self) -> Map<String, Value> {
        self.params.borrow().get.clone()
    }
    /// `set_query_params()`.
    pub fn set_query_params(&self, params: Map<String, Value>) {
        self.params.borrow_mut().get = params;
    }
    /// `get_body_params()`.
    pub fn get_body_params(&self) -> Map<String, Value> {
        self.params.borrow().post.clone()
    }
    /// `set_body_params()`.
    pub fn set_body_params(&self, params: Map<String, Value>) {
        self.params.borrow_mut().post = params;
    }
    /// `get_file_params()`.
    pub fn get_file_params(&self) -> Vec<UploadedFile> {
        self.files.borrow().clone()
    }
    /// `set_file_params()`.
    pub fn set_file_params(&self, files: Vec<UploadedFile>) {
        *self.files.borrow_mut() = files;
    }
    /// `get_default_params()`.
    pub fn get_default_params(&self) -> Map<String, Value> {
        self.params.borrow().defaults.clone()
    }
    /// `set_default_params()`.
    pub fn set_default_params(&self, params: Map<String, Value>) {
        self.params.borrow_mut().defaults = params;
    }

    /// `get_body()`.
    pub fn get_body(&self) -> Vec<u8> {
        self.body.borrow().clone()
    }
    /// The body as a (lossy UTF-8) string.
    pub fn get_body_str(&self) -> String {
        String::from_utf8_lossy(&self.body.borrow()).into_owned()
    }
    /// `set_body( $data )`.
    pub fn set_body(&self, data: impl Into<Vec<u8>>) {
        *self.body.borrow_mut() = data.into();
        self.parsed_json.set(false);
        self.parsed_body.set(false);
        self.params.borrow_mut().json = None;
    }

    /// `get_json_params()`.
    pub fn get_json_params(&self) -> Option<Value> {
        let _ = self.parse_json_params();
        self.params.borrow().json.clone()
    }

    /// `parse_json_params()`: `Err` with `rest_invalid_json` for an invalid JSON body.
    pub fn parse_json_params(&self) -> Result<(), WpError> {
        if self.parsed_json.get() {
            return Ok(());
        }
        self.parsed_json.set(true);
        if !self.is_json_content_type() {
            return Ok(());
        }
        let body = self.body.borrow().clone();
        if body.is_empty() || body.as_slice() == b"0" {
            return Ok(());
        }
        match serde_json::from_slice::<Value>(&body) {
            Ok(v) => {
                self.params.borrow_mut().json = Some(v);
                Ok(())
            }
            Err(_) => {
                self.parsed_json.set(false);
                let (code, msg) = json_error_for(&body);
                Err(WpError::with_data(
                    "rest_invalid_json",
                    "Invalid JSON body passed.",
                    json!({"status": 400, "json_error_code": code, "json_error_message": msg}),
                ))
            }
        }
    }

    /// `parse_body_params()`.
    fn parse_body_params(&self) {
        if self.parsed_body.get() {
            return;
        }
        self.parsed_body.set(true);
        if let Some(ct) = self.get_content_type()
            && ct.value != "application/x-www-form-urlencoded"
        {
            return;
        }
        let body = self.get_body_str();
        let parsed = rf_core::http::parse_str(&body);
        let mut p = self.params.borrow_mut();
        // array_merge( $params, $this->params['POST'] ): existing POST values win.
        let mut merged = crate::util::to_map(&parsed);
        for (k, v) in p.post.iter() {
            merged.insert(k.clone(), v.clone());
        }
        p.post = merged;
    }

    /// `get_route()`.
    pub fn get_route(&self) -> String {
        self.route.borrow().clone()
    }
    /// `set_route()`.
    pub fn set_route(&self, route: &str) {
        *self.route.borrow_mut() = route.to_string();
    }

    /// `get_attributes()`: the matched handler.
    pub fn get_attributes(&self) -> Option<Rc<RestEndpoint>> {
        self.attributes.borrow().clone()
    }
    /// `set_attributes()`.
    pub fn set_attributes(&self, handler: Option<Rc<RestEndpoint>>) {
        *self.attributes.borrow_mut() = handler;
    }

    /// The schema of a registered arg of the matched handler (`$attributes['args'][$param]`).
    pub fn arg_schema(&self, param: &str) -> Option<Map<String, Value>> {
        self.attributes
            .borrow()
            .as_ref()
            .and_then(|h| h.args.get(param))
            .map(|a| a.schema.clone())
    }

    /// `sanitize_params()`.
    pub fn sanitize_params(&self, ctx: &Ctx) -> RfResult<Result<(), WpError>> {
        let Some(handler) = self.get_attributes() else {
            return Ok(Ok(()));
        };
        if handler.args.is_empty() {
            return Ok(Ok(()));
        }
        let order = self.order();
        let mut invalid_params: Map<String, Value> = Map::new();
        let mut invalid_details: Map<String, Value> = Map::new();
        for t in order {
            let entries = self.params.borrow().entries(t);
            if entries.is_empty() {
                continue;
            }
            for (key, value) in entries {
                let Some(arg) = handler.args.get(&key) else {
                    continue;
                };
                let cb = arg.effective_sanitize_callback();
                let Some(cb) = cb else { continue };
                match crate::server::call_arg_callback(ctx, &cb, &value, self, &key) {
                    Ok(v) => self.params.borrow_mut().set(t, &key, v),
                    Err(RfError::Wp(e)) => {
                        invalid_params
                            .insert(key.clone(), Value::String(e.get_error_messages().join(" ")));
                        invalid_details.insert(
                            key.clone(),
                            crate::api::rest_convert_error_to_response(&e).data,
                        );
                    }
                    Err(other) => return Err(other),
                }
            }
        }
        if !invalid_params.is_empty() {
            let keys: Vec<String> = invalid_params.keys().cloned().collect();
            return Ok(Err(WpError::with_data(
                "rest_invalid_param",
                crate::util::sprintf(&tr(ctx, "Invalid parameter(s): %s"), &[&keys.join(", ")]),
                json!({"status": 400, "params": invalid_params, "details": invalid_details}),
            )));
        }
        Ok(Ok(()))
    }

    /// `has_valid_params()`.
    pub fn has_valid_params(&self, ctx: &Ctx) -> RfResult<Result<(), WpError>> {
        if let Err(e) = self.parse_json_params() {
            let mut e = e;
            if let Some(msgs) = e.errors.get_mut("rest_invalid_json") {
                for m in msgs.iter_mut() {
                    *m = tr(ctx, m);
                }
            }
            return Ok(Err(e));
        }
        let handler = self.get_attributes();
        let empty = IndexMap::new();
        let args = handler.as_ref().map(|h| &h.args).unwrap_or(&empty);
        let mut required: Vec<String> = Vec::new();
        for (key, arg) in args {
            let param = self.get_param(key);
            if arg.schema.get("required") == Some(&Value::Bool(true)) && param.is_null() {
                required.push(key.clone());
            }
        }
        if !required.is_empty() {
            return Ok(Err(WpError::with_data(
                "rest_missing_callback_param",
                crate::util::sprintf(
                    &tr(ctx, "Missing parameter(s): %s"),
                    &[&required.join(", ")],
                ),
                json!({"status": 400, "params": required}),
            )));
        }
        let mut invalid_params: Map<String, Value> = Map::new();
        let mut invalid_details: Map<String, Value> = Map::new();
        for (key, arg) in args {
            let param = self.get_param(key);
            if param.is_null() {
                continue;
            }
            let Some(cb) = arg.validate_callback_spec() else {
                continue;
            };
            match crate::server::call_arg_callback(ctx, &cb, &param, self, key) {
                Ok(Value::Bool(false)) => {
                    invalid_params
                        .insert(key.clone(), Value::String(tr(ctx, "Invalid parameter.")));
                }
                Ok(_) => {}
                Err(RfError::Wp(e)) => {
                    invalid_params
                        .insert(key.clone(), Value::String(e.get_error_messages().join(" ")));
                    invalid_details.insert(
                        key.clone(),
                        crate::api::rest_convert_error_to_response(&e).data,
                    );
                }
                Err(other) => return Err(other),
            }
        }
        if !invalid_params.is_empty() {
            let keys: Vec<String> = invalid_params.keys().cloned().collect();
            return Ok(Err(WpError::with_data(
                "rest_invalid_param",
                crate::util::sprintf(&tr(ctx, "Invalid parameter(s): %s"), &[&keys.join(", ")]),
                json!({"status": 400, "params": invalid_params, "details": invalid_details}),
            )));
        }
        if let Some(h) = &handler
            && let Some(cb) = &h.validate_callback
        {
            match cb(ctx, self) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(Err(WpError::with_data(
                        "rest_invalid_params",
                        tr(ctx, "Invalid parameters."),
                        json!({"status": 400}),
                    )));
                }
                Err(RfError::Wp(e)) => return Ok(Err(*e)),
                Err(other) => return Err(other),
            }
        }
        Ok(Ok(()))
    }

    /// `WP_REST_Request::from_url( $url )` (filter `rest_request_from_url` is applied only
    /// when it has callbacks; they receive the URL).
    pub fn from_url(ctx: &Ctx, url: &str) -> Option<RestRequest> {
        let (before_frag, _) = url.split_once('#').unwrap_or((url, ""));
        let (_, query) = before_frag.split_once('?').unwrap_or((before_frag, ""));
        let mut query_params = crate::util::to_map(&rf_formatting::text::wp_parse_str(ctx, query));
        let api_root = rf_core::links::rest_url(ctx, "");
        let mut route: Option<String> = None;
        if !rf_core::options::get_option_str(ctx, "permalink_structure").is_empty()
            && url.starts_with(&api_root)
        {
            let root = rf_core::util::untrailingslashit(&api_root);
            let part = &url[root.len()..];
            let path = part.split(['?', '#']).next().unwrap_or("");
            route = Some(path.to_string());
        } else if let Some(r) = query_params
            .get("rest_route")
            .filter(|v| rf_core::php::truthy(v))
            .cloned()
        {
            route = Some(rf_core::php::to_php_string(&r));
            query_params.shift_remove("rest_route");
        }
        let req = match route {
            Some(r) if !r.is_empty() && r != "0" => {
                let req = RestRequest::new("GET", &r);
                req.set_query_params(query_params);
                Some(req)
            }
            _ => None,
        };
        if rf_core::hooks::has_filter(ctx, "rest_request_from_url") {
            let v = rf_core::hooks::apply_filters(
                ctx,
                "rest_request_from_url",
                match &req {
                    Some(r) => r.summary_value(),
                    None => Value::Bool(false),
                },
                &[json!(url)],
            );
            if !rf_core::php::truthy(&v) {
                return None;
            }
        }
        req
    }

    /// A read-only summary of the request passed to Value-based hooks in place of the PHP
    /// object: `{"__class":"WP_REST_Request","method","route","params","headers"}`.
    pub fn summary_value(&self) -> Value {
        let p = self.params.borrow();
        let mut params = Map::new();
        for t in ["defaults", "URL", "GET", "POST", "JSON"] {
            for (k, v) in p.entries(t) {
                params.insert(k, v);
            }
        }
        let headers: Map<String, Value> = self
            .headers
            .borrow()
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        json!({
            "__class": "WP_REST_Request",
            "method": self.get_method(),
            "route": self.get_route(),
            "params": params,
            "url_params": p.url.clone(),
            "query_params": p.get.clone(),
            "body_params": p.post.clone(),
            "json_params": p.json.clone(),
            "headers": headers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_media_types() {
        assert!(wp_is_json_media_type("application/json"));
        assert!(wp_is_json_media_type("application/vnd.api+json"));
        assert!(wp_is_json_media_type("application/json+oembed"));
        assert!(!wp_is_json_media_type("text/json"));
        assert!(!wp_is_json_media_type("application/x-www-form-urlencoded"));
    }

    #[test]
    fn parameter_order_and_lookup() {
        let r = RestRequest::new("post", "/wp/v2/posts");
        r.set_header(
            "Content-Type",
            vec!["application/json; charset=utf-8".into()],
        );
        r.set_body(r#"{"title":"J","n":null}"#);
        let mut q = Map::new();
        q.insert("title".into(), json!("Q"));
        q.insert("page".into(), json!("2"));
        r.set_query_params(q);
        assert_eq!(r.get_param("title"), json!("J"));
        assert_eq!(r.get_param("page"), json!("2"));
        assert!(r.has_param("n"));
        assert!(!r.isset("n"));
        r.set_param("title", json!("X"));
        assert_eq!(r.get_param("title"), json!("X"));
        assert_eq!(r.get_query_params()["title"], json!("X"));
        let ct = r.get_content_type().unwrap();
        assert_eq!(ct.value, "application/json");
        assert_eq!(ct.parameters, "charset=utf-8");
    }

    #[test]
    fn invalid_json() {
        let r = RestRequest::new("POST", "/x");
        r.set_header("content-type", vec!["application/json".into()]);
        r.set_body("{bad");
        let e = r.parse_json_params().unwrap_err();
        assert_eq!(e.get_error_code(), "rest_invalid_json");
        assert_eq!(e.get_error_data(None).unwrap()["json_error_code"], json!(4));
    }
}
