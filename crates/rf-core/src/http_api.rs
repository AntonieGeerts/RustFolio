//! The WordPress HTTP API (`wp-includes/http.php`, `WP_Http`) and the small response
//! helpers of functions.php / http.php that every entry script uses:
//!
//! * `wp_remote_request()` / `wp_remote_get|post|head()`, the `wp_safe_remote_*()`
//!   variants, `wp_remote_retrieve_*()` (methods of [`HttpResponse`]),
//!   `wp_http_validate_url()`, `WP_Http::block_request()`, `wp_get_http_headers()`,
//!   with every filter/action of `WP_Http::request()`: `http_request_timeout`,
//!   `http_request_redirection_count`, `http_request_version`, `http_headers_useragent`,
//!   `http_request_reject_unsafe_urls`, `http_request_args`, `pre_http_request` (a non-`false`
//!   value short-circuits the request: tests mock remote sites with it), `http_api_debug`,
//!   `http_response`, `block_local_requests`, `http_request_host_is_external`,
//!   `http_allowed_safe_ports`, `https_ssl_verify`.
//! * The transport is the [`HttpTransport`] registry slot when installed, otherwise a
//!   blocking `ureq` client ([`ureq_transport`]); non-blocking requests (`'blocking' =>
//!   false`, e.g. `spawn_cron()`) run on a detached thread. Transport failures are
//!   `WP_Error( 'http_request_failed', … )` like WordPress.
//! * `wp_send_json()`, `wp_send_json_success()`, `wp_send_json_error()`, `wp_die()` through
//!   the [`WpDieHandler`] slot, `get_http_origin()`, `get_allowed_http_origins()`,
//!   `is_allowed_http_origin()`, `send_origin_headers()`, `send_nosniff_header()`.
//!
//! (`nocache_headers()` is `rf_auth::redirect::nocache_headers`.)
// `WpError` is PHP's WP_Error: functions returning `bool|WP_Error`-like results keep it
// unboxed (as rf-xmlrpc's callers expect) instead of boxing it only to silence the lint.
#![allow(clippy::result_large_err)]

use crate::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action};
use crate::l10n::__;
use crate::php::{to_php_string, truthy, value_intval};
use crate::url::{parse_url, wp_kses_bad_protocol};
use crate::{Ctx, Response, RfError, Value, WpError, json};
use serde_json::Map;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

/// `WpOrg\Requests\Requests`, the transport class name passed to `http_api_debug`.
const TRANSPORT_CLASS: &str = "WpOrg\\Requests\\Requests";

/// A PHP string from raw bytes: `Value::String` when valid UTF-8, else the binary marker
/// `{"__class": "__binary", "base64": …}` (rf-xmlrpc's convention for byte strings).
pub fn bytes_value(b: Vec<u8>) -> Value {
    use base64::Engine;
    match String::from_utf8(b) {
        Ok(s) => Value::String(s),
        Err(e) => json!({"__class": "__binary", "base64": base64::engine::general_purpose::STANDARD.encode(e.into_bytes())}),
    }
}

/// The bytes of a PHP string value (see [`bytes_value`]); `None` for non-strings.
pub fn value_bytes(v: &Value) -> Option<Vec<u8>> {
    use base64::Engine;
    match v {
        Value::String(s) => Some(s.as_bytes().to_vec()),
        Value::Object(_) if v.get("__class").and_then(Value::as_str) == Some("__binary") => {
            base64::engine::general_purpose::STANDARD.decode(v.get("base64").and_then(Value::as_str).unwrap_or("")).ok()
        }
        _ => None,
    }
}

/// `(key, value)` pairs of a PHP array value (lists are 0-indexed).
fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        Value::Object(m) if v.get("__class").is_none() => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
        _ => Vec::new(),
    }
}

/// PHP `(float)` of a value.
fn float_of(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => crate::php::floatval(s),
        Value::Bool(b) => f64::from(u8::from(*b)),
        other => value_intval(other) as f64,
    }
}

/// The arguments of `WP_Http::request()`. `None` fields take WordPress' (filtered)
/// defaults; everything else is passed explicitly, like keys of PHP's `$args` array.
#[derive(Debug, Clone)]
pub struct HttpArgs {
    /// `method` (GET, POST, HEAD …).
    pub method: String,
    /// `timeout` in seconds (default: `http_request_timeout`, 5).
    pub timeout: Option<f64>,
    /// `redirection`: maximum redirects followed (default: `http_request_redirection_count`,
    /// 5; 0 for HEAD requests).
    pub redirection: Option<u32>,
    /// `httpversion` (default: `http_request_version`, `1.0`).
    pub httpversion: Option<String>,
    /// `user-agent` (default: `http_headers_useragent`, `WordPress/{version}; {home}`).
    pub user_agent: Option<String>,
    /// `reject_unsafe_urls` (default: `http_request_reject_unsafe_urls`, false;
    /// `wp_safe_remote_*()` set it).
    pub reject_unsafe_urls: Option<bool>,
    /// `blocking` (default true). Non-blocking requests return an empty response at once.
    pub blocking: bool,
    /// Request headers.
    pub headers: Vec<(String, String)>,
    /// `cookies` (name => value).
    pub cookies: Vec<(String, String)>,
    /// Request body (`None` = no body). Form bodies are already `http_build_query()`-encoded.
    pub body: Option<Vec<u8>>,
    /// Whether `body` is a form (sets `Content-Type: application/x-www-form-urlencoded`).
    pub form_body: bool,
    /// `sslverify` (default true; filtered by `https_ssl_verify`).
    pub sslverify: bool,
    /// `limit_response_size` in bytes.
    pub limit_response_size: Option<usize>,
}

impl Default for HttpArgs {
    fn default() -> Self {
        HttpArgs {
            method: "GET".into(),
            timeout: None,
            redirection: None,
            httpversion: None,
            user_agent: None,
            reject_unsafe_urls: None,
            blocking: true,
            headers: Vec::new(),
            cookies: Vec::new(),
            body: None,
            form_body: false,
            sslverify: true,
            limit_response_size: None,
        }
    }
}

impl HttpArgs {
    /// The PHP `$parsed_args` array passed to the HTTP filters (unset optional fields are
    /// shown with WordPress' unfiltered defaults).
    pub fn to_value(&self) -> Value {
        let headers: Map<String, Value> = self.headers.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect();
        let cookies: Map<String, Value> = self.cookies.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect();
        let mut m = Map::new();
        m.insert("method".into(), json!(self.method));
        m.insert("timeout".into(), self.timeout.map_or(json!(5), php_number));
        m.insert("redirection".into(), json!(self.redirection.unwrap_or(5)));
        m.insert("httpversion".into(), json!(self.httpversion.clone().unwrap_or_else(|| "1.0".into())));
        m.insert("user-agent".into(), json!(self.user_agent.clone().unwrap_or_default()));
        m.insert("reject_unsafe_urls".into(), json!(self.reject_unsafe_urls.unwrap_or(false)));
        m.insert("blocking".into(), json!(self.blocking));
        m.insert("headers".into(), if headers.is_empty() { json!([]) } else { Value::Object(headers) });
        m.insert("cookies".into(), if cookies.is_empty() { json!([]) } else { Value::Object(cookies) });
        m.insert("body".into(), self.body.as_ref().map(|b| bytes_value(b.clone())).unwrap_or(Value::Null));
        m.insert("compress".into(), json!(false));
        m.insert("decompress".into(), json!(true));
        m.insert("sslverify".into(), json!(self.sslverify));
        m.insert("sslcertificates".into(), json!("wp-includes/certificates/ca-bundle.crt"));
        m.insert("stream".into(), json!(false));
        m.insert("filename".into(), Value::Null);
        m.insert("limit_response_size".into(), self.limit_response_size.map_or(Value::Null, |l| json!(l)));
        Value::Object(m)
    }

    /// Apply a (filtered) PHP `$args` array onto the typed arguments. An array `body` is
    /// form-encoded (`http_build_query()`), like Requests does for non-GET requests.
    pub fn merge_value(&mut self, v: &Value) {
        if let Some(m) = v.get("method") {
            self.method = to_php_string(m);
        }
        if let Some(t) = v.get("timeout") {
            self.timeout = Some(float_of(t));
        }
        if let Some(r) = v.get("redirection") {
            self.redirection = Some(value_intval(r).max(0) as u32);
        }
        if let Some(h) = v.get("httpversion") {
            self.httpversion = Some(to_php_string(h));
        }
        if let Some(ua) = v.get("user-agent") {
            self.user_agent = Some(to_php_string(ua));
        }
        if let Some(r) = v.get("reject_unsafe_urls") {
            self.reject_unsafe_urls = Some(truthy(r));
        }
        if let Some(b) = v.get("blocking") {
            self.blocking = truthy(b);
        }
        if let Some(s) = v.get("sslverify") {
            self.sslverify = truthy(s);
        }
        if let Some(h) = v.get("headers") {
            self.headers = entries(h).into_iter().map(|(k, v)| (k, to_php_string(&v))).collect();
        }
        if let Some(c) = v.get("cookies") {
            self.cookies = entries(c).into_iter().map(|(k, v)| (k, to_php_string(&v))).collect();
        }
        if let Some(b) = v.get("body") {
            match b {
                Value::Null => self.body = None,
                Value::Array(_) => {
                    self.body = Some(crate::util::build_query(b).into_bytes());
                    self.form_body = true;
                }
                Value::Object(_) if b.get("__class").is_none() => {
                    self.body = Some(crate::util::build_query(b).into_bytes());
                    self.form_body = true;
                }
                other => self.body = value_bytes(other).or_else(|| Some(to_php_string(other).into_bytes())),
            }
        }
        if let Some(l) = v.get("limit_response_size") {
            self.limit_response_size = if l.is_null() { None } else { Some(value_intval(l).max(0) as usize) };
        }
    }

    /// PHP-style `$args` array → typed arguments (unset keys keep their defaults).
    pub fn from_value(v: &Value) -> HttpArgs {
        let mut a = HttpArgs::default();
        a.merge_value(v);
        a
    }
}

/// A float that PHP would show as an int when it came from an int (`5` rather than `5.0`).
fn php_number(t: f64) -> Value {
    if t.fract() == 0.0 && t.abs() < 1e15 { json!(t as i64) } else { json!(t) }
}

/// The buffered output and pending headers as the final response (PHP `exit`), with PHP's
/// default `Content-Type: text/html; charset=UTF-8` when none was sent.
fn exit_response(ctx: &Ctx) -> Response {
    let mut r = Response::new(200);
    r.body = ctx.take_output().into_bytes();
    let mut r = ctx.finalize(r);
    if r.header("Content-Type").is_none() {
        r.set_header("Content-Type", "text/html; charset=UTF-8");
    }
    r
}

/// A response (`array( 'headers', 'body', 'response' => array( 'code', 'message' ), … )`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HttpResponse {
    /// Status code (0 for a non-blocking request, PHP `false`).
    pub code: u16,
    pub message: String,
    /// Header names lower-cased (Requests' case-insensitive dictionary).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// The PHP response array.
    pub fn to_value(&self) -> Value {
        let headers: Map<String, Value> = self.headers.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect();
        let response = if self.code == 0 {
            json!({"code": false, "message": false})
        } else {
            json!({"code": self.code, "message": self.message})
        };
        json!({
            "headers": if headers.is_empty() { json!([]) } else { Value::Object(headers) },
            "body": bytes_value(self.body.clone()),
            "response": response,
            "cookies": [],
            "filename": null,
        })
    }

    /// Parse a response array (e.g. returned by a `pre_http_request` callback).
    pub fn from_value(v: &Value) -> HttpResponse {
        let headers = v.get("headers").map(entries).unwrap_or_default().into_iter().map(|(k, v)| (k.to_ascii_lowercase(), to_php_string(&v))).collect();
        let resp = v.get("response").cloned().unwrap_or(Value::Null);
        HttpResponse {
            code: resp.get("code").map(value_intval).unwrap_or(0).clamp(0, 65535) as u16,
            message: resp.get("message").map(to_php_string).unwrap_or_default(),
            headers,
            body: v.get("body").and_then(value_bytes).unwrap_or_default(),
        }
    }

    /// `wp_remote_retrieve_header( $response, $name )` (first value; '' when missing).
    pub fn header(&self, name: &str) -> String {
        let n = name.to_ascii_lowercase();
        self.headers.iter().find(|(k, _)| *k == n).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    /// `wp_remote_retrieve_headers()`.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// `wp_remote_retrieve_response_code()`.
    pub fn response_code(&self) -> u16 {
        self.code
    }

    /// `wp_remote_retrieve_response_message()`.
    pub fn response_message(&self) -> &str {
        &self.message
    }

    /// `wp_remote_retrieve_body()` as text (lossy UTF-8, like PHP's byte strings echoed).
    pub fn body_str(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// A transport: `(ctx, url, resolved args) -> response`.
pub type TransportFn = Arc<dyn Fn(&Ctx, &str, &HttpArgs) -> Result<HttpResponse, WpError> + Send + Sync>;

/// Replaces the default `ureq` transport for every request of the app (tests, proxies).
pub struct HttpTransport(pub TransportFn);

/// The default `http_headers_useragent`: `WordPress/{version}; {home}`.
pub fn default_user_agent(ctx: &Ctx, url: &str) -> String {
    apply_filters_str(
        ctx,
        "http_headers_useragent",
        format!("WordPress/{}; {}", crate::WP_VERSION, crate::links::home_url(ctx, "")),
        &[json!(url)],
    )
}

fn debug(ctx: &Ctx, response: Value, args: &HttpArgs, url: &str) {
    do_action(ctx, "http_api_debug", &[response, json!("response"), json!(TRANSPORT_CLASS), args.to_value(), json!(url)]);
}

/// `WP_Http::request( $url, $args )` with the [`HttpTransport`] slot (or `ureq`).
pub fn wp_remote_request(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request_via(ctx, url, args, None)
}

/// `wp_remote_request( $url, $args )` with a PHP-style `$args` array.
pub fn wp_remote_request_value(ctx: &Ctx, url: &str, args: &Value) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, HttpArgs::from_value(args))
}

/// `WP_Http::request()` with an explicit transport (`None`: the [`HttpTransport`] slot,
/// else `ureq`).
pub fn wp_remote_request_via(ctx: &Ctx, url: &str, args: HttpArgs, transport: Option<&TransportFn>) -> Result<HttpResponse, WpError> {
    let mut args = args;
    // $defaults (every default filter runs, explicit arguments win).
    let timeout = apply_filters(ctx, "http_request_timeout", json!(5), &[json!(url)]);
    let redirection = apply_filters(ctx, "http_request_redirection_count", json!(5), &[json!(url)]);
    let version = apply_filters(ctx, "http_request_version", json!("1.0"), &[json!(url)]);
    let user_agent = default_user_agent(ctx, url);
    let reject = apply_filters(ctx, "http_request_reject_unsafe_urls", json!(false), &[json!(url)]);
    if args.timeout.is_none() {
        args.timeout = Some(float_of(&timeout));
    }
    if args.redirection.is_none() {
        // By default, HEAD requests do not cause redirections.
        args.redirection = Some(if args.method == "HEAD" { 0 } else { value_intval(&redirection).max(0) as u32 });
    }
    if args.httpversion.is_none() {
        args.httpversion = Some(to_php_string(&version));
    }
    if args.user_agent.is_none() {
        args.user_agent = Some(user_agent);
    }
    if args.reject_unsafe_urls.is_none() {
        args.reject_unsafe_urls = Some(truthy(&reject));
    }
    let filtered = apply_filters(ctx, "http_request_args", args.to_value(), &[json!(url)]);
    args.merge_value(&filtered);

    let pre = apply_filters(ctx, "pre_http_request", Value::Bool(false), &[args.to_value(), json!(url)]);
    if pre != Value::Bool(false) {
        if let Some(e) = WpError::from_value(&pre) {
            return Err(e);
        }
        return Ok(HttpResponse::from_value(&pre));
    }

    let invalid = |ctx: &Ctx, args: &HttpArgs, url: &str| {
        let e = WpError::new("http_request_failed", __(ctx, "A valid URL was not provided.", "default"));
        debug(ctx, e.to_value(), args, url);
        e
    };
    let mut url = url.to_string();
    if args.reject_unsafe_urls == Some(true) {
        url = wp_http_validate_url(ctx, &url).unwrap_or_default();
    }
    if !url.is_empty() {
        url = wp_kses_bad_protocol(&url, &["http", "https", "ssl"]);
    }
    if url.is_empty() || parse_url(&url).is_none_or(|p| p.scheme.as_deref().unwrap_or("").is_empty()) {
        return Err(invalid(ctx, &args, &url));
    }
    if block_request(ctx, &url) {
        let msg = crate::util::sprintf(&__(ctx, "User has blocked requests through HTTP to the URL: %s.", "default"), &[&url]);
        let e = WpError::new("http_request_not_executed", msg);
        debug(ctx, e.to_value(), &args, &url);
        return Err(e);
    }
    let verify = apply_filters(ctx, "https_ssl_verify", json!(args.sslverify), &[json!(url)]);
    args.sslverify = truthy(&verify);

    let slot = ctx.reg::<HttpTransport>().map(|t| t.0.clone());
    let transport = transport.cloned().or(slot);
    if !args.blocking {
        match transport {
            Some(t) => {
                let _ = t(ctx, &url, &args);
            }
            None => {
                let (u, a) = (url.clone(), args.clone());
                let spawned = std::thread::Builder::new().name("rf-http-nonblocking".into()).spawn(move || {
                    if let Err(e) = ureq_transport(&u, &a) {
                        tracing::debug!("non-blocking request to {u} failed: {}", e.get_error_message());
                    }
                });
                if let Err(e) = spawned {
                    let e = WpError::new("http_request_failed", e.to_string());
                    debug(ctx, e.to_value(), &args, &url);
                    return Err(e);
                }
            }
        }
        let empty = HttpResponse::default();
        debug(ctx, empty.to_value(), &args, &url);
        return Ok(empty);
    }
    let result = match transport {
        Some(t) => t(ctx, &url, &args),
        None => ureq_transport(&url, &args),
    };
    match &result {
        Ok(r) => debug(ctx, r.to_value(), &args, &url),
        Err(e) => debug(ctx, e.to_value(), &args, &url),
    }
    let resp = result?;
    let v = apply_filters(ctx, "http_response", resp.to_value(), &[args.to_value(), json!(url)]);
    if let Some(e) = WpError::from_value(&v) {
        return Err(e);
    }
    Ok(HttpResponse::from_value(&v))
}

/// `WP_Http::block_request( $uri )`: `WP_HTTP_BLOCK_EXTERNAL` / `WP_ACCESSIBLE_HOSTS`.
pub fn block_request(ctx: &Ctx, uri: &str) -> bool {
    if !ctx.constant_bool("WP_HTTP_BLOCK_EXTERNAL", false) {
        return false;
    }
    let Some(check) = parse_url(uri) else {
        return true;
    };
    let host = check.host.clone().unwrap_or_default();
    let home = parse_url(&crate::options::get_option_str(ctx, "siteurl"));
    if host == "localhost" || home.and_then(|h| h.host).is_some_and(|h| h == host) {
        return apply_filters_bool(ctx, "block_local_requests", false, &[]);
    }
    let Some(hosts) = ctx.constant("WP_ACCESSIBLE_HOSTS").map(|v| to_php_string(&v)) else {
        return true;
    };
    static SPLIT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r",\s*").expect("static regex"));
    let list: Vec<&str> = SPLIT.split(&hosts).collect();
    if hosts.contains('*') {
        let alts: Vec<String> = list.iter().map(|h| regex::escape(h).replace(r"\*", ".+")).collect();
        return match regex::Regex::new(&format!("(?i)^({})$", alts.join("|"))) {
            Ok(re) => !re.is_match(&host),
            Err(_) => true,
        };
    }
    !list.contains(&host.as_str())
}

/// The default transport: a blocking `ureq` request honouring timeout, redirection,
/// headers, cookies, body, `sslverify` and `limit_response_size`.
pub fn ureq_transport(url: &str, args: &HttpArgs) -> Result<HttpResponse, WpError> {
    let timeout = args.timeout.filter(|t| *t > 0.0).map(Duration::from_secs_f64);
    let tls = ureq::tls::TlsConfig::builder().disable_verification(!args.sslverify).build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(args.redirection.unwrap_or(5))
        .max_redirects_will_error(false)
        .timeout_global(timeout)
        .user_agent(args.user_agent.clone().unwrap_or_default())
        .allow_non_standard_methods(true)
        .tls_config(tls)
        .build();
    let agent: ureq::Agent = config.into();
    let mut builder = ureq::http::Request::builder().method(args.method.as_str()).uri(url);
    let mut has_ct = false;
    for (k, v) in &args.headers {
        if k.eq_ignore_ascii_case("content-type") {
            has_ct = true;
        }
        builder = builder.header(k.as_str(), v.as_str());
    }
    if !args.cookies.is_empty() {
        let c: Vec<String> = args.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
        builder = builder.header("Cookie", c.join("; "));
    }
    if args.form_body && !has_ct {
        builder = builder.header("Content-Type", "application/x-www-form-urlencoded; charset=UTF-8");
    }
    let fail = |msg: String| WpError::new("http_request_failed", msg);
    let req = builder.body(args.body.clone().unwrap_or_default()).map_err(|e| fail(e.to_string()))?;
    let mut resp = agent.run(req).map_err(|e| fail(e.to_string()))?;
    let code = resp.status().as_u16();
    let message = resp.status().canonical_reason().unwrap_or("").to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    for (k, v) in resp.headers() {
        let name = k.as_str().to_ascii_lowercase();
        let val = String::from_utf8_lossy(v.as_bytes()).into_owned();
        // Requests joins repeated headers with ", " in its case-insensitive dictionary.
        if let Some(e) = headers.iter_mut().find(|(n, _)| *n == name) {
            e.1.push_str(", ");
            e.1.push_str(&val);
        } else {
            headers.push((name, val));
        }
    }
    let mut body = Vec::new();
    if args.method != "HEAD" {
        let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
        let res = match args.limit_response_size {
            Some(l) => (&mut reader).take(l as u64).read_to_end(&mut body),
            None => reader.read_to_end(&mut body),
        };
        res.map_err(|e| fail(e.to_string()))?;
    }
    Ok(HttpResponse { code, message, headers, body })
}

fn with_method(mut args: HttpArgs, method: &str) -> HttpArgs {
    args.method = method.to_string();
    args
}

fn safe_args(mut args: HttpArgs) -> HttpArgs {
    args.reject_unsafe_urls = Some(true);
    args
}

/// `wp_remote_get( $url, $args )`.
pub fn wp_remote_get(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, with_method(args, "GET"))
}

/// `wp_remote_post( $url, $args )`.
pub fn wp_remote_post(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, with_method(args, "POST"))
}

/// `wp_remote_head( $url, $args )`.
pub fn wp_remote_head(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, with_method(args, "HEAD"))
}

/// `wp_safe_remote_request( $url, $args )` (`reject_unsafe_urls`).
pub fn wp_safe_remote_request(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, safe_args(args))
}

/// `wp_safe_remote_get( $url, $args )`.
pub fn wp_safe_remote_get(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, safe_args(with_method(args, "GET")))
}

/// `wp_safe_remote_post( $url, $args )`.
pub fn wp_safe_remote_post(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, safe_args(with_method(args, "POST")))
}

/// `wp_safe_remote_head( $url, $args )`.
pub fn wp_safe_remote_head(ctx: &Ctx, url: &str, args: HttpArgs) -> Result<HttpResponse, WpError> {
    wp_remote_request(ctx, url, safe_args(with_method(args, "HEAD")))
}

/// `wp_get_http_headers( $url )`: the headers of a safe HEAD request (`None` on error).
pub fn wp_get_http_headers(ctx: &Ctx, url: &str) -> Option<Vec<(String, String)>> {
    wp_safe_remote_head(ctx, url, HttpArgs::default()).ok().map(|r| r.headers)
}

fn is_dotted_quad(host: &str) -> bool {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"^(([1-9]?\d|1\d\d|25[0-5]|2[0-4]\d)\.){3}([1-9]?\d|1\d\d|25[0-5]|2[0-4]\d)$").expect("static regex")
    });
    RE.is_match(host)
}

/// PHP `gethostbyname()`: the first IPv4 address, or the host itself on failure.
fn gethostbyname(host: &str) -> String {
    use std::net::ToSocketAddrs;
    match (host, 0u16).to_socket_addrs() {
        Ok(addrs) => addrs
            .filter_map(|a| match a {
                std::net::SocketAddr::V4(v4) => Some(v4.ip().to_string()),
                _ => None,
            })
            .next()
            .unwrap_or_else(|| host.to_string()),
        Err(_) => host.to_string(),
    }
}

/// `wp_http_validate_url( $url )`: `Some(url)` when the URL is safe for an HTTP request.
pub fn wp_http_validate_url(ctx: &Ctx, url: &str) -> Option<String> {
    if url.is_empty() || crate::php::is_numeric(url) {
        return None;
    }
    let original = url;
    let url = wp_kses_bad_protocol(url, &["http", "https"]);
    if url.is_empty() || url == "0" || url.to_lowercase() != original.to_lowercase() {
        return None;
    }
    let parsed = parse_url(&url)?;
    let host_raw = parsed.host.clone().unwrap_or_default();
    if host_raw.is_empty() || host_raw == "0" {
        return None;
    }
    if parsed.user.is_some() || parsed.pass.is_some() {
        return None;
    }
    if host_raw.contains([':', '#', '?', '[', ']']) {
        return None;
    }
    let parsed_home = parse_url(&crate::options::get_option_str(ctx, "home"));
    let same_host = parsed_home.as_ref().and_then(|h| h.host.as_ref()).is_some_and(|h| h.to_lowercase() == host_raw.to_lowercase());
    let host = host_raw.trim_matches('.').to_string();
    if !same_host {
        let ip = if is_dotted_quad(&host) {
            host.clone()
        } else {
            let ip = gethostbyname(&host);
            if ip == host {
                return None;
            }
            ip
        };
        if !ip.is_empty() {
            let parts: Vec<i64> = ip.split('.').map(crate::php::intval).collect();
            let p = |i: usize| parts.get(i).copied().unwrap_or(0);
            let local = p(0) == 127
                || p(0) == 10
                || p(0) == 0
                || (p(0) == 172 && (16..=31).contains(&p(1)))
                || (p(0) == 192 && p(1) == 168)
                || (p(0) == 192 && p(1) == 0 && p(2) == 0)
                || (p(0) == 192 && p(1) == 0 && p(2) == 2)
                || (p(0) == 192 && p(1) == 88 && p(2) == 99)
                || (p(0) == 198 && p(1) == 51 && p(2) == 100)
                || (p(0) == 203 && p(1) == 0 && p(2) == 113)
                || (p(0) == 169 && p(1) == 254)
                || (p(0) == 100 && (64..=127).contains(&p(1)))
                || (p(0) == 198 && (18..=19).contains(&p(1)))
                || (224..=239).contains(&p(0))
                || p(0) >= 240;
            if local && !apply_filters_bool(ctx, "http_request_host_is_external", false, &[json!(host), json!(url)]) {
                return None;
            }
        }
    }
    let Some(port) = parsed.port.filter(|p| *p != 0) else {
        return Some(url);
    };
    let allowed = apply_filters(ctx, "http_allowed_safe_ports", json!([80, 443, 8080]), &[json!(host), json!(url)]);
    let is_array = matches!(allowed, Value::Array(_)) || (allowed.is_object() && allowed.get("__class").is_none());
    if is_array && entries(&allowed).iter().any(|(_, v)| v.as_i64() == Some(i64::from(port)) && (v.is_i64() || v.is_u64())) {
        return Some(url);
    }
    if same_host && parsed_home.as_ref().and_then(|h| h.port) == Some(port) {
        return Some(url);
    }
    None
}

// ---------------------------------------------------------------------------------------
// wp_die() slot, wp_send_json(), origin headers.
// ---------------------------------------------------------------------------------------

/// `(ctx, message, title, args) -> response` — `wp_die()`. rf-auth's `wp_die_response`
/// is the real implementation (die handlers, templates); the binary registers it:
/// `b.ext.insert(WpDieHandler(Arc::new(|ctx, m, t, a| rf_auth::die::wp_die_response(ctx, ..))))`.
pub type WpDieFn = Arc<dyn Fn(&Ctx, &str, &str, &Value) -> Response + Send + Sync>;

/// The `wp_die()` implementation used by rf-core (see [`WpDieFn`]).
pub struct WpDieHandler(pub WpDieFn);

/// `wp_doing_ajax()` (`DOING_AJAX`, filter `wp_doing_ajax`).
pub fn wp_doing_ajax(ctx: &Ctx) -> bool {
    let doing = ctx.env().doing_ajax;
    apply_filters_bool(ctx, "wp_doing_ajax", doing, &[])
}

/// `wp_die( $message, $title, $args )` as a halting error. Without a [`WpDieHandler`]:
/// Ajax requests get `_ajax_wp_die_handler()` (status unless `response` is `null`,
/// nocache headers, the message as body), others a plain HTML response with the
/// `response` status (default 500).
pub fn wp_die(ctx: &Ctx, message: &str, title: &str, args: &Value) -> RfError {
    if let Some(h) = ctx.reg::<WpDieHandler>() {
        return RfError::halt((h.0)(ctx, message, title, args));
    }
    let response = args.get("response");
    if wp_doing_ajax(ctx) {
        match response {
            Some(Value::Null) => {}
            Some(r) => ctx.status(value_intval(r) as u16),
            None => ctx.status(200),
        }
        let headers = apply_filters(
            ctx,
            "nocache_headers",
            json!({"Expires": "Wed, 11 Jan 1984 05:00:00 GMT", "Cache-Control": "no-cache, must-revalidate, max-age=0, no-store, private"}),
            &[],
        );
        ctx.remove_header("Last-Modified");
        for (k, v) in entries(&headers) {
            if k != "Last-Modified" {
                ctx.header(&k, &to_php_string(&v));
            }
        }
        ctx.echo(message);
        return RfError::halt(exit_response(ctx));
    }
    let status = response.filter(|r| !r.is_null()).map_or(500, |r| value_intval(r) as u16);
    ctx.echo(message);
    let mut r = exit_response(ctx);
    if r.status == 200 {
        r.status = status;
    }
    RfError::halt(r)
}

/// `wp_send_json( $response, $status_code )`: sends the JSON (`Content-Type:
/// application/json; charset={blog_charset}`) and ends the request (`wp_die()` with
/// `'response' => null` when doing Ajax, `die` otherwise). Returns the halting error:
/// `return Err(wp_send_json(ctx, &v, None));`.
pub fn wp_send_json(ctx: &Ctx, response: &Value, status_code: Option<u16>) -> RfError {
    wp_send_json_flags(ctx, response, status_code, crate::util::JsonFlags::default())
}

/// `wp_send_json( $response, $status_code, $flags )`.
pub fn wp_send_json_flags(ctx: &Ctx, response: &Value, status_code: Option<u16>, flags: crate::util::JsonFlags) -> RfError {
    if ctx.env().rest_request {
        tracing::debug!("_doing_it_wrong: wp_send_json(): Return a WP_REST_Response or WP_Error object from your callback when using the REST API.");
    }
    ctx.header("Content-Type", &format!("application/json; charset={}", crate::options::get_option_str(ctx, "blog_charset")));
    if let Some(s) = status_code {
        ctx.status(s);
    }
    ctx.echo(&crate::util::php_json_encode(response, flags));
    if wp_doing_ajax(ctx) {
        wp_die(ctx, "", "", &json!({"response": null}))
    } else {
        RfError::halt(exit_response(ctx))
    }
}

/// `wp_send_json_success( $value, $status_code )`.
pub fn wp_send_json_success(ctx: &Ctx, value: Option<Value>, status_code: Option<u16>) -> RfError {
    let mut r = json!({"success": true});
    if let Some(v) = value.filter(|v| !v.is_null()) {
        r["data"] = v;
    }
    wp_send_json(ctx, &r, status_code)
}

/// `wp_send_json_error( $value, $status_code )`. A `WP_Error` hook value (see
/// [`WpError::to_value`]) becomes `[{code, message}, …]`.
pub fn wp_send_json_error(ctx: &Ctx, value: Option<Value>, status_code: Option<u16>) -> RfError {
    let mut r = json!({"success": false});
    if let Some(v) = value.filter(|v| !v.is_null()) {
        r["data"] = match WpError::from_value(&v) {
            Some(e) => wp_error_to_send_json_data(&e),
            None => v,
        };
    }
    wp_send_json(ctx, &r, status_code)
}

/// The `data` `wp_send_json_error()` sends for a `WP_Error`: `[{code, message}, …]`.
pub fn wp_error_to_send_json_data(e: &WpError) -> Value {
    let mut out = Vec::new();
    for (code, msgs) in &e.errors {
        for m in msgs {
            out.push(json!({"code": code, "message": m}));
        }
    }
    Value::Array(out)
}

/// `get_http_origin()` (`$_SERVER['HTTP_ORIGIN']`, filter `http_origin`).
pub fn get_http_origin(ctx: &Ctx) -> String {
    let origin = ctx.req.header("origin").unwrap_or("").to_string();
    apply_filters_str(ctx, "http_origin", origin, &[])
}

/// `get_allowed_http_origins()` (filter `allowed_http_origins`).
pub fn get_allowed_http_origins(ctx: &Ctx) -> Vec<String> {
    let host = |u: &str| parse_url(u).and_then(|p| p.host).unwrap_or_default();
    let admin = host(&crate::links::admin_url(ctx, ""));
    let home = host(&crate::links::home_url(ctx, ""));
    let mut list: Vec<String> = Vec::new();
    for o in [format!("http://{admin}"), format!("https://{admin}"), format!("http://{home}"), format!("https://{home}")] {
        if !list.contains(&o) {
            list.push(o);
        }
    }
    let v = apply_filters(ctx, "allowed_http_origins", json!(list), &[]);
    entries(&v).iter().map(|(_, v)| to_php_string(v)).collect()
}

/// `is_allowed_http_origin( $origin )`: the origin if allowed, else `''` (filter
/// `allowed_http_origin`). `None` = the request's origin.
pub fn is_allowed_http_origin(ctx: &Ctx, origin: Option<&str>) -> String {
    let mut o = match origin {
        Some(o) => o.to_string(),
        None => get_http_origin(ctx),
    };
    if !o.is_empty() && o != "0" && !get_allowed_http_origins(ctx).contains(&o) {
        o.clear();
    }
    let arg = origin.map_or(Value::Null, |s| json!(s));
    to_php_string(&apply_filters(ctx, "allowed_http_origin", json!(o), &[arg]))
}

/// `send_origin_headers()`: `Ok(Some(origin))` when allowed (CORS headers sent),
/// `Ok(None)` otherwise; `OPTIONS` requests end here (`exit`, 403 when not allowed), as
/// `Err(RfError::Halt)`.
pub fn send_origin_headers(ctx: &Ctx) -> crate::RfResult<Option<String>> {
    let origin = get_http_origin(ctx);
    let options = ctx.req.method.eq_ignore_ascii_case("OPTIONS");
    if truthy(&json!(is_allowed_http_origin(ctx, Some(&origin)))) {
        ctx.header("Access-Control-Allow-Origin", &origin);
        ctx.header("Access-Control-Allow-Credentials", "true");
        if options {
            return Err(RfError::halt(exit_response(ctx)));
        }
        return Ok(Some(origin));
    }
    if options {
        ctx.status(403);
        return Err(RfError::halt(exit_response(ctx)));
    }
    Ok(None)
}

/// `send_nosniff_header()`.
pub fn send_nosniff_header(ctx: &Ctx) {
    ctx.header("X-Content-Type-Options", "nosniff");
}

/// `send_frame_options_header()` (functions.php): `X-Frame-Options: SAMEORIGIN` and
/// `Content-Security-Policy: frame-ancestors 'self';` (wp-login.php, wp-admin, admin-ajax).
pub fn send_frame_options_header(ctx: &Ctx) {
    ctx.header("X-Frame-Options", "SAMEORIGIN");
    ctx.header("Content-Security-Policy", "frame-ancestors 'self';");
}

/// `wp_admin_headers()` (functions.php): the `Referrer-Policy` header of admin screens and
/// wp-login.php, through the `admin_referrer_policy` filter.
pub fn wp_admin_headers(ctx: &Ctx) {
    let policy = crate::hooks::apply_filters_str(ctx, "admin_referrer_policy", "strict-origin-when-cross-origin", &[]);
    ctx.header("Referrer-Policy", &policy);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_url_offline() {
        let ctx = Ctx::cli(crate::testing::offline_app());
        assert!(wp_http_validate_url(&ctx, "").is_none());
        assert!(wp_http_validate_url(&ctx, "123").is_none());
        assert!(wp_http_validate_url(&ctx, "ftp://example.com/").is_none());
        assert!(wp_http_validate_url(&ctx, "http://user:pw@example.com/").is_none());
        assert!(wp_http_validate_url(&ctx, "http://127.0.0.1/").is_none());
        assert!(wp_http_validate_url(&ctx, "http://10.1.2.3:8080/").is_none());
        assert_eq!(wp_http_validate_url(&ctx, "http://93.184.215.14/x").as_deref(), Some("http://93.184.215.14/x"));
        assert_eq!(wp_http_validate_url(&ctx, "http://93.184.215.14:8080/x").as_deref(), Some("http://93.184.215.14:8080/x"));
        assert!(wp_http_validate_url(&ctx, "http://93.184.215.14:81/x").is_none());
    }

    #[test]
    fn pre_http_request_and_filters() {
        let mut b = crate::testing::offline_builder();
        b.hooks.add_filter("pre_http_request", "mock", 10, |_, _, a| {
            let args = &a[0];
            json!({"headers": {"X-Test": "1"}, "body": format!("{} {} {}", args["method"].as_str().unwrap_or(""), args["timeout"], args["redirection"]), "response": {"code": 201, "message": "Created"}})
        });
        b.hooks.add_filter("http_request_timeout", "t", 10, |_, _, _| json!(7));
        let ctx = Ctx::cli(b.build());
        let r = wp_remote_get(&ctx, "http://example.org/", HttpArgs::default()).unwrap();
        assert_eq!((r.code, r.header("x-test"), r.body_str()), (201, "1".to_string(), "GET 7 5".to_string()));
        let r = wp_remote_head(&ctx, "http://example.org/", HttpArgs { timeout: Some(2.0), ..Default::default() }).unwrap();
        assert_eq!(r.body_str(), "HEAD 2 0");
    }

    #[test]
    fn invalid_and_blocked() {
        let ctx = Ctx::cli(crate::testing::offline_app());
        let e = wp_remote_get(&ctx, "javascript:alert(1)", HttpArgs::default()).unwrap_err();
        assert_eq!((e.get_error_code(), e.get_error_message()), ("http_request_failed", "A valid URL was not provided."));
        assert!(ctx.define("WP_HTTP_BLOCK_EXTERNAL", json!(true)));
        let e = wp_remote_get(&ctx, "http://example.org/", HttpArgs::default()).unwrap_err();
        assert_eq!(e.get_error_message(), "User has blocked requests through HTTP to the URL: http://example.org/.");
        assert!(ctx.define("WP_ACCESSIBLE_HOSTS", json!("*.example.org, w.org")));
        assert!(block_request(&ctx, "http://example.org/"));
        assert!(!block_request(&ctx, "http://api.example.org/"));
        assert!(!block_request(&ctx, "http://w.org/"));
    }

    #[test]
    fn send_json_offline() {
        let app = crate::testing::offline_app();
        let ctx = Ctx::cli(app.clone());
        let err = wp_send_json_error(&ctx, Some(WpError::new("c", "m").to_value()), Some(400));
        let RfError::Halt(r) = err else { panic!("halt") };
        assert_eq!(r.status, 400);
        assert_eq!(r.body_str(), r#"{"success":false,"data":[{"code":"c","message":"m"}]}"#);
        assert_eq!(r.header("Content-Type"), Some("application/json; charset="));
        let ctx = Ctx::cli(app);
        ctx.env_mut().doing_ajax = true;
        let RfError::Halt(r) = wp_send_json_success(&ctx, Some(json!({"a": "/"})), None) else { panic!("halt") };
        assert_eq!((r.status, r.body_str().into_owned()), (200, r#"{"success":true,"data":{"a":"\/"}}"#.to_string()));
        assert_eq!(r.header("Cache-Control"), Some("no-cache, must-revalidate, max-age=0, no-store, private"));
    }
}
