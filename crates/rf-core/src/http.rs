//! Framework-independent HTTP request/response types. The server binary converts
//! axum/hyper types to and from these, so library crates never depend on a web framework.

use crate::Value;
use indexmap::IndexMap;
use serde_json::Map;

/// An uploaded file (`$_FILES` entry). `field` is the form field name (e.g. `async-upload`).
#[derive(Debug, Clone, Default)]
pub struct UploadedFile {
    pub field: String,
    pub name: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// The incoming request (`$_SERVER`, `$_GET`, `$_POST`, `$_COOKIE`, `$_FILES`).
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// Upper-case method.
    pub method: String,
    /// Raw path, still percent-encoded, without query string (e.g. `/2024/01/hello-world/`).
    pub path: String,
    /// Raw query string without `?`.
    pub query_string: String,
    /// Lower-cased header names. Multiple values joined with ", ".
    pub headers: IndexMap<String, String>,
    pub cookies: IndexMap<String, String>,
    /// `$_GET` parsed PHP-style (supports `a[]=1&b[x]=2`).
    pub get: Value,
    /// `$_POST` parsed PHP-style (urlencoded or multipart fields).
    pub post: Value,
    pub files: Vec<UploadedFile>,
    /// Raw body (`php://input`).
    pub body: Vec<u8>,
    pub remote_addr: String,
    /// True when the request arrived over HTTPS (or X-Forwarded-Proto: https).
    pub https: bool,
    /// Host header value.
    pub host: String,
    /// `$_SERVER['SERVER_PROTOCOL']` (`HTTP/1.0`, `HTTP/1.1`, `HTTP/2.0` ...), filled by the
    /// server from the request's HTTP version. Empty = unknown; read it through
    /// [`Request::server_protocol`], which defaults to `HTTP/1.1`.
    pub protocol: String,
}

impl Request {
    /// Build a simple GET request (useful for tests / internal sub-requests).
    pub fn get(path_and_query: &str) -> Request {
        let (path, qs) = path_and_query.split_once('?').unwrap_or((path_and_query, ""));
        Request {
            method: "GET".into(),
            path: path.into(),
            query_string: qs.into(),
            get: parse_str(qs),
            post: Value::Object(Map::new()),
            host: "localhost".into(),
            remote_addr: "127.0.0.1".into(),
            protocol: "HTTP/1.1".into(),
            ..Default::default()
        }
    }

    /// `$_SERVER['SERVER_PROTOCOL']`, `HTTP/1.1` when the server did not record one.
    pub fn server_protocol(&self) -> &str {
        if self.protocol.is_empty() { "HTTP/1.1" } else { &self.protocol }
    }

    /// `wp_get_server_protocol()`: `SERVER_PROTOCOL` when it is `HTTP/1.1`, `HTTP/2`,
    /// `HTTP/2.0` or `HTTP/3`, otherwise `HTTP/1.0`.
    pub fn wp_get_server_protocol(&self) -> &str {
        let p = self.server_protocol();
        if matches!(p, "HTTP/1.1" | "HTTP/2" | "HTTP/2.0" | "HTTP/3") { p } else { "HTTP/1.0" }
    }

    /// `$_GET[name]` as a string (only scalar values).
    pub fn query(&self, name: &str) -> Option<&str> {
        self.get.get(name).and_then(Value::as_str)
    }
    /// `$_POST[name]` as a string.
    pub fn form(&self, name: &str) -> Option<&str> {
        self.post.get(name).and_then(Value::as_str)
    }
    /// `$_REQUEST[name]` (POST wins over GET, as with WordPress' default `request_order`).
    pub fn param(&self, name: &str) -> Option<&str> {
        self.form(name).or_else(|| self.query(name))
    }
    /// `$_REQUEST[name]` as a raw value (may be an array).
    pub fn param_value(&self, name: &str) -> Option<&Value> {
        self.post.get(name).or_else(|| self.get.get(name))
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.get(name).map(String::as_str)
    }
    pub fn is_post(&self) -> bool {
        self.method == "POST"
    }
    /// `$_SERVER['REQUEST_URI']`.
    pub fn request_uri(&self) -> String {
        if self.query_string.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, self.query_string)
        }
    }
    pub fn user_agent(&self) -> &str {
        self.header("user-agent").unwrap_or("")
    }
    pub fn file(&self, field: &str) -> Option<&UploadedFile> {
        self.files.iter().find(|f| f.field == field)
    }
    /// Parse the body as JSON if the content type says so.
    pub fn json_body(&self) -> Option<Value> {
        let ct = self.header("content-type").unwrap_or("");
        if ct.contains("json") {
            serde_json::from_slice(&self.body).ok()
        } else {
            None
        }
    }
}

/// Response under construction / final response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    /// Header list (names case-preserved). Set-Cookie may appear multiple times.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Default for Response {
    fn default() -> Self {
        Response { status: 200, headers: Vec::new(), body: Vec::new() }
    }
}

impl Response {
    pub fn new(status: u16) -> Self {
        Response { status, ..Default::default() }
    }
    /// HTML response with `Content-Type: text/html; charset=UTF-8`.
    pub fn html(body: impl Into<String>) -> Self {
        let mut r = Response::new(200);
        r.set_header("Content-Type", "text/html; charset=UTF-8");
        r.body = body.into().into_bytes();
        r
    }
    pub fn text(body: impl Into<String>, content_type: &str) -> Self {
        let mut r = Response::new(200);
        r.set_header("Content-Type", content_type);
        r.body = body.into().into_bytes();
        r
    }
    /// JSON response (`wp_send_json`).
    pub fn json(v: &Value) -> Self {
        let mut r = Response::new(200);
        r.set_header("Content-Type", "application/json; charset=UTF-8");
        r.body = serde_json::to_vec(v).unwrap_or_default();
        r
    }
    /// `wp_redirect()` (`X-Redirect-By: WordPress` like core).
    pub fn redirect(location: &str, status: u16) -> Self {
        let mut r = Response::new(status);
        r.set_header("Location", location);
        r.set_header("X-Redirect-By", "WordPress");
        r
    }
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
    /// Replace any header of the same name.
    pub fn set_header(&mut self, name: &str, value: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_string(), value.to_string()));
    }
    /// Append a header (allows duplicates, e.g. Set-Cookie, Link).
    pub fn add_header(&mut self, name: &str, value: &str) {
        self.headers.push((name.to_string(), value.to_string()));
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn remove_header(&mut self, name: &str) {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }
    pub fn body_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }
}

/// Status text for a code (`get_status_header_desc()`).
pub fn status_desc(code: u16) -> &'static str {
    match code {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

fn urldecode(s: &str) -> String {
    let s = s.replace('+', " ");
    percent_encoding::percent_decode_str(&s).decode_utf8_lossy().into_owned()
}

/// PHP's request-variable limits (`php.ini` defaults: `max_input_vars = 1000`,
/// `max_input_nesting_level = 64`). They apply to `$_GET`, `$_POST`, `$_COOKIE` and
/// `parse_str()` exactly as in PHP and bound the work and the nesting depth any request
/// can cause (a deeply nested `a[x][x]…` query string used to overflow the stack).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputLimits {
    pub max_input_vars: usize,
    pub max_input_nesting_level: usize,
}

impl Default for InputLimits {
    fn default() -> Self {
        InputLimits { max_input_vars: 1000, max_input_nesting_level: 64 }
    }
}

/// An array under construction (PHP `HashTable` with `nNextFreeElement`, so `[]` appends
/// are O(1)).
#[derive(Debug, Default)]
struct PhpArr {
    map: IndexMap<String, PhpNode>,
    /// `nNextFreeElement`; `None` = `ZEND_LONG_MIN` (no integer key yet).
    next: Option<i64>,
}

#[derive(Debug)]
enum PhpNode {
    Leaf(Value),
    Arr(PhpArr),
}

/// PHP's numeric-string array keys (`ZEND_HANDLE_NUMERIC_STR`): `0`, `-?[1-9][0-9]*` in range.
fn php_int_key(k: &str) -> Option<i64> {
    let digits = k.strip_prefix('-').unwrap_or(k);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || (digits.starts_with('0') && k != "0") {
        return None;
    }
    k.parse::<i64>().ok()
}

impl PhpArr {
    fn note_key(&mut self, k: &str) {
        if let Some(i) = php_int_key(k)
            && self.next.is_none_or(|n| i >= n)
        {
            self.next = i.checked_add(1).or(self.next);
        }
    }
    /// `$a[] = …`; `None` when the next index would overflow (PHP: "Cannot add element").
    fn append(&mut self, node: PhpNode) -> Option<&mut PhpNode> {
        let idx = self.next.unwrap_or(0);
        if self.next == Some(i64::MAX) && self.map.contains_key(&i64::MAX.to_string()) {
            return None;
        }
        let key = idx.to_string();
        self.next = Some(idx.saturating_add(1));
        let (i, _) = self.map.insert_full(key, node);
        self.map.get_index_mut(i).map(|(_, v)| v)
    }
    fn set(&mut self, k: String, node: PhpNode) -> &mut PhpNode {
        self.note_key(&k);
        // PHP keeps the position of an existing key (hash update).
        let (i, _) = self.map.insert_full(k, node);
        self.map.get_index_mut(i).map(|(_, v)| v).expect("just inserted")
    }
    /// The array at `k`, replacing a scalar (PHP: `zval_ptr_dtor` + `array_init`).
    fn child_arr(&mut self, k: String) -> &mut PhpArr {
        if !matches!(self.map.get(&k), Some(PhpNode::Arr(_))) {
            self.set(k.clone(), PhpNode::Arr(PhpArr::default()));
        }
        match self.map.get_mut(&k) {
            Some(PhpNode::Arr(a)) => a,
            _ => unreachable!("child_arr: just set"),
        }
    }
    /// Convert to a [`Value`]: arrays keyed exactly `0..n-1` become lists. Recursion depth is
    /// bounded by `max_input_nesting_level`.
    fn into_value(self) -> Value {
        let is_list = !self.map.is_empty() && self.map.keys().enumerate().all(|(i, k)| php_int_key(k) == Some(i as i64));
        if is_list {
            Value::Array(self.map.into_values().map(PhpNode::into_value).collect())
        } else {
            Value::Object(self.map.into_iter().map(|(k, v)| (k, v.into_value())).collect())
        }
    }
}

impl PhpNode {
    fn into_value(self) -> Value {
        match self {
            PhpNode::Leaf(v) => v,
            PhpNode::Arr(a) => a.into_value(),
        }
    }
}

/// Builds a PHP superglobal the way `php_register_variable_ex()` does: `a[b][]=…` keys,
/// `.`/` ` → `_` in top-level names, `max_input_vars` and `max_input_nesting_level`
/// (a variable nested deeper than the limit removes its whole top-level variable, like PHP).
#[derive(Debug, Default)]
pub struct PhpVars {
    root: PhpArr,
    count: usize,
    limits: InputLimits,
    /// `max_input_vars` was exceeded (PHP warns "Input variables exceeded").
    pub vars_exceeded: bool,
    /// A variable exceeded `max_input_nesting_level`.
    pub nesting_exceeded: bool,
}

impl PhpVars {
    pub fn new(limits: InputLimits) -> PhpVars {
        PhpVars { limits, ..Default::default() }
    }

    /// Count one input variable; `false` once `max_input_vars` is exceeded (stop parsing).
    pub fn count_var(&mut self) -> bool {
        self.count += 1;
        if self.count > self.limits.max_input_vars {
            self.vars_exceeded = true;
            return false;
        }
        true
    }

    /// [`PhpVars::count_var`] + [`PhpVars::register`]; `false` once the limit is exceeded.
    pub fn add(&mut self, key: &str, val: Value) -> bool {
        if !self.count_var() {
            return false;
        }
        self.register(key, val);
        true
    }

    /// `php_register_variable_ex()` (without the `max_input_vars` count).
    pub fn register(&mut self, key: &str, val: Value) {
        let key = key.trim_start_matches(' ');
        let (base_raw, mut rest) = match key.find('[') {
            Some(i) => (&key[..i], Some(&key[i..])),
            None => (key, None),
        };
        let mut base: String = base_raw.chars().map(|c| if c == ' ' || c == '.' { '_' } else { c }).collect();
        if base.is_empty() {
            return;
        }
        // Parse the `[…]` segments (None = `[]`).
        let mut segs: Vec<Option<&str>> = Vec::new();
        let mut level = 0usize;
        while let Some(r) = rest {
            level += 1;
            if level > self.limits.max_input_nesting_level {
                self.nesting_exceeded = true;
                self.root.map.shift_remove(&base);
                return;
            }
            let inner = &r[1..];
            let after_space = inner.strip_prefix(' ').unwrap_or(inner);
            let tail = if let Some(t) = after_space.strip_prefix(']') {
                segs.push(None);
                t
            } else {
                match inner.find(']') {
                    Some(e) => {
                        segs.push(Some(&inner[..e]));
                        &inner[e + 1..]
                    }
                    None => {
                        if segs.is_empty() {
                            // `b[x=1` → `b_x`: not an index; PHP un-terminates the name.
                            base.push('_');
                            base.extend(inner.chars().map(|c| if matches!(c, ' ' | '.' | '[') { '_' } else { c }));
                        }
                        break;
                    }
                }
            };
            rest = tail.starts_with('[').then_some(tail);
        }
        if segs.is_empty() {
            self.root.set(base, PhpNode::Leaf(val));
            return;
        }
        let last = segs.len() - 1;
        let mut cur = self.root.child_arr(base);
        for (i, seg) in segs.into_iter().enumerate() {
            if i == last {
                match seg {
                    None => {
                        cur.append(PhpNode::Leaf(val));
                    }
                    Some(k) => {
                        cur.set(k.to_string(), PhpNode::Leaf(val));
                    }
                }
                return;
            }
            cur = match seg {
                None => match cur.append(PhpNode::Arr(PhpArr::default())) {
                    Some(PhpNode::Arr(a)) => a,
                    _ => return,
                },
                Some(k) => cur.child_arr(k.to_string()),
            };
        }
    }

    /// The finished superglobal (always an object at the top level).
    pub fn finish(self) -> Value {
        if self.root.map.is_empty() {
            return Value::Object(Map::new());
        }
        Value::Object(self.root.map.into_iter().map(|(k, v)| (k, v.into_value())).collect())
    }
}

/// PHP `parse_str()`: `a=1&b[]=2&b[]=3&c[x][y]=4` → `{"a":"1","b":["2","3"],"c":{"x":{"y":"4"}}}`.
/// Later duplicates win for scalar keys, like PHP. PHP's default [`InputLimits`] apply.
pub fn parse_str(qs: &str) -> Value {
    parse_str_limited(qs, InputLimits::default()).finish()
}

/// [`parse_str`] with explicit limits, returning the builder (to inspect the limit flags or
/// to add more variables).
pub fn parse_str_limited(qs: &str, limits: InputLimits) -> PhpVars {
    let mut vars = PhpVars::new(limits);
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        if !vars.count_var() {
            break;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        vars.register(&urldecode(k), Value::String(urldecode(v)));
    }
    vars
}

/// Normalize: objects whose keys are exactly 0..n-1 become arrays (recursively). Iterative,
/// so arbitrarily deep values cannot overflow the stack.
pub fn normalize_lists(v: Value) -> Value {
    enum Frame {
        Obj(serde_json::map::IntoIter, Map<String, Value>, Option<String>),
        Arr(std::vec::IntoIter<Value>, Vec<Value>),
    }
    enum Step {
        Leaf(Value),
        Open(Frame),
    }
    fn enter(v: Value) -> Step {
        match v {
            Value::Object(m) => Step::Open(Frame::Obj(m.into_iter(), Map::new(), None)),
            Value::Array(a) => Step::Open(Frame::Arr(a.into_iter(), Vec::new())),
            o => Step::Leaf(o),
        }
    }
    fn finish(f: Frame) -> Value {
        match f {
            Frame::Obj(_, m, _) => {
                let is_list = !m.is_empty() && m.keys().enumerate().all(|(i, k)| k == &i.to_string());
                if is_list { Value::Array(m.into_iter().map(|(_, v)| v).collect()) } else { Value::Object(m) }
            }
            Frame::Arr(_, a) => Value::Array(a),
        }
    }
    let mut stack = match enter(v) {
        Step::Leaf(leaf) => return leaf,
        Step::Open(f) => vec![f],
    };
    let mut ret: Option<Value> = None;
    loop {
        let top = stack.last_mut().expect("non-empty stack");
        if let Some(r) = ret.take() {
            match top {
                Frame::Obj(_, out, key) => {
                    out.insert(key.take().unwrap_or_default(), r);
                }
                Frame::Arr(_, out) => out.push(r),
            }
        }
        let child = match top {
            Frame::Obj(it, _, key) => it.next().map(|(k, v)| {
                *key = Some(k);
                v
            }),
            Frame::Arr(it, _) => it.next(),
        };
        match child {
            Some(c) => match enter(c) {
                Step::Leaf(leaf) => ret = Some(leaf),
                Step::Open(f) => stack.push(f),
            },
            None => {
                let done = finish(stack.pop().expect("non-empty stack"));
                if stack.is_empty() {
                    return done;
                }
                ret = Some(done);
            }
        }
    }
}

/// Parse a Cookie header (`$_COOKIE`; at most `max_input_vars` cookies, like PHP).
pub fn parse_cookies(header: &str) -> IndexMap<String, String> {
    let max = InputLimits::default().max_input_vars;
    let mut m = IndexMap::new();
    for (n, part) in header.split(';').filter(|p| !p.trim().is_empty()).enumerate() {
        if n >= max {
            break;
        }
        let part = part.trim();
        if let Some((k, v)) = part.split_once('=') {
            m.insert(urldecode(k.trim()), urldecode(v.trim()));
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn php_parse_str() {
        let v = parse_str("a=1&b[]=2&b[]=3&c[x][y]=4&d+e=f%20g&a=9");
        assert_eq!(v, json!({"a":"9","b":["2","3"],"c":{"x":{"y":"4"}},"d_e":"f g"}));
    }

    /// Expected values captured from PHP 8.3 `parse_str()` + `json_encode()`.
    #[test]
    fn php_parse_str_edge_cases() {
        let v = parse_str("a[]=1&a[]=2&a[5]=x&a[]=3&a[-3]=y&a[]=4&a[05]=z&a[]=w&b[x=1&c[x]y=2&d[x][=3& e.f=4&g[a.b]=5");
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"a":{"0":"1","1":"2","5":"x","6":"3","-3":"y","7":"4","05":"z","8":"w"},"b_x":"1","c":{"x":"2"},"d":{"x":"3"},"e_f":"4","g":{"a.b":"5"}}"#
        );
        let v = parse_str("a[ x]=1&a[ ]=2&a[  y]=3");
        assert_eq!(serde_json::to_string(&v).unwrap(), r#"{"a":{" x":"1","0":"2","  y":"3"}}"#);
        let v = parse_str("a[-3]=y&a[]=z");
        assert_eq!(serde_json::to_string(&v).unwrap(), r#"{"a":{"-3":"y","-2":"z"}}"#);
        let v = parse_str(" b=1&  c=2&a=1&a[]=2&x[]=1&x=3&[y]=1&=z");
        assert_eq!(serde_json::to_string(&v).unwrap(), r#"{"b":"1","c":"2","a":["2"],"x":"3"}"#);
    }

    /// PHP: 64 levels are kept; a 65th removes the whole top-level variable (also an existing one).
    #[test]
    fn php_nesting_limit() {
        let k64 = format!("a{}", "[x]".repeat(64));
        let v = parse_str(&format!("{k64}=1&b=2"));
        let mut cur = &v["a"];
        for _ in 0..64 {
            cur = &cur["x"];
        }
        assert_eq!(cur, &json!("1"));
        let k65 = format!("a{}", "[x]".repeat(65));
        assert_eq!(parse_str(&format!("{k65}=1&b=2")), json!({"b":"2"}));
        assert_eq!(parse_str(&format!("a=5&{k65}=1&b=2")), json!({"b":"2"}));
        assert_eq!(parse_str(&format!("a[q]=5&{k65}=1&b=2")), json!({"b":"2"}));
        // 10k-deep keys are cheap and do not recurse.
        let deep = format!("a{}=1&z=1", "[x]".repeat(10_000));
        assert_eq!(parse_str(&deep), json!({"z":"1"}));
        assert_eq!(parse_str("a[[[[[]]]]]=1&z=1"), json!({"a":{"[[[[":"1"},"z":"1"}));
    }

    /// PHP: `max_input_vars` counts non-empty pairs (also `=x` with an empty name) and stops.
    #[test]
    fn php_max_input_vars() {
        let l = InputLimits { max_input_vars: 2, max_input_nesting_level: 64 };
        assert_eq!(parse_str_limited("a=1&&b=2&c=3", l).finish(), json!({"a":"1","b":"2"}));
        assert_eq!(parse_str_limited("a=1&=x&b=2&c=3", l).finish(), json!({"a":"1"}));
        assert_eq!(parse_str_limited("a=1&b&c=3", l).finish(), json!({"a":"1","b":""}));
        let qs: String = (0..100_000).map(|i| format!("v{i}=1&")).collect();
        let v = parse_str(&qs);
        assert_eq!(v.as_object().unwrap().len(), 1000);
        let cookies: String = (0..5000).map(|i| format!("c{i}=1; ")).collect();
        assert_eq!(parse_cookies(&cookies).len(), 1000);
    }

    /// `[]` appends are O(1): 100k appends in one variable stay fast (default limits allow
    /// only 1000 variables, so use a raised limit to stress the append path).
    #[test]
    fn append_is_linear() {
        let l = InputLimits { max_input_vars: 200_000, max_input_nesting_level: 64 };
        let qs = "a[]=1&".repeat(100_000);
        let t = std::time::Instant::now();
        let v = parse_str_limited(&qs, l).finish();
        assert_eq!(v["a"].as_array().unwrap().len(), 100_000);
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    }

    #[test]
    fn normalize_lists_is_iterative() {
        let mut v = json!("x");
        for _ in 0..100_000 {
            let mut m = Map::new();
            m.insert("0".into(), v);
            v = Value::Object(m);
        }
        let mut out = normalize_lists(v);
        let mut depth = 0;
        while let Value::Array(mut a) = out {
            depth += 1;
            out = a.pop().unwrap();
        }
        assert_eq!((depth, out), (100_000, json!("x")));
        assert_eq!(normalize_lists(json!({"0":{"1":"a","0":"b"},"x":{"0":"c"}})), json!({"0":{"1":"a","0":"b"},"x":["c"]}));
    }
}
