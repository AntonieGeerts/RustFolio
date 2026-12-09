//! `wp_die()` and its handlers (`_default_wp_die_handler`, `_ajax_wp_die_handler`,
//! `_json_wp_die_handler`, `_jsonp_wp_die_handler`, `_xmlrpc_wp_die_handler`,
//! `_xml_wp_die_handler`, `_scalar_wp_die_handler`), byte-compatible with WordPress 7.1.5.
//!
//! [`wp_die`] returns an [`RfError::Halt`] carrying the finished response; propagate it
//! with `return Err(wp_die(...))`. The handler is chosen like WordPress does (Ajax → JSON →
//! JSONP (REST) → XML-RPC → XML/feeds → HTML), each through its filter
//! (`wp_die_ajax_handler`, `wp_die_json_handler`, `wp_die_jsonp_handler`,
//! `wp_die_xmlrpc_handler`, `wp_die_xml_handler`, `wp_die_handler`). The filters return a
//! handler *name*; the built-in names map to the ports below and custom names can be
//! registered in [`DieHandlers`] at boot.

use crate::fmt::{esc_url, htmlspecialchars};
use crate::redirect::nocache_headers_on;
use crate::request::{
    is_xmlrpc_request, request_flags, wp_doing_ajax, wp_is_json_request, wp_is_jsonp_request,
    wp_is_serving_rest_request, wp_is_xml_request,
};
use rf_core::hooks::{add_filter, apply_filters, did_action, has_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Response, RfError, Value, WpError, json};
use std::collections::HashMap;
use std::sync::Arc;

/// The `$message` argument of `wp_die()`.
#[derive(Debug, Clone, PartialEq)]
pub enum DieMessage {
    /// An HTML string.
    Html(String),
    /// A `WP_Error`.
    Error(WpError),
    /// A scalar such as `-1` / `0` (Ajax responses).
    Int(i64),
}

impl From<&str> for DieMessage {
    fn from(s: &str) -> Self {
        DieMessage::Html(s.to_string())
    }
}
impl From<String> for DieMessage {
    fn from(s: String) -> Self {
        DieMessage::Html(s)
    }
}
impl From<&String> for DieMessage {
    fn from(s: &String) -> Self {
        DieMessage::Html(s.clone())
    }
}
impl From<WpError> for DieMessage {
    fn from(e: WpError) -> Self {
        DieMessage::Error(e)
    }
}
impl From<&WpError> for DieMessage {
    fn from(e: &WpError) -> Self {
        DieMessage::Error(e.clone())
    }
}
impl From<i64> for DieMessage {
    fn from(i: i64) -> Self {
        DieMessage::Int(i)
    }
}
impl From<i32> for DieMessage {
    fn from(i: i32) -> Self {
        DieMessage::Int(i as i64)
    }
}

/// The `$args` of `wp_die()`. Unset fields take WordPress' defaults.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DieArgs {
    /// HTTP status (`response`), default 500 (200 for Ajax).
    pub response: Option<u16>,
    /// Error code (`code`), default `wp_die` or the WP_Error's code.
    pub code: Option<String>,
    /// `exit` — always true in RustFolio (the response halts the request).
    pub exit: Option<bool>,
    /// `back_link`.
    pub back_link: bool,
    /// `link_url`.
    pub link_url: Option<String>,
    /// `link_text`.
    pub link_text: Option<String>,
    /// `text_direction` (`ltr`/`rtl`).
    pub text_direction: Option<String>,
    /// `charset` (default `utf-8` → `UTF-8`).
    pub charset: Option<String>,
    /// `additional_errors`: `[{code, message, data}]`.
    pub additional_errors: Vec<Value>,
    /// `error_data` (set from a WP_Error's `data.error` when `WP_DEBUG_DISPLAY`).
    pub error_data: Option<Value>,
    /// RustFolio extension: the error is raised while wp-settings.php is still loading
    /// (before general-template.php / robots-template.php), e.g. `dead_db()` from
    /// `wp_not_installed()` or a missing-configuration error. `_default_wp_die_handler()`
    /// then prints a bare `dir='ltr|rtl'` attribute (no `language_attributes()`) and no
    /// robots meta tag. See [`wp_die_early`].
    pub before_settings: bool,
}

impl DieArgs {
    /// `array( 'response' => $code )`.
    pub fn status(code: u16) -> Self {
        DieArgs {
            response: Some(code),
            ..Default::default()
        }
    }
    /// Builder: set `back_link`.
    pub fn with_back_link(mut self) -> Self {
        self.back_link = true;
        self
    }
    /// Builder: set `link_url` / `link_text`.
    pub fn with_link(mut self, url: &str, text: &str) -> Self {
        self.link_url = Some(url.to_string());
        self.link_text = Some(text.to_string());
        self
    }
    /// Builder: set `code`.
    pub fn with_code(mut self, code: &str) -> Self {
        self.code = Some(code.to_string());
        self
    }
    /// Builder: set [`DieArgs::before_settings`].
    pub fn before_settings(mut self) -> Self {
        self.before_settings = true;
        self
    }
}

impl From<u16> for DieArgs {
    fn from(code: u16) -> Self {
        DieArgs::status(code)
    }
}

/// A custom die handler: (ctx, message, title, args) → response.
pub type DieHandlerFn = Arc<dyn Fn(&Ctx, &DieMessage, &str, &DieArgs) -> Response + Send + Sync>;

/// Boot registry of custom `wp_die` handlers keyed by the name a `wp_die_*handler`
/// filter returns.
#[derive(Default)]
pub struct DieHandlers {
    pub handlers: HashMap<String, DieHandlerFn>,
}

/// `wp_die( $message, $title, $args )` → the halting error carrying the response.
pub fn wp_die(
    ctx: &Ctx,
    message: impl Into<DieMessage>,
    title: &str,
    args: impl Into<DieArgs>,
) -> RfError {
    RfError::halt(wp_die_response(ctx, message, title, args))
}

/// `wp_die()` for errors raised while wp-settings.php is still loading (WordPress'
/// `dead_db()` / `wp_not_installed()` / `wp_check_php_mysql_versions()` paths): like
/// [`wp_die`] with [`DieArgs::before_settings`] set, so the HTML page has a bare
/// `dir='ltr'` (or `'rtl'`) attribute and no robots meta tag.
pub fn wp_die_early(
    ctx: &Ctx,
    message: impl Into<DieMessage>,
    title: &str,
    args: impl Into<DieArgs>,
) -> RfError {
    RfError::halt(wp_die_response(ctx, message, title, args.into().before_settings()))
}

/// Like [`wp_die`] but returns the response without wrapping it in an error.
pub fn wp_die_response(
    ctx: &Ctx,
    message: impl Into<DieMessage>,
    title: &str,
    args: impl Into<DieArgs>,
) -> Response {
    let message = message.into();
    let args = args.into();
    let (filter, default) = if wp_doing_ajax(ctx) {
        ("wp_die_ajax_handler", "_ajax_wp_die_handler")
    } else if wp_is_json_request(ctx) {
        ("wp_die_json_handler", "_json_wp_die_handler")
    } else if wp_is_serving_rest_request(ctx) && wp_is_jsonp_request(ctx) {
        ("wp_die_jsonp_handler", "_jsonp_wp_die_handler")
    } else if is_xmlrpc_request(ctx) {
        ("wp_die_xmlrpc_handler", "_xmlrpc_wp_die_handler")
    } else if wp_is_xml_request(ctx) || request_flags(ctx).is_feed {
        ("wp_die_xml_handler", "_xml_wp_die_handler")
    } else {
        ("wp_die_handler", "_default_wp_die_handler")
    };
    let name = if has_filter(ctx, filter) {
        to_php_string(&apply_filters(ctx, filter, json!(default), &[]))
    } else {
        default.to_string()
    };
    match name.as_str() {
        "_default_wp_die_handler" => _default_wp_die_handler(ctx, &message, title, &args),
        "_ajax_wp_die_handler" => _ajax_wp_die_handler(ctx, &message, title, &args),
        "_json_wp_die_handler" => _json_wp_die_handler(ctx, &message, title, &args),
        "_jsonp_wp_die_handler" => _jsonp_wp_die_handler(ctx, &message, title, &args),
        "_xmlrpc_wp_die_handler" => _xmlrpc_wp_die_handler(ctx, &message, title, &args),
        "_xml_wp_die_handler" => _xml_wp_die_handler(ctx, &message, title, &args),
        "_scalar_wp_die_handler" => _scalar_wp_die_handler(ctx, &message, title, &args),
        other => match ctx
            .reg::<DieHandlers>()
            .and_then(|r| r.handlers.get(other))
            .cloned()
        {
            Some(h) => h(ctx, &message, title, &args),
            None => {
                tracing::warn!("unknown wp_die handler '{other}', using the default");
                _default_wp_die_handler(ctx, &message, title, &args)
            }
        },
    }
}

/// The processed inputs (`_wp_die_process_input()` result).
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessedDie {
    /// The message (WP_Error → its first message; ints stringified).
    pub message: String,
    /// Whether the processed message is a string (false only for scalar ints like `-1`);
    /// controls the `wp-die-message` wrapper.
    pub message_is_string: bool,
    pub title: String,
    pub response: u16,
    pub code: String,
    pub back_link: bool,
    pub link_url: String,
    pub link_text: String,
    pub text_direction: String,
    pub charset: String,
    pub additional_errors: Vec<Value>,
    pub error_data: Option<Value>,
}

/// `_canonical_charset()`.
pub fn _canonical_charset(charset: &str) -> String {
    let l = charset.to_ascii_lowercase();
    if l == "utf-8" || l == "utf8" {
        return "UTF-8".into();
    }
    if l == "iso-8859-1" || l == "iso8859-1" {
        return "ISO-8859-1".into();
    }
    charset.to_string()
}

/// `is_rtl()`: the `rf_is_rtl` integration filter (the binary wires it to rf-l10n's
/// `$wp_locale->is_rtl()`), else rf-core's `BloginfoProviders::is_rtl`, else `WP_Locale`'s
/// rule through the installed translator (`'rtl' === _x( 'ltr', 'text direction' )`).
pub fn is_rtl(ctx: &Ctx) -> bool {
    if has_filter(ctx, "rf_is_rtl") {
        return rf_core::hooks::apply_filters_bool(ctx, "rf_is_rtl", false, &[]);
    }
    if ctx
        .reg::<rf_core::bloginfo::BloginfoProviders>()
        .is_some_and(|p| p.is_rtl.is_some())
    {
        return rf_core::bloginfo::is_rtl(ctx);
    }
    rf_core::l10n::_x(ctx, "ltr", "text direction", "default") == "rtl"
}

/// `_wp_die_process_input( $message, $title, $args )`.
pub fn _wp_die_process_input(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> ProcessedDie {
    let mut title = title.to_string();
    let mut code = args.code.clone().unwrap_or_default();
    let mut response = args.response.unwrap_or(0);
    let mut additional_errors = args.additional_errors.clone();
    let mut error_data = args.error_data.clone();
    let (msg, is_string) = match message {
        DieMessage::Html(s) => (s.clone(), true),
        DieMessage::Int(i) => (i.to_string(), false),
        DieMessage::Error(e) => {
            if e.errors.is_empty() {
                (String::new(), true)
            } else {
                let mut errors: Vec<(String, String, Option<Value>)> = Vec::new();
                for (c, msgs) in &e.errors {
                    for m in msgs {
                        errors.push((c.clone(), m.clone(), e.error_data.get(c).cloned()));
                    }
                }
                let (c0, m0, d0) = errors.remove(0);
                if code.is_empty() {
                    code = c0;
                }
                if let Some(Value::Object(d)) = &d0 {
                    if response == 0
                        && let Some(s) = d.get("status").filter(|s| truthy(s)) {
                            response = rf_core::php::value_intval(s) as u16;
                        }
                    if title.is_empty()
                        && let Some(t) = d.get("title").filter(|t| truthy(t)) {
                            title = to_php_string(t);
                        }
                    if ctx.cfg().constant_bool("WP_DEBUG_DISPLAY", true)
                        && let Some(err) = d.get("error").filter(|t| truthy(t)) {
                            error_data = Some(err.clone());
                        }
                }
                additional_errors = errors
                    .into_iter()
                    .map(|(c, m, d)| json!({"code": c, "message": m, "data": d.unwrap_or(Value::Null)}))
                    .collect();
                (m0, true)
            }
        }
    };
    if code.is_empty() {
        code = "wp_die".into();
    }
    if response == 0 {
        response = 500;
    }
    if title.is_empty() {
        title = rf_core::l10n::__(ctx, "WordPress &rsaquo; Error", "default");
    }
    let mut text_direction = args.text_direction.clone().unwrap_or_default();
    if text_direction != "ltr" && text_direction != "rtl" {
        text_direction = if is_rtl(ctx) {
            "rtl".into()
        } else {
            "ltr".into()
        };
    }
    let charset = match &args.charset {
        Some(c) if !c.is_empty() => _canonical_charset(c),
        Some(c) => c.clone(),
        None => _canonical_charset("utf-8"),
    };
    ProcessedDie {
        message: msg,
        message_is_string: is_string,
        title,
        response,
        code,
        back_link: args.back_link,
        link_url: args.link_url.clone().unwrap_or_default(),
        link_text: args.link_text.clone().unwrap_or_default(),
        text_direction,
        charset,
        additional_errors,
        error_data,
    }
}

/// `get_bloginfo( 'language' )` (raw: no `bloginfo` filter): the translated
/// `html_lang_attribute` when it is a valid language tag, else `determine_locale()` with
/// `-` for `_` (rf-core's provider when the binary installed one, else this crate's port,
/// which also works without a database: `WPLANG` constant, `locale` filter, `en_US`).
pub fn bloginfo_language(ctx: &Ctx) -> String {
    let t = rf_core::l10n::__(ctx, "html_lang_attribute", "default");
    if t != "html_lang_attribute" && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return t;
    }
    let locale = if ctx
        .reg::<rf_core::bloginfo::BloginfoProviders>()
        .is_some_and(|p| p.determine_locale.is_some())
    {
        rf_core::bloginfo::determine_locale(ctx)
    } else {
        crate::users::determine_locale(ctx)
    };
    locale.replace('_', "-")
}

/// `get_language_attributes( 'html' )` (filter `language_attributes`).
pub fn get_language_attributes(ctx: &Ctx) -> String {
    let mut attrs = Vec::new();
    if is_rtl(ctx) {
        attrs.push("dir=\"rtl\"".to_string());
    }
    let lang = bloginfo_language(ctx);
    if !lang.is_empty() {
        attrs.push(format!("lang=\"{}\"", rf_core::escape::esc_attr(&lang)));
        let html_type = if ctx.app.has_db() {
            rf_core::options::get_option_str(ctx, "html_type")
        } else {
            "text/html".into()
        };
        if html_type != "text/html" {
            attrs.push(format!("xml:lang=\"{}\"", rf_core::escape::esc_attr(&lang)));
        }
    }
    rf_core::hooks::apply_filters_str(
        ctx,
        "language_attributes",
        attrs.join(" "),
        &[json!("html")],
    )
}

/// The `wp_robots()` line printed by the die page (`wp_robots_no_robots` added,
/// `wp_robots_noindex_embeds`/`wp_robots_noindex_search` removed). When no
/// `wp_robots_max_image_preview_large` callback is registered (front-end crate not
/// loaded) its default behavior is applied inline.
fn die_robots(ctx: &Ctx) -> String {
    let blog_public = ctx.app.has_db() && rf_core::options::get_option_bool(ctx, "blog_public");
    let mut initial = Map::new();
    let has_max = ctx
        .hooks
        .borrow()
        .has_filter("wp_robots", Some("wp_robots_max_image_preview_large"))
        .is_some();
    if !has_max && blog_public {
        initial.insert("max-image-preview".into(), json!("large"));
    }
    add_filter(
        ctx,
        "wp_robots",
        "wp_robots_no_robots",
        10,
        move |_, v, _| {
            let mut m = v.as_object().cloned().unwrap_or_default();
            m.insert("noindex".into(), json!(true));
            if blog_public {
                m.insert("follow".into(), json!(true));
            } else {
                m.insert("nofollow".into(), json!(true));
            }
            Value::Object(m)
        },
    );
    remove_filter(ctx, "wp_robots", "wp_robots_noindex_embeds", None);
    remove_filter(ctx, "wp_robots", "wp_robots_noindex_search", None);
    let robots = apply_filters(ctx, "wp_robots", Value::Object(initial), &[]);
    let mut parts = Vec::new();
    if let Value::Object(m) = robots {
        for (k, v) in m {
            match v {
                Value::String(s) => parts.push(format!("{k}:{s}")),
                other if truthy(&other) => parts.push(k),
                _ => {}
            }
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    format!(
        "<meta name='robots' content='{}' />\n",
        rf_core::escape::esc_attr(&parts.join(", "))
    )
}

const DIE_STYLE: &str = include_str!("die_style.txt");

fn status_and_nocache(ctx: &Ctx, resp: &mut Response, status: u16) {
    resp.status = status;
    nocache_headers_on(ctx, resp);
}

/// `_default_wp_die_handler()` — the HTML error page (exact WordPress markup and CSS).
pub fn _default_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let mut message = p.message.clone();
    if p.message_is_string {
        if !p.additional_errors.is_empty() {
            let mut list = vec![message.clone()];
            for e in &p.additional_errors {
                list.push(e.get("message").map(to_php_string).unwrap_or_default());
            }
            message = format!(
                "<ul>\n\t\t<li>{}</li>\n\t</ul>",
                list.join("</li>\n\t\t<li>")
            );
        }
        message = format!("<div class=\"wp-die-message\">{message}</div>");
    }
    if !p.link_url.is_empty() && !p.link_text.is_empty() {
        let link_url = esc_url(ctx, &p.link_url);
        message.push_str(&format!(
            "\n<p><a href='{link_url}'>{}</a></p>",
            p.link_text
        ));
    }
    if p.back_link {
        message.push_str(&format!(
            "\n<p><a href='javascript:history.back()'>{}</a></p>",
            rf_core::l10n::__(ctx, "&laquo; Back", "default")
        ));
    }
    let mut resp = Response::new(p.response);
    let mut body = String::new();
    if did_action(ctx, "admin_head") == 0 {
        resp.set_header("Content-Type", &format!("text/html; charset={}", p.charset));
        status_and_nocache(ctx, &mut resp, p.response);
        // `language_attributes()` exists once general-template.php is loaded.
        let dir_attr = if args.text_direction.as_deref().unwrap_or("").is_empty()
            && !args.before_settings
        {
            get_language_attributes(ctx)
        } else {
            format!("dir='{}'", p.text_direction)
        };
        body.push_str(&format!(
            "<!DOCTYPE html>\n<html {dir_attr}>\n<head>\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset={}\" />\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t\t",
            p.charset
        ));
        // `wp_robots()` exists once robots-template.php is loaded.
        if !args.before_settings {
            body.push_str(&die_robots(ctx));
        }
        body.push_str(&format!("\t<title>{}</title>\n", p.title));
        body.push_str(DIE_STYLE);
        body.push_str("\t\t");
        if p.text_direction == "rtl" {
            body.push_str("body { font-family: Tahoma, Arial; }");
        }
        body.push_str("\t</style>\n</head>\n<body id=\"error-page\">\n");
    }
    body.push('\t');
    body.push_str(&message);
    body.push_str("</body>\n</html>\n\t");
    resp.body = body.into_bytes();
    resp
}

/// `_ajax_wp_die_handler()` — plain scalar body, default status 200.
pub fn _ajax_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let mut a = args.clone();
    if a.response.is_none() {
        a.response = Some(200);
    }
    let p = _wp_die_process_input(ctx, message, title, &a);
    let mut resp = Response::new(p.response);
    status_and_nocache(ctx, &mut resp, p.response);
    resp.body = p.message.into_bytes();
    resp
}

fn json_data(p: &ProcessedDie) -> Value {
    let mut data = Map::new();
    data.insert("status".into(), json!(p.response));
    if let Some(e) = &p.error_data {
        data.insert("error".into(), e.clone());
    }
    json!({
        "code": p.code,
        "message": p.message,
        "data": Value::Object(data),
        "additional_errors": Value::Array(p.additional_errors.clone()),
    })
}

/// `_json_wp_die_handler()`.
pub fn _json_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let mut data = json_data(&p);
    if let DieMessage::Int(i) = message {
        data["message"] = json!(i);
    }
    let mut resp = Response::new(p.response);
    resp.set_header(
        "Content-Type",
        &format!("application/json; charset={}", p.charset),
    );
    status_and_nocache(ctx, &mut resp, p.response);
    resp.body = rf_core::util::wp_json_encode(&data).into_bytes();
    resp
}

/// `_jsonp_wp_die_handler()`.
pub fn _jsonp_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let mut data = json_data(&p);
    if let DieMessage::Int(i) = message {
        data["message"] = json!(i);
    }
    let mut resp = Response::new(p.response);
    resp.set_header(
        "Content-Type",
        &format!("application/javascript; charset={}", p.charset),
    );
    resp.set_header("X-Content-Type-Options", "nosniff");
    resp.set_header("X-Robots-Tag", "noindex");
    status_and_nocache(ctx, &mut resp, p.response);
    let cb = ctx.req.query("_jsonp").unwrap_or("");
    resp.body = format!("/**/{cb}({})", rf_core::util::wp_json_encode(&data)).into_bytes();
    resp
}

/// `_xmlrpc_wp_die_handler()` — an `IXR_Error` fault document.
pub fn _xmlrpc_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let mut resp = Response::new(200);
    nocache_headers_on(ctx, &mut resp);
    let charset = if ctx.app.has_db() {
        rf_core::options::get_option_str(ctx, "blog_charset")
    } else {
        "UTF-8".into()
    };
    let fault = format!(
        "<methodResponse>\n  <fault>\n    <value>\n      <struct>\n        <member>\n          <name>faultCode</name>\n          <value><int>{}</int></value>\n        </member>\n        <member>\n          <name>faultString</name>\n          <value><string>{}</string></value>\n        </member>\n      </struct>\n    </value>\n  </fault>\n</methodResponse>\n",
        p.response,
        htmlspecialchars(&p.message)
    );
    let xml = if charset.is_empty() {
        resp.set_header("Content-Type", "text/xml");
        format!("<?xml version=\"1.0\"?>\n{fault}")
    } else {
        resp.set_header("Content-Type", &format!("text/xml; charset={charset}"));
        format!("<?xml version=\"1.0\" encoding=\"{charset}\"?>\n{fault}")
    };
    resp.set_header("Connection", "close");
    resp.body = xml.into_bytes();
    resp
}

/// `_xml_wp_die_handler()`.
pub fn _xml_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let xml = format!(
        "<error>\n    <code>{}</code>\n    <title><![CDATA[{}]]></title>\n    <message><![CDATA[{}]]></message>\n    <data>\n        <status>{}</status>\n    </data>\n</error>\n",
        p.code,
        htmlspecialchars(&p.title),
        htmlspecialchars(&p.message),
        p.response
    );
    let mut resp = Response::new(p.response);
    resp.set_header("Content-Type", &format!("text/xml; charset={}", p.charset));
    status_and_nocache(ctx, &mut resp, p.response);
    resp.body = xml.into_bytes();
    resp
}

/// `_scalar_wp_die_handler()` — `die( (string) $message )`.
pub fn _scalar_wp_die_handler(
    ctx: &Ctx,
    message: &DieMessage,
    title: &str,
    args: &DieArgs,
) -> Response {
    let p = _wp_die_process_input(ctx, message, title, args);
    let mut resp = Response::new(200);
    resp.body = p.message.into_bytes();
    resp
}

/// PHP `die( $text )` — a 200 response with the text as body.
pub fn die_text(text: &str) -> RfError {
    let mut r = Response::new(200);
    r.body = text.as_bytes().to_vec();
    RfError::halt(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::Request;

    fn ctx(path: &str) -> Ctx {
        Ctx::new(rf_core::testing::offline_app(), Request::get(path))
    }

    #[test]
    fn process_input_wp_error() {
        let c = ctx("/");
        let mut e = WpError::with_data("c1", "First msg", json!({"status": 404, "title": "T1"}));
        e.add("c2", "Second", None);
        e.add("c1", "Third", None);
        let p = _wp_die_process_input(&c, &DieMessage::Error(e), "", &DieArgs::default());
        assert_eq!(p.message, "First msg");
        assert_eq!(p.code, "c1");
        assert_eq!(p.response, 404);
        assert_eq!(p.title, "T1");
        assert_eq!(p.additional_errors.len(), 2);
        assert_eq!(p.additional_errors[0]["message"], json!("Third"));
        assert_eq!(p.additional_errors[1]["code"], json!("c2"));
    }

    #[test]
    fn ajax_and_json_handlers() {
        let c = ctx("/wp-admin/admin-ajax.php");
        let r = wp_die_response(&c, -1, "", DieArgs::status(403));
        assert_eq!(r.status, 403);
        assert_eq!(r.body_str(), "-1");
        assert_eq!(
            r.header("Cache-Control"),
            Some("no-cache, must-revalidate, max-age=0, no-store, private")
        );
        let r = wp_die_response(&c, 0, "", DieArgs::default());
        assert_eq!(r.status, 200);
        assert_eq!(r.body_str(), "0");

        let mut req = Request::get("/wp-json/x");
        req.headers
            .insert("accept".into(), "application/json".into());
        let c = Ctx::new(rf_core::testing::offline_app(), req);
        let r = wp_die_response(
            &c,
            "Sorry/no",
            "",
            DieArgs::status(401).with_code("rest_forbidden"),
        );
        assert_eq!(r.status, 401);
        assert_eq!(
            r.header("Content-Type"),
            Some("application/json; charset=UTF-8")
        );
        assert_eq!(
            r.body_str(),
            r#"{"code":"rest_forbidden","message":"Sorry\/no","data":{"status":401},"additional_errors":[]}"#
        );
    }

    #[test]
    fn xml_handler() {
        let mut req = Request::get("/feed/");
        req.headers
            .insert("accept".into(), "application/rss+xml".into());
        let c = Ctx::new(rf_core::testing::offline_app(), req);
        let r = wp_die_response(&c, "A <b>&", "", DieArgs::default());
        assert_eq!(
            r.body_str(),
            "<error>\n    <code>wp_die</code>\n    <title><![CDATA[WordPress &amp;rsaquo; Error]]></title>\n    <message><![CDATA[A &lt;b&gt;&amp;]]></message>\n    <data>\n        <status>500</status>\n    </data>\n</error>\n"
        );
    }
}
