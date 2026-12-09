//! `wp-admin/admin-ajax.php`, `wp-admin/admin-post.php`, `WP_Ajax_Response`,
//! `wp_send_json*()` and the core Ajax handlers of `wp-admin/includes/ajax-actions.php`
//! that belong to the non-editor admin.
//!
//! ## Handler model
//!
//! PHP hooks a core handler as `add_action( 'wp_ajax_' . $action, 'wp_ajax_' . $fn, 1 )`
//! only when the request's action is in `$core_actions_get` / `$core_actions_post`. Here the
//! core handlers live in the [`AjaxHandlers`] boot registry (`action => fn(ctx) -> RfResult`);
//! [`admin_ajax`] hooks the matching one at priority 1 on `wp_ajax_{action}` exactly like
//! PHP, so plugins can still `remove_action()` it or add their own callbacks. A handler ends
//! the request by returning `Err(RfError::Halt(..))` (`wp_die()`, [`wp_send_json`], …).
//!
//! Other crates (post editor, media, themes, nav menus, …) register the core actions they own
//! with [`ajax_handlers_mut`]`(b).handlers.insert("inline-save", Arc::new(..))` at boot.
//! Plain plugin callbacks use `add_action("wp_ajax_foo", ..)` and end the request with
//! `ctx.exit(Some(response))`.

use crate::util::*;
use indexmap::IndexMap;
use rf_auth::die::{DieArgs, wp_die};
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Response, RfError, RfResult, Value, WpError, json};
use std::sync::Arc;

/// A core Ajax handler: `wp_ajax_{fn}()`.
pub type AjaxHandler = Arc<dyn Fn(&Ctx) -> RfResult<()> + Send + Sync>;

/// Boot registry of core Ajax handlers keyed by action name (`'add-tag'`, …). rf-admin fills
/// the actions it implements; sibling crates add theirs.
#[derive(Default, Clone)]
pub struct AjaxHandlers {
    /// `action => handler` for logged-in requests (`wp_ajax_{action}`).
    pub handlers: IndexMap<String, AjaxHandler>,
}

/// `$core_actions_get` of admin-ajax.php.
pub const CORE_ACTIONS_GET: &[&str] = &[
    "fetch-list",
    "ajax-tag-search",
    "wp-compression-test",
    "imgedit-preview",
    "oembed-cache",
    "autocomplete-user",
    "dashboard-widgets",
    "logged-in",
    "rest-nonce",
];

/// `$core_actions_post` + `$core_actions_post_deprecated` of admin-ajax.php.
pub const CORE_ACTIONS_POST: &[&str] = &[
    "oembed-cache", "image-editor", "delete-comment", "delete-tag", "delete-link",
    "delete-meta", "delete-post", "trash-post", "untrash-post", "delete-page", "dim-comment",
    "add-link-category", "add-tag", "get-tagcloud", "get-comments", "replyto-comment",
    "edit-comment", "add-menu-item", "add-meta", "add-user", "closed-postboxes",
    "hidden-columns", "update-welcome-panel", "menu-get-metabox", "wp-link-ajax",
    "menu-locations-save", "menu-quick-search", "meta-box-order", "get-permalink",
    "sample-permalink", "inline-save", "inline-save-tax", "find_posts", "widgets-order",
    "save-widget", "delete-inactive-widgets", "set-post-thumbnail", "date_format",
    "time_format", "wp-remove-post-lock", "dismiss-wp-pointer", "upload-attachment",
    "get-attachment", "query-attachments", "save-attachment", "save-attachment-compat",
    "send-link-to-editor", "send-attachment-to-editor", "save-attachment-order",
    "media-create-image-subsizes", "heartbeat", "get-revision-diffs",
    "save-user-color-scheme", "update-widget", "query-themes", "parse-embed",
    "set-attachment-thumbnail", "parse-media-shortcode", "destroy-sessions",
    "install-plugin", "activate-plugin", "update-plugin", "crop-image", "generate-password",
    "save-wporg-username", "delete-plugin", "search-plugins", "search-install-plugins",
    "activate-plugin", "update-theme", "delete-theme", "install-theme",
    "get-post-thumbnail-html", "get-community-events", "edit-theme-plugin-file",
    "wp-privacy-export-personal-data", "wp-privacy-erase-personal-data",
    "health-check-site-status-result", "health-check-dotorg-communication",
    "health-check-is-in-debug-mode", "health-check-background-updates",
    "health-check-loopback-requests", "health-check-get-sizes", "toggle-auto-updates",
    "send-password-reset",
    // $core_actions_post_deprecated
    "wp-fullscreen-save-post", "press-this-save-post", "press-this-add-category",
    "health-check-dotorg-communication", "health-check-is-in-debug-mode",
    "health-check-background-updates", "health-check-loopback-requests",
];

/// The [`AjaxHandlers`] registry for boot-time registration by other crates.
pub fn ajax_handlers_mut(b: &mut AppBuilder) -> &mut AjaxHandlers {
    b.registry::<AjaxHandlers>()
}

fn handler(f: fn(&Ctx) -> RfResult<()>) -> AjaxHandler {
    Arc::new(f)
}

/// Installs rf-admin's core handlers into [`AjaxHandlers`] (existing entries win, so a
/// sibling crate registered earlier keeps its own implementation).
pub fn register_core_handlers(b: &mut AppBuilder) {
    let list: &[(&str, fn(&Ctx) -> RfResult<()>)] = &[
        ("heartbeat", wp_ajax_heartbeat),
        ("logged-in", wp_ajax_logged_in),
        ("rest-nonce", wp_ajax_rest_nonce),
        ("wp-compression-test", wp_ajax_wp_compression_test),
        ("generate-password", wp_ajax_generate_password),
        ("closed-postboxes", wp_ajax_closed_postboxes),
        ("hidden-columns", wp_ajax_hidden_columns),
        ("meta-box-order", wp_ajax_meta_box_order),
        ("update-welcome-panel", wp_ajax_update_welcome_panel),
        ("dismiss-wp-pointer", wp_ajax_dismiss_wp_pointer),
        ("save-user-color-scheme", wp_ajax_save_user_color_scheme),
        ("date_format", wp_ajax_date_format),
        ("time_format", wp_ajax_time_format),
        ("autocomplete-user", wp_ajax_autocomplete_user),
        ("destroy-sessions", wp_ajax_destroy_sessions),
        ("delete-tag", wp_ajax_delete_tag),
        ("add-tag", crate::terms_screen::wp_ajax_add_tag),
        ("inline-save-tax", crate::terms_screen::wp_ajax_inline_save_tax),
        ("dim-comment", wp_ajax_dim_comment),
        ("delete-comment", wp_ajax_delete_comment),
        ("health-check-site-status-result", wp_ajax_health_check_site_status_result),
        ("ajax-tag-search", wp_ajax_ajax_tag_search),
        ("wp-remove-post-lock", wp_ajax_wp_remove_post_lock),
    ];
    let reg = b.registry::<AjaxHandlers>();
    for (name, f) in list {
        reg.handlers.entry((*name).to_string()).or_insert_with(|| handler(*f));
    }
}

/// Registers the global (boot-time) hooks of this module: `wp_refresh_nonces` →
/// `wp_refresh_heartbeat_nonces`, `heartbeat_settings` → `wp_heartbeat_set_suspension`.
pub fn register_hooks(h: &mut rf_core::hooks::Hooks) {
    h.add_filter("wp_refresh_nonces", "wp_refresh_heartbeat_nonces", 10, |ctx, v, _| {
        wp_refresh_heartbeat_nonces(ctx, v)
    });
    h.add_filter("heartbeat_settings", "wp_heartbeat_set_suspension", 10, |ctx, v, _| {
        wp_heartbeat_set_suspension(ctx, v)
    });
}

// ---------------------------------------------------------------------------------------
// Entry points.
// ---------------------------------------------------------------------------------------

/// `get_http_origin()` (filter `http_origin`).
pub fn get_http_origin(ctx: &Ctx) -> String {
    let origin = ctx.req.header("origin").unwrap_or("").to_string();
    rf_core::hooks::apply_filters_str(ctx, "http_origin", origin, &[])
}

fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit_once('@').map(|(_, h)| h).unwrap_or(hostport);
    match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => h.to_string(),
        _ => hostport.to_string(),
    }
}

/// `get_allowed_http_origins()` (filter `allowed_http_origins`).
pub fn get_allowed_http_origins(ctx: &Ctx) -> Vec<String> {
    let admin = url_host(&admin_url(ctx, ""));
    let home = url_host(&home_url(ctx, ""));
    let mut list: Vec<String> = Vec::new();
    for o in [
        format!("http://{admin}"),
        format!("https://{admin}"),
        format!("http://{home}"),
        format!("https://{home}"),
    ] {
        if !list.contains(&o) {
            list.push(o);
        }
    }
    let v = apply_filters(ctx, "allowed_http_origins", json!(list), &[]);
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `is_allowed_http_origin( $origin )` (filter `allowed_http_origin`).
pub fn is_allowed_http_origin(ctx: &Ctx, origin: Option<&str>) -> String {
    let mut o = match origin {
        Some(o) => o.to_string(),
        None => get_http_origin(ctx),
    };
    if !o.is_empty() && !get_allowed_http_origins(ctx).contains(&o) {
        o.clear();
    }
    let arg = origin.map(|s| json!(s)).unwrap_or(Value::Null);
    to_php_string(&apply_filters(ctx, "allowed_http_origin", json!(o), &[arg]))
}

/// `send_origin_headers()`. `Err(Halt)` for `OPTIONS` requests (PHP `exit`).
pub fn send_origin_headers(ctx: &Ctx) -> RfResult<Option<String>> {
    let origin = get_http_origin(ctx);
    let allowed = is_allowed_http_origin(ctx, Some(&origin));
    let options = ctx.req.method.eq_ignore_ascii_case("OPTIONS");
    if !allowed.is_empty() {
        ctx.header("Access-Control-Allow-Origin", &origin);
        ctx.header("Access-Control-Allow-Credentials", "true");
        if options {
            return Err(RfError::halt(Response::new(200)));
        }
        return Ok(Some(origin));
    }
    if options {
        ctx.status(403);
        return Err(RfError::halt(Response::new(403)));
    }
    Ok(None)
}

/// `send_nosniff_header()` (rf-core's shared implementation).
pub fn send_nosniff_header(ctx: &Ctx) {
    rf_core::http_api::send_nosniff_header(ctx)
}

fn blog_charset(ctx: &Ctx) -> String {
    let c = opt(ctx, "blog_charset");
    if c.is_empty() { "UTF-8".into() } else { c }
}

/// Runs `do_action( $tag )` where callbacks may be Rust Ajax handlers that halt: the halting
/// response is stored with `ctx.exit()` and returned here.
fn run_action(ctx: &Ctx, tag: &str) -> RfResult<()> {
    do_action(ctx, tag, &[]);
    if let Some(e) = ctx.st::<PendingAjaxError>().borrow_mut().0.take() {
        return Err(e);
    }
    ctx.check_exit()
}

#[derive(Default)]
struct PendingAjaxError(Option<RfError>);

/// Wraps an [`AjaxHandler`] as an action callback.
fn hook_handler(ctx: &Ctx, tag: &str, id: &str, priority: i32, h: AjaxHandler) {
    rf_core::hooks::add_action(ctx, tag, id, priority, move |ctx, _| {
        if ctx.exiting() {
            return;
        }
        match h(ctx) {
            Ok(()) => {}
            Err(RfError::Halt(r)) => ctx.exit(Some(*r)),
            Err(e) => {
                ctx.st::<PendingAjaxError>().borrow_mut().0 = Some(e);
                ctx.exit(None);
            }
        }
    });
}

/// `wp-admin/admin-ajax.php`.
pub fn admin_ajax(ctx: &Ctx) -> RfResult<Response> {
    {
        let mut env = ctx.env_mut();
        env.doing_ajax = true;
        env.is_admin = true;
    }
    send_origin_headers(ctx)?;
    ctx.header("Content-Type", &format!("text/html; charset={}", blog_charset(ctx)));
    ctx.header("X-Robots-Tag", "noindex");

    let action = match ctx.req.param_value("action") {
        Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) if truthy(v) => to_php_string(v),
        _ => return Err(wp_die(ctx, "0", "", 400u16)),
    };

    send_nosniff_header(ctx);
    rf_auth::redirect::nocache_headers(ctx);
    do_action(ctx, "admin_init", &[]);
    ctx.check_exit()?;

    let handlers = ctx.reg::<AjaxHandlers>().cloned().unwrap_or_default();
    if let Some(a) = get(ctx, "action").filter(|a| !a.is_empty())
        && CORE_ACTIONS_GET.contains(&a.as_str())
        && let Some(h) = handlers.handlers.get(&a)
    {
        let id = format!("wp_ajax_{}", a.replace('-', "_"));
        hook_handler(ctx, &format!("wp_ajax_{a}"), &id, 1, h.clone());
    }
    if let Some(a) = post(ctx, "action").filter(|a| !a.is_empty())
        && CORE_ACTIONS_POST.contains(&a.as_str())
        && let Some(h) = handlers.handlers.get(&a)
    {
        let id = format!("wp_ajax_{}", a.replace('-', "_"));
        hook_handler(ctx, &format!("wp_ajax_{a}"), &id, 1, h.clone());
    }
    hook_handler(
        ctx,
        "wp_ajax_nopriv_generate-password",
        "wp_ajax_nopriv_generate_password",
        10,
        handler(wp_ajax_nopriv_generate_password),
    );
    hook_handler(ctx, "wp_ajax_nopriv_heartbeat", "wp_ajax_nopriv_heartbeat", 1, handler(wp_ajax_nopriv_heartbeat));

    let tag = if ctx.is_user_logged_in() {
        format!("wp_ajax_{action}")
    } else {
        format!("wp_ajax_nopriv_{action}")
    };
    if !has_filter(ctx, &tag) {
        return Err(wp_die(ctx, "0", "", 400u16));
    }
    run_action(ctx, &tag)?;
    Err(wp_die(ctx, "0", "", DieArgs::default()))
}

/// `wp-admin/admin-post.php`.
pub fn admin_post(ctx: &Ctx) -> RfResult<Response> {
    ctx.env_mut().is_admin = true;
    send_origin_headers(ctx)?;
    rf_auth::redirect::nocache_headers(ctx);
    do_action(ctx, "admin_init", &[]);
    ctx.check_exit()?;
    let action = if req_nonempty(ctx, "action") {
        match ctx.req.param_value("action") {
            Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => {
                sanitize_text_field(ctx, &to_php_string(v))
            }
            // sanitize_text_field() of an array returns ''.
            _ => String::new(),
        }
    } else {
        String::new()
    };
    let prefix = if ctx.is_user_logged_in() { "admin_post" } else { "admin_post_nopriv" };
    if action.is_empty() {
        run_action(ctx, prefix)?;
    } else {
        let tag = format!("{prefix}_{action}");
        if !has_filter(ctx, &tag) {
            return Err(wp_die(ctx, "", "", 400u16));
        }
        run_action(ctx, &tag)?;
    }
    Ok(crate::bootstrap::finish(ctx))
}

// ---------------------------------------------------------------------------------------
// JSON / XML responses.
// ---------------------------------------------------------------------------------------

/// `wp_send_json( $response, $status_code )`: echoes the JSON and halts (`wp_die()` when
/// doing Ajax, `die` otherwise).
pub fn wp_send_json(ctx: &Ctx, response: &Value, status_code: Option<u16>) -> RfError {
    ctx.header("Content-Type", &format!("application/json; charset={}", blog_charset(ctx)));
    if let Some(s) = status_code {
        ctx.status(s);
    }
    ctx.echo(&wp_json_encode(response));
    if rf_auth::request::wp_doing_ajax(ctx) {
        let args = DieArgs { response: None, ..Default::default() };
        let mut r = rf_auth::die::wp_die_response(ctx, "", "", args);
        // `'response' => null`: the Ajax handler does not send a status of its own.
        if let Some(s) = status_code {
            r.status = s;
        }
        RfError::halt(r)
    } else {
        RfError::halt(Response::new(status_code.unwrap_or(200)))
    }
}

/// `wp_send_json_success( $value, $status_code )`.
pub fn wp_send_json_success(ctx: &Ctx, value: Option<Value>, status_code: Option<u16>) -> RfError {
    let mut r = json!({"success": true});
    if let Some(v) = value {
        r["data"] = v;
    }
    wp_send_json(ctx, &r, status_code)
}

/// `wp_send_json_error( $value, $status_code )` (a `WP_Error` value becomes
/// `[{code, message}, …]`; pass it already converted).
pub fn wp_send_json_error(ctx: &Ctx, value: Option<Value>, status_code: Option<u16>) -> RfError {
    let mut r = json!({"success": false});
    if let Some(v) = value {
        r["data"] = v;
    }
    wp_send_json(ctx, &r, status_code)
}

/// `WP_Error` → the `data` of `wp_send_json_error()`.
pub fn wp_error_to_json(e: &WpError) -> Value {
    let mut out = Vec::new();
    for (code, msgs) in &e.errors {
        for m in msgs {
            out.push(json!({"code": code, "message": m}));
        }
    }
    Value::Array(out)
}

/// One `WP_Ajax_Response::add()` argument set.
#[derive(Debug, Clone)]
pub struct AjaxResponseItem {
    /// `what` (default `object`).
    pub what: String,
    /// `action` (`None` = `$_POST['action']`).
    pub action: Option<String>,
    /// `id` (a `WP_Error` becomes the data and id 0).
    pub id: Result<String, WpError>,
    /// `old_id`.
    pub old_id: Option<String>,
    /// `position` (default `1`).
    pub position: String,
    /// `data` (string or `WP_Error`).
    pub data: Result<String, WpError>,
    /// `supplemental` (`key => scalar`), `None` = not an array.
    pub supplemental: Option<Vec<(String, String)>>,
}

impl Default for AjaxResponseItem {
    fn default() -> Self {
        AjaxResponseItem {
            what: "object".into(),
            action: None,
            id: Ok("0".into()),
            old_id: None,
            position: "1".into(),
            data: Ok(String::new()),
            supplemental: Some(Vec::new()),
        }
    }
}

/// `WP_Ajax_Response`.
#[derive(Debug, Clone, Default)]
pub struct WpAjaxResponse {
    /// `$responses` (XML fragments).
    pub responses: Vec<String>,
}

impl WpAjaxResponse {
    /// `new WP_Ajax_Response( $args )`.
    pub fn new(ctx: &Ctx, item: AjaxResponseItem) -> Self {
        let mut r = WpAjaxResponse::default();
        r.add(ctx, item);
        r
    }

    /// `WP_Ajax_Response::add()`.
    pub fn add(&mut self, ctx: &Ctx, a: AjaxResponseItem) -> String {
        let position: String = a
            .position
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-'))
            .collect();
        let (id, data) = match a.id {
            Err(e) => ("0".to_string(), Err(e)),
            Ok(id) => (id, a.data),
        };
        let response = match data {
            Err(e) => {
                let mut s = String::new();
                for code in e.get_error_codes() {
                    s.push_str(&format!(
                        "<wp_error code='{code}'><![CDATA[{}]]></wp_error>",
                        e.get_error_message_for(code)
                    ));
                    let Some(ed) = e.get_error_data(Some(code)) else { continue };
                    if !truthy(ed) {
                        continue;
                    }
                    s.push_str(&format!("<wp_error_data code='{code}'>"));
                    match ed {
                        Value::Object(m) => {
                            for (k, v) in m {
                                s.push_str(&format!("<{k}><![CDATA[{}]]></{k}>", to_php_string(v)));
                            }
                        }
                        Value::Array(l) => {
                            for (k, v) in l.iter().enumerate() {
                                s.push_str(&format!("<{k}><![CDATA[{}]]></{k}>", to_php_string(v)));
                            }
                        }
                        v => s.push_str(&format!("<![CDATA[{}]]>", to_php_string(v))),
                    }
                    s.push_str("</wp_error_data>");
                }
                s
            }
            Ok(d) => format!("<response_data><![CDATA[{d}]]></response_data>"),
        };
        let mut sup = String::new();
        if let Some(list) = &a.supplemental {
            for (k, v) in list {
                sup.push_str(&format!("<{k}><![CDATA[{v}]]></{k}>"));
            }
            sup = format!("<supplemental>{sup}</supplemental>");
        }
        let action = a.action.unwrap_or_else(|| post(ctx, "action").unwrap_or_default());
        let old = a.old_id.map(|o| format!("old_id='{o}' ")).unwrap_or_default();
        let what = &a.what;
        let x = format!(
            "<response action='{action}_{id}'><{what} id='{id}' {old}position='{position}'>{response}{sup}</{what}></response>"
        );
        self.responses.push(x.clone());
        x
    }

    /// `WP_Ajax_Response::send()` — halts.
    pub fn send(&self, ctx: &Ctx) -> RfError {
        let cs = blog_charset(ctx);
        ctx.header("Content-Type", &format!("text/xml; charset={cs}"));
        ctx.echo(&format!("<?xml version='1.0' encoding='{cs}' standalone='yes'?><wp_ajax>"));
        for r in &self.responses {
            ctx.echo(r);
        }
        ctx.echo("</wp_ajax>");
        if rf_auth::request::wp_doing_ajax(ctx) {
            wp_die(ctx, "", "", DieArgs::default())
        } else {
            RfError::halt(Response::new(200))
        }
    }
}

fn die_int(ctx: &Ctx, i: i64) -> RfError {
    wp_die(ctx, i, "", DieArgs::default())
}

fn die_str(ctx: &Ctx, s: &str) -> RfError {
    wp_die(ctx, s, "", DieArgs::default())
}

fn ajax_referer(ctx: &Ctx, action: &str, arg: Option<&str>) -> RfResult<()> {
    rf_auth::check_ajax_referer(ctx, action, arg, true).map(|_| ())
}

// ---------------------------------------------------------------------------------------
// Heartbeat.
// ---------------------------------------------------------------------------------------

fn post_data(ctx: &Ctx) -> Value {
    match ctx.req.post.get("data") {
        Some(v) if truthy(v) => match v {
            Value::Object(_) | Value::Array(_) => v.clone(),
            other => json!([other.clone()]),
        },
        _ => Value::Null,
    }
}

fn screen_id(ctx: &Ctx) -> String {
    match post(ctx, "screen_id") {
        Some(s) if truthy(&json!(s)) => sanitize_key(ctx, &s),
        _ => "front".into(),
    }
}

fn as_assoc(v: Value) -> Value {
    match v {
        Value::Array(a) if a.is_empty() => json!({}),
        other => other,
    }
}

/// `wp_ajax_nopriv_heartbeat()`.
pub fn wp_ajax_nopriv_heartbeat(ctx: &Ctx) -> RfResult<()> {
    let mut response = json!([]);
    let screen_id = screen_id(ctx);
    let data = post_data(ctx);
    if !data.is_null() {
        response = apply_filters(ctx, "heartbeat_nopriv_received", response, &[data, json!(screen_id)]);
    }
    response = apply_filters(ctx, "heartbeat_nopriv_send", response, &[json!(screen_id)]);
    do_action(ctx, "heartbeat_nopriv_tick", &[response.clone(), json!(screen_id)]);
    let mut response = as_assoc(response);
    response["server_time"] = json!(ctx.time());
    Err(wp_send_json(ctx, &response, None))
}

/// `wp_ajax_heartbeat()`.
pub fn wp_ajax_heartbeat(ctx: &Ctx) -> RfResult<()> {
    let nonce = post(ctx, "_nonce").unwrap_or_default();
    if !truthy(&json!(nonce)) {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let mut response = json!([]);
    let nonce_state = rf_auth::nonces::wp_verify_nonce(ctx, &nonce, "heartbeat-nonce");
    let screen_id = screen_id(ctx);
    let data = post_data(ctx);
    let data_arg = if data.is_null() { json!([]) } else { data.clone() };
    if nonce_state != Some(1) {
        response = apply_filters(ctx, "wp_refresh_nonces", response, &[data_arg.clone(), json!(screen_id)]);
        if nonce_state.is_none() {
            let mut r = as_assoc(response);
            r["nonces_expired"] = json!(true);
            return Err(wp_send_json(ctx, &r, None));
        }
    }
    if !data.is_null() {
        response = apply_filters(ctx, "heartbeat_received", response, &[data_arg, json!(screen_id)]);
    }
    response = apply_filters(ctx, "heartbeat_send", response, &[json!(screen_id)]);
    do_action(ctx, "heartbeat_tick", &[response.clone(), json!(screen_id)]);
    let mut response = as_assoc(response);
    response["server_time"] = json!(ctx.time());
    Err(wp_send_json(ctx, &response, None))
}

/// `wp_refresh_heartbeat_nonces( $response )`.
pub fn wp_refresh_heartbeat_nonces(ctx: &Ctx, response: Value) -> Value {
    let mut r = as_assoc(response);
    if r.is_object() {
        r["rest_nonce"] = json!(rf_auth::nonces::wp_create_nonce(ctx, "wp_rest"));
        r["heartbeat_nonce"] = json!(rf_auth::nonces::wp_create_nonce(ctx, "heartbeat-nonce"));
    }
    r
}

/// `wp_heartbeat_set_suspension( $settings )`.
pub fn wp_heartbeat_set_suspension(ctx: &Ctx, settings: Value) -> Value {
    let p = crate::state::pagenow(ctx);
    if p == "post.php" || p == "post-new.php" {
        let mut s = as_assoc(settings);
        if s.is_object() {
            s["suspension"] = json!("disable");
        }
        return s;
    }
    settings
}

// ---------------------------------------------------------------------------------------
// Small handlers.
// ---------------------------------------------------------------------------------------

/// `wp_ajax_logged_in()`.
pub fn wp_ajax_logged_in(ctx: &Ctx) -> RfResult<()> {
    Err(die_int(ctx, 1))
}

/// `wp_ajax_rest_nonce()` — `exit( wp_create_nonce( 'wp_rest' ) )`.
pub fn wp_ajax_rest_nonce(ctx: &Ctx) -> RfResult<()> {
    ctx.echo(&rf_auth::nonces::wp_create_nonce(ctx, "wp_rest"));
    Err(RfError::halt(Response::new(200)))
}

const COMPRESSION_TEST_STR: &str = "\"wpCompressionTest Lorem ipsum dolor sit amet consectetuer mollis sapien urna ut a. Eu nonummy condimentum fringilla tempor pretium platea vel nibh netus Maecenas. Hac molestie amet justo quis pellentesque est ultrices interdum nibh Morbi. Cras mattis pretium Phasellus ante ipsum ipsum ut sociis Suspendisse Lorem. Ante et non molestie. Porta urna Vestibulum egestas id congue nibh eu risus gravida sit. Ac augue auctor Ut et non a elit massa id sodales. Elit eu Nulla at nibh adipiscing mattis lacus mauris at tempus. Netus nibh quis suscipit nec feugiat eget sed lorem et urna. Pellentesque lacus at ut massa consectetuer ligula ut auctor semper Pellentesque. Ut metus massa nibh quam Curabitur molestie nec mauris congue. Volutpat molestie elit justo facilisis neque ac risus Ut nascetur tristique. Vitae sit lorem tellus et quis Phasellus lacus tincidunt nunc Fusce. Pharetra wisi Suspendisse mus sagittis libero lacinia Integer consequat ac Phasellus. Et urna ac cursus tortor aliquam Aliquam amet tellus volutpat Vestibulum. Justo interdum condimentum In augue congue tellus sollicitudin Quisque quis nibh.\"";

/// `wp_ajax_wp_compression_test()`. Output compression (`zlib.output_compression`) is never
/// enabled in RustFolio; `test=2` answers with the uncompressed-capable client rejected the
/// same way PHP does when neither deflate nor gzip is accepted (RustFolio does not link a
/// deflate encoder: `-1`, which makes the client fall back to uncompressed scripts).
pub fn wp_ajax_wp_compression_test(ctx: &Ctx) -> RfResult<()> {
    if !can(ctx, "manage_options") {
        return Err(die_int(ctx, -1));
    }
    if let Some(test) = get(ctx, "test") {
        ctx.header("Expires", "Wed, 11 Jan 1984 05:00:00 GMT");
        let now = chrono::DateTime::from_timestamp(ctx.time(), 0).unwrap_or_default();
        ctx.header("Last-Modified", &format!("{} GMT", now.format("%a, %d %b %Y %H:%M:%S")));
        ctx.header("Cache-Control", "no-cache, must-revalidate, max-age=0");
        ctx.header("Content-Type", "application/javascript; charset=UTF-8");
        match test.as_str() {
            "1" => {
                ctx.echo(COMPRESSION_TEST_STR);
                return Err(die_str(ctx, ""));
            }
            "2" => return Err(die_int(ctx, -1)),
            "no" | "yes" => {
                ajax_referer(ctx, "update_can_compress_scripts", None)?;
                let v = if test == "yes" { 1 } else { 0 };
                rf_core::options::update_option(ctx, "can_compress_scripts", json!(v), Some(true))?;
            }
            _ => {}
        }
    }
    Err(die_int(ctx, 0))
}

/// `wp_ajax_generate_password()`.
pub fn wp_ajax_generate_password(ctx: &Ctx) -> RfResult<()> {
    let pw = rf_auth::password::wp_generate_password(ctx, 24, true, false);
    Err(wp_send_json_success(ctx, Some(json!(pw)), None))
}

/// `wp_ajax_nopriv_generate_password()`.
pub fn wp_ajax_nopriv_generate_password(ctx: &Ctx) -> RfResult<()> {
    wp_ajax_generate_password(ctx)
}

fn explode_filter(s: Option<String>) -> Vec<String> {
    s.map(|s| s.split(',').filter(|p| !p.is_empty() && *p != "0").map(str::to_string).collect())
        .unwrap_or_default()
}

/// PHP `array_filter( explode() )` keeps the original keys; a list with gaps serializes as
/// an object.
fn filtered_list(s: Option<String>, exclude: &[&str]) -> Value {
    let Some(s) = s else { return json!([]) };
    let mut m = rf_core::Map::new();
    let mut contiguous = true;
    for (i, p) in s.split(',').enumerate() {
        if p.is_empty() || p == "0" || exclude.contains(&p) {
            contiguous = false;
            continue;
        }
        m.insert(i.to_string(), json!(p));
    }
    if contiguous {
        Value::Array(m.into_iter().map(|(_, v)| v).collect())
    } else {
        Value::Object(m)
    }
}

fn page_arg(ctx: &Ctx) -> RfResult<String> {
    let page = post(ctx, "page").unwrap_or_default();
    if sanitize_key(ctx, &page) != page {
        return Err(die_int(ctx, 0));
    }
    Ok(page)
}

/// `wp_ajax_closed_postboxes()`.
pub fn wp_ajax_closed_postboxes(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "closedpostboxes", Some("closedpostboxesnonce"))?;
    let closed = filtered_list(post(ctx, "closed"), &[]);
    let hidden = filtered_list(post(ctx, "hidden"), &["submitdiv", "linksubmitdiv", "manage-menu", "create-menu"]);
    let page = page_arg(ctx)?;
    let uid = ctx.current_user_id();
    if uid == 0 {
        return Err(die_int(ctx, -1));
    }
    rf_models::users::update_user_meta(ctx, uid, &format!("closedpostboxes_{page}"), closed)?;
    rf_models::users::update_user_meta(ctx, uid, &format!("metaboxhidden_{page}"), hidden)?;
    Err(die_int(ctx, 1))
}

/// `wp_ajax_hidden_columns()`.
pub fn wp_ajax_hidden_columns(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "screen-options-nonce", Some("screenoptionnonce"))?;
    let page = page_arg(ctx)?;
    let uid = ctx.current_user_id();
    if uid == 0 {
        return Err(die_int(ctx, -1));
    }
    let hidden: Vec<String> = match post(ctx, "hidden") {
        Some(h) if truthy(&json!(h)) => h.split(',').map(str::to_string).collect(),
        _ => Vec::new(),
    };
    rf_models::users::update_user_meta(ctx, uid, &format!("manage{page}columnshidden"), json!(hidden))?;
    Err(die_int(ctx, 1))
}

/// `wp_ajax_meta_box_order()`.
pub fn wp_ajax_meta_box_order(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "meta-box-order", None)?;
    let order = ctx.req.post.get("order").cloned().map(|v| match v {
        Value::Object(_) | Value::Array(_) => v,
        other => json!([other]),
    });
    let page_columns = match post(ctx, "page_columns") {
        None => json!("auto"),
        Some(p) if p == "auto" => json!("auto"),
        Some(p) => json!(value_intval(&json!(p))),
    };
    let page = page_arg(ctx)?;
    let uid = ctx.current_user_id();
    if uid == 0 {
        return Err(die_int(ctx, -1));
    }
    if let Some(o) = order.filter(truthy) {
        rf_models::users::update_user_meta(ctx, uid, &format!("meta-box-order_{page}"), o)?;
    }
    if truthy(&page_columns) {
        rf_models::users::update_user_meta(ctx, uid, &format!("screen_layout_{page}"), page_columns)?;
    }
    Err(wp_send_json_success(ctx, None, None))
}

/// `wp_ajax_update_welcome_panel()`.
pub fn wp_ajax_update_welcome_panel(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "welcome-panel-nonce", Some("welcomepanelnonce"))?;
    if !can(ctx, "edit_theme_options") {
        return Err(die_int(ctx, -1));
    }
    let visible = ctx.req.post.get("visible").is_some_and(truthy);
    rf_models::users::update_user_meta(ctx, ctx.current_user_id(), "show_welcome_panel", json!(if visible { 1 } else { 0 }))?;
    Err(die_int(ctx, 1))
}

/// `wp_ajax_dismiss_wp_pointer()`.
pub fn wp_ajax_dismiss_wp_pointer(ctx: &Ctx) -> RfResult<()> {
    let pointer = post(ctx, "pointer").unwrap_or_default();
    if sanitize_key(ctx, &pointer) != pointer {
        return Err(die_int(ctx, 0));
    }
    let uid = ctx.current_user_id();
    let cur = to_php_string(&rf_models::users::get_user_meta(ctx, uid, "dismissed_wp_pointers", true));
    let mut dismissed = explode_filter(Some(cur));
    if dismissed.contains(&pointer) {
        return Err(die_int(ctx, 0));
    }
    dismissed.push(pointer);
    rf_models::users::update_user_meta(ctx, uid, "dismissed_wp_pointers", json!(dismissed.join(",")))?;
    Err(die_int(ctx, 1))
}

/// `wp_ajax_save_user_color_scheme()`.
pub fn wp_ajax_save_user_color_scheme(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "save-color-scheme", Some("nonce"))?;
    let scheme = sanitize_key(ctx, &post(ctx, "color_scheme").unwrap_or_default());
    if !rf_assets::default_styles::admin_css_colors(ctx).iter().any(|c| c.key == scheme) {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let uid = ctx.current_user_id();
    let prev = to_php_string(&rf_models::users::get_user_meta(ctx, uid, "admin_color", true));
    rf_models::users::update_user_meta(ctx, uid, "admin_color", json!(scheme))?;
    Err(wp_send_json_success(
        ctx,
        Some(json!({
            "previousScheme": format!("admin-color-{prev}"),
            "currentScheme": format!("admin-color-{scheme}"),
        })),
        None,
    ))
}

fn format_preview(ctx: &Ctx, option: &str) -> RfResult<()> {
    let raw = post(ctx, "date").unwrap_or_default();
    let fmt = to_php_string(&rf_core::options::sanitize_option(ctx, option, json!(raw)));
    let out = rf_l10n::date::date_i18n(ctx, &fmt, None, false);
    Err(die_str(ctx, &out))
}

/// `wp_ajax_date_format()`.
pub fn wp_ajax_date_format(ctx: &Ctx) -> RfResult<()> {
    format_preview(ctx, "date_format")
}

/// `wp_ajax_time_format()`.
pub fn wp_ajax_time_format(ctx: &Ctx) -> RfResult<()> {
    format_preview(ctx, "time_format")
}

/// `wp_ajax_autocomplete_user()` — multisite only; on a single site it is always `-1`.
pub fn wp_ajax_autocomplete_user(ctx: &Ctx) -> RfResult<()> {
    if !is_multisite() || !can(ctx, "promote_users") {
        return Err(die_int(ctx, -1));
    }
    if !can(ctx, "manage_network_users") && !apply_filters_bool(ctx, "autocomplete_users_for_site_admins", false, &[]) {
        return Err(die_int(ctx, -1));
    }
    Err(die_int(ctx, 0))
}

/// `wp_ajax_destroy_sessions()`.
pub fn wp_ajax_destroy_sessions(ctx: &Ctx) -> RfResult<()> {
    let uid = value_intval(ctx.req.post.get("user_id").unwrap_or(&Value::Null)).max(0) as u64;
    let mut user = rf_models::users::get_userdata(ctx, uid)?;
    if let Some(u) = &user {
        let nonce = post(ctx, "nonce").unwrap_or_default();
        if !can_id(ctx, "edit_user", u.id)
            || rf_auth::nonces::wp_verify_nonce(ctx, &nonce, &format!("update-user_{}", u.id)).is_none()
        {
            user = None;
        }
    }
    let Some(user) = user else {
        return Err(wp_send_json_error(
            ctx,
            Some(json!({"message": __(ctx, "Could not log out user sessions. Please try again.")})),
            None,
        ));
    };
    let sessions = rf_auth::sessions::SessionTokens::get_instance(ctx, user.id);
    let message = if ctx.current_user_id() == user.id {
        sessions.destroy_others(ctx, &rf_auth::sessions::wp_get_session_token(ctx))?;
        __(ctx, "You are now logged out everywhere else.")
    } else {
        sessions.destroy_all(ctx)?;
        sprintf(&__(ctx, "%s has been logged out."), &[&user.display_name])
    };
    Err(wp_send_json_success(ctx, Some(json!({"message": message})), None))
}

// ---------------------------------------------------------------------------------------
// Terms and comments.
// ---------------------------------------------------------------------------------------

/// `wp_ajax_delete_tag()`.
pub fn wp_ajax_delete_tag(ctx: &Ctx) -> RfResult<()> {
    let tag_id = value_intval(ctx.req.post.get("tag_ID").unwrap_or(&Value::Null));
    ajax_referer(ctx, &format!("delete-tag_{tag_id}"), None)?;
    if !can_id(ctx, "delete_term", tag_id.max(0) as u64) {
        return Err(die_int(ctx, -1));
    }
    let taxonomy = match post(ctx, "taxonomy") {
        Some(t) if truthy(&json!(t)) => t,
        _ => "post_tag".into(),
    };
    let tag = rf_models::terms::get_term(ctx, tag_id.max(0) as u64, &taxonomy).ok().flatten();
    if tag.is_none() {
        return Err(die_int(ctx, 1));
    }
    match rf_models::terms::wp_delete_term(ctx, tag_id as u64, &taxonomy, &json!({}))? {
        Ok(true) => Err(die_int(ctx, 1)),
        _ => Err(die_int(ctx, 0)),
    }
}

/// `wp_ajax_ajax_tag_search()`: the term names matching `q` (the last comma-separated
/// part), one per line.
pub fn wp_ajax_ajax_tag_search(ctx: &Ctx) -> RfResult<()> {
    let Some(tax) = get(ctx, "tax").filter(|_| get_isset(ctx, "tax")) else {
        return Err(die_int(ctx, 0));
    };
    let taxonomy = sanitize_key(ctx, &tax);
    let Some(tax_obj) = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy) else {
        return Err(die_int(ctx, 0));
    };
    if !can(ctx, tax_obj.cap.get("assign_terms").map(String::as_str).unwrap_or("")) {
        return Err(die_int(ctx, -1));
    }
    let mut search = get(ctx, "q").unwrap_or_default();
    let comma = _x(ctx, ",", "tag delimiter");
    if comma != "," {
        search = search.replace(&comma, ",");
    }
    if let Some(last) = search.rsplit(',').next().filter(|_| search.contains(',')) {
        search = last.to_string();
    }
    let search = rf_formatting::phpfn::trim(&search).to_string();
    let tax_value = rf_models::taxonomies::taxonomy_to_value(&tax_obj);
    let min_chars = value_intval(&apply_filters(ctx, "term_search_min_chars", json!(2), &[tax_value.clone(), json!(search)]));
    if min_chars == 0 || (search.len() as i64) < min_chars {
        return Err(die_str(ctx, ""));
    }
    let number = if get_isset(ctx, "number") { ctx.req.get.get("number").map(value_intval).unwrap_or(0) } else { 0 };
    let args = json!({"taxonomy": taxonomy, "name__like": search, "fields": "names", "hide_empty": false, "number": number});
    let names: Vec<Value> = match rf_models::terms::query::get_terms(ctx, &args) {
        Ok(Ok(rf_models::terms::query::TermsResult::Strings(v))) => v.into_iter().map(Value::String).collect(),
        _ => Vec::new(),
    };
    let results = apply_filters(ctx, "ajax_term_search_results", Value::Array(names), &[tax_value, json!(search)]);
    let lines: Vec<String> = match &results {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    };
    ctx.echo(&lines.join("\n"));
    Err(die_str(ctx, ""))
}

/// `wp_ajax_wp_remove_post_lock()`: releases the edit lock of the current user by moving
/// `_edit_lock` back to just inside the lock window.
pub fn wp_ajax_wp_remove_post_lock(ctx: &Ctx) -> RfResult<()> {
    let nonempty = |k: &str| ctx.req.post.get(k).is_some_and(truthy);
    if !nonempty("post_ID") || !nonempty("active_post_lock") {
        return Err(die_int(ctx, 0));
    }
    let post_id = value_intval(ctx.req.post.get("post_ID").unwrap_or(&Value::Null));
    let the_post = if post_id > 0 { rf_models::posts::get_post(ctx, post_id as u64)? } else { None };
    if the_post.is_none() {
        return Err(die_int(ctx, 0));
    }
    ajax_referer(ctx, &format!("update-post_{post_id}"), None)?;
    if !can_id(ctx, "edit_post", post_id as u64) {
        return Err(die_int(ctx, -1));
    }
    let raw = post(ctx, "active_post_lock").unwrap_or_default();
    let active: Vec<u64> = raw.split(':').map(|p| rf_core::php::absint(&json!(p))).collect();
    if active.get(1).copied() != Some(ctx.current_user_id()) {
        return Err(die_int(ctx, 0));
    }
    let window = value_intval(&apply_filters(ctx, "wp_check_post_lock_window", json!(150), &[]));
    let new_lock = format!("{}:{}", ctx.time() - window + 5, active[1]);
    let prev = active.iter().map(u64::to_string).collect::<Vec<_>>().join(":");
    rf_models::meta::update_post_meta(ctx, post_id as u64, "_edit_lock", json!(new_lock), &json!(prev))?;
    Err(die_int(ctx, 1))
}

/// `get_comment_link( $comment )` through the [`crate::slots::AdminSlots::comment_link`] slot.
pub fn get_comment_link(ctx: &Ctx, comment_id: u64) -> String {
    if let Some(f) = crate::slots::slots(ctx).comment_link {
        return f(ctx, comment_id);
    }
    let Ok(Some(c)) = rf_models::comments::get_comment(ctx, comment_id) else { return String::new() };
    format!("{}#comment-{}", crate::links::get_permalink(ctx, c.comment_post_id), c.comment_id)
}

fn count(counts: &Value, key: &str) -> i64 {
    counts.get(key).map(value_intval).unwrap_or(0)
}

/// `_wp_ajax_delete_comment_response( $comment_id, $delta )`.
pub fn _wp_ajax_delete_comment_response(ctx: &Ctx, comment_id: u64, delta: i64) -> RfError {
    let pint = |k: &str| ctx.req.post.get(k).map(value_intval).unwrap_or(0);
    let mut total = pint("_total");
    let per_page = pint("_per_page");
    let page = pint("_page");
    let url = post(ctx, "_url").map(|u| esc_url_raw(ctx, &u)).unwrap_or_default();
    let comment = rf_models::comments::get_comment(ctx, comment_id).ok().flatten();
    let post_id = comment.as_ref().map(|c| c.comment_post_id.to_string()).unwrap_or_default();
    if total == 0 || per_page == 0 || page == 0 || url.is_empty() {
        let time = ctx.time();
        let status = comment.as_ref().map(|c| c.comment_approved.clone()).unwrap_or_default();
        let link = if value_intval(&json!(status)) == 1 { get_comment_link(ctx, comment_id) } else { String::new() };
        let counts = rf_models::comments::wp_count_comments(ctx, 0).unwrap_or(Value::Null);
        let (approved, moderated) = (count(&counts, "approved"), count(&counts, "moderated"));
        let sup = vec![
            ("status".into(), status),
            ("postId".into(), post_id),
            ("time".into(), time.to_string()),
            ("in_moderation".into(), moderated.to_string()),
            (
                "i18n_comments_text".into(),
                sprintf(&_n(ctx, "%s Comment", "%s Comments", approved), &[&number_format_i18n(ctx, approved)]),
            ),
            (
                "i18n_moderation_text".into(),
                sprintf(
                    &_n(ctx, "%s Comment in moderation", "%s Comments in moderation", moderated),
                    &[&number_format_i18n(ctx, moderated)],
                ),
            ),
            ("comment_link".into(), link),
        ];
        let r = WpAjaxResponse::new(
            ctx,
            AjaxResponseItem {
                what: "comment".into(),
                id: Ok(comment_id.to_string()),
                supplemental: Some(sup),
                ..Default::default()
            },
        );
        return r.send(ctx);
    }
    total = (total + delta).max(0);
    // PHP also refreshes on `1 === mt_rand( 1, $per_page )`; the refresh is deterministic
    // here only for exact page boundaries (the random branch yields the same value when the
    // client's total is accurate).
    if total % per_page == 0 {
        let mut post_filter = 0u64;
        let mut status = "all".to_string();
        let mut has_type = false;
        if let Some((_, q)) = url.split_once('?') {
            let q = q.split('#').next().unwrap_or("");
            let vars = rf_core::http::parse_str(q);
            if let Some(s) = vars.get("comment_status").filter(|v| truthy(v)) {
                status = to_php_string(s);
            }
            if let Some(p) = vars.get("p").filter(|v| truthy(v)) {
                post_filter = value_intval(p).max(0) as u64;
            }
            has_type = vars.get("comment_type").is_some_and(truthy);
        }
        if !has_type {
            let c = rf_models::comments::wp_count_comments(ctx, post_filter).unwrap_or(Value::Null);
            if let Some(v) = c.get(&status) {
                total = value_intval(v);
            }
        }
    }
    let counts = rf_models::comments::wp_count_comments(ctx, 0).unwrap_or(Value::Null);
    let moderated = count(&counts, "moderated");
    let pages = (total as f64 / per_page as f64).ceil() as i64;
    let sup = vec![
        ("status".into(), comment.as_ref().map(|c| c.comment_approved.clone()).unwrap_or_default()),
        ("postId".into(), post_id),
        ("total_items_i18n".into(), sprintf(&_n(ctx, "%s item", "%s items", total), &[&number_format_i18n(ctx, total)])),
        ("total_pages".into(), pages.to_string()),
        ("total_pages_i18n".into(), number_format_i18n(ctx, pages)),
        ("total".into(), total.to_string()),
        ("time".into(), ctx.time().to_string()),
        ("in_moderation".into(), moderated.to_string()),
        (
            "i18n_moderation_text".into(),
            sprintf(
                &_n(ctx, "%s Comment in moderation", "%s Comments in moderation", moderated),
                &[&number_format_i18n(ctx, moderated)],
            ),
        ),
    ];
    WpAjaxResponse::new(
        ctx,
        AjaxResponseItem {
            what: "comment".into(),
            id: Ok(comment_id.to_string()),
            supplemental: Some(sup),
            ..Default::default()
        },
    )
    .send(ctx)
}

/// `wp_ajax_dim_comment()`.
pub fn wp_ajax_dim_comment(ctx: &Ctx) -> RfResult<()> {
    let id = ctx.req.post.get("id").map(value_intval).unwrap_or(0).max(0) as u64;
    let Some(comment) = rf_models::comments::get_comment(ctx, id)? else {
        let e = WpError::new("invalid_comment", sprintf(&__(ctx, "Comment %d does not exist"), &[&id.to_string()]));
        return Err(WpAjaxResponse::new(ctx, AjaxResponseItem { what: "comment".into(), id: Err(e), ..Default::default() }).send(ctx));
    };
    if !can_id(ctx, "edit_comment", comment.comment_id) && !can(ctx, "moderate_comments") {
        return Err(die_int(ctx, -1));
    }
    let current = rf_models::comments::wp_get_comment_status(ctx, comment.comment_id)?.unwrap_or("");
    if post(ctx, "new").as_deref() == Some(current) {
        return Err(die_int(ctx, ctx.time()));
    }
    ajax_referer(ctx, &format!("approve-comment_{id}"), None)?;
    let new = if matches!(current, "unapproved" | "spam") { "approve" } else { "hold" };
    if let Err(e) = rf_models::comments::wp_set_comment_status(ctx, comment.comment_id, new, true)? {
        return Err(WpAjaxResponse::new(ctx, AjaxResponseItem { what: "comment".into(), id: Err(e), ..Default::default() }).send(ctx));
    }
    Err(_wp_ajax_delete_comment_response(ctx, comment.comment_id, -1))
}

/// `wp_ajax_delete_comment()`.
pub fn wp_ajax_delete_comment(ctx: &Ctx) -> RfResult<()> {
    let id = ctx.req.post.get("id").map(value_intval).unwrap_or(0).max(0) as u64;
    let Some(comment) = rf_models::comments::get_comment(ctx, id)? else {
        return Err(die_int(ctx, ctx.time()));
    };
    if !can_id(ctx, "edit_comment", comment.comment_id) {
        return Err(die_int(ctx, -1));
    }
    ajax_referer(ctx, &format!("delete-comment_{id}"), None)?;
    let status = rf_models::comments::wp_get_comment_status(ctx, id)?.unwrap_or("");
    let is1 = |k: &str| post(ctx, k).as_deref() == Some("1");
    let cs = post(ctx, "comment_status");
    let mut delta = -1;
    let result = if is1("trash") {
        if status == "trash" {
            return Err(die_int(ctx, ctx.time()));
        }
        rf_models::comments::wp_trash_comment(ctx, id)?
    } else if is1("untrash") {
        if status != "trash" {
            return Err(die_int(ctx, ctx.time()));
        }
        let r = rf_models::comments::wp_untrash_comment(ctx, id)?;
        if cs.as_deref() != Some("trash") {
            delta = 1;
        }
        r
    } else if is1("spam") {
        if status == "spam" {
            return Err(die_int(ctx, ctx.time()));
        }
        rf_models::comments::wp_spam_comment(ctx, id)?
    } else if is1("unspam") {
        if status != "spam" {
            return Err(die_int(ctx, ctx.time()));
        }
        let r = rf_models::comments::wp_unspam_comment(ctx, id)?;
        if cs.as_deref() != Some("spam") {
            delta = 1;
        }
        r
    } else if is1("delete") {
        rf_models::comments::wp_delete_comment(ctx, id, false)?
    } else {
        return Err(die_int(ctx, -1));
    };
    if result {
        return Err(_wp_ajax_delete_comment_response(ctx, id, delta));
    }
    Err(die_int(ctx, 0))
}

// ---------------------------------------------------------------------------------------
// Site Health.
// ---------------------------------------------------------------------------------------

/// `wp_ajax_health_check_site_status_result()`.
pub fn wp_ajax_health_check_site_status_result(ctx: &Ctx) -> RfResult<()> {
    ajax_referer(ctx, "health-check-site-status-result", None)?;
    if !can(ctx, "view_site_health_checks") {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let counts = ctx.req.post.get("counts").cloned().unwrap_or(Value::Null);
    rf_core::options::set_transient(ctx, "health-check-site-status-result", json!(wp_json_encode(&counts)), 0)?;
    Err(wp_send_json_success(ctx, None, None))
}
