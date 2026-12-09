//! Differential-test helpers: run the same REST request through real PHP WordPress
//! (`/var/www/wprust/reference/wp-php` with `RF_WP_DB` pointing at the Rust test's database
//! copy) and through rf-rest, and compare the JSON (status, headers, data) byte for byte.
#![allow(dead_code)]

use rf_core::{App, AppBuilder, Ctx, Map, Request, Value, json};
use std::process::Command;
use std::sync::Arc;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Is the dev MySQL server reachable?
pub fn db_available() -> bool {
    let cfg = rf_core::testing::test_config(rf_core::testing::REFERENCE_DB);
    rf_core::Db::connect(&cfg)
        .and_then(|db| db.get_var("SELECT 1", ()))
        .is_ok()
}

/// Is the PHP oracle usable?
pub fn php_available() -> bool {
    std::path::Path::new(WP_PHP).exists()
        && Command::new("php")
            .arg("-v")
            .output()
            .is_ok_and(|o| o.status.success())
}

/// Footnotes meta as registered by the footnotes block (blocklib, wave 3).
pub fn register_footnotes(b: &mut AppBuilder) {
    // Post types with show_in_rest + editor + custom-fields + revisions.
    for pt in ["post", "page", "wp_block"] {
        rf_models::meta::register_post_meta(
            b,
            pt,
            "footnotes",
            rf_models::meta::RegisterMetaArgs {
                r#type: "string".into(),
                single: true,
                show_in_rest: Value::Bool(true),
                revisions_enabled: true,
                ..Default::default()
            },
        );
    }
}

/// `add_filter( 'get_the_excerpt', 'wp_trim_excerpt', 10, 2 )` (owned by the front-end crate).
pub fn register_trim_excerpt(b: &mut AppBuilder) {
    b.hooks
        .add_filter("get_the_excerpt", "wp_trim_excerpt", 10, |ctx, v, args| {
            let raw = rf_core::php::to_php_string(&v);
            let content = args
                .first()
                .and_then(|p| p.get("post_content"))
                .map(rf_core::php::to_php_string)
                .unwrap_or_default();
            Value::String(rf_formatting::text::wp_trim_excerpt(
                ctx,
                &raw,
                move |ctx| {
                    let text = rf_blocks::excerpt_remove_blocks(ctx, &content);
                    let text = rf_blocks::excerpt_remove_footnotes(&text);
                    let removed = rf_core::hooks::get_callback(ctx, "the_content", "do_blocks");
                    if let Some((p, _)) = &removed {
                        rf_core::hooks::remove_filter(ctx, "the_content", "do_blocks", Some(*p));
                    }
                    let out = rf_core::hooks::apply_filters_str(ctx, "the_content", text, &[]);
                    if let Some((p, cb)) = removed {
                        rf_core::hooks::add_filter_arc(ctx, "the_content", "do_blocks", p, cb);
                    }
                    out
                },
            ))
        });
}

/// `block_core_paragraph_add_class()` (blocks/paragraph.php, blocklib).
pub fn register_paragraph_class(b: &mut AppBuilder) {
    b.hooks.add_filter(
        "render_block_core/paragraph",
        "block_core_paragraph_add_class",
        10,
        |_, v, _| {
            let html = rf_core::php::to_php_string(&v);
            if html.is_empty() {
                return v;
            }
            let mut p = rf_html::TagProcessor::new(html);
            if p.next_tag("p") {
                p.add_class("wp-block-paragraph");
            }
            Value::String(p.get_updated_html())
        },
    );
}

/// `register_block_core_site_logo_setting()` / `register_block_core_site_icon_setting()`
/// (blocks/site-logo.php, block library port, wave 3).
pub fn register_site_logo_settings(b: &mut AppBuilder) {
    b.hooks.add_action("rest_api_init", "register_block_core_site_logo_setting", 10, |ctx, _| {
        rf_rest::settings::register_setting(
            ctx,
            "general",
            "site_logo",
            rf_core::json!({"show_in_rest": {"name": "site_logo"}, "type": "integer", "label": "Logo", "description": "Site logo."}),
        );
    });
    b.hooks.add_action("rest_api_init", "register_block_core_site_icon_setting", 10, |ctx, _| {
        rf_rest::settings::register_setting(
            ctx,
            "general",
            "site_icon",
            rf_core::json!({"show_in_rest": true, "type": "integer", "label": "Icon", "description": "Site icon."}),
        );
    });
}

/// Boot an app on a fresh copy of `wp_ref` named `db` with the REST API installed.
pub fn boot(db: &str, setup: impl FnOnce(&mut AppBuilder)) -> Option<Arc<App>> {
    if !db_available() || !php_available() {
        eprintln!("skipping: dev MySQL or PHP oracle unavailable");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    // As the binary's glue: sanitize_option() is rf-formatting's.
    b.ext
        .insert(rf_core::options::OptionSanitizer(std::sync::Arc::new(
            |ctx: &Ctx, name: &str, value: Value| {
                rf_formatting::sanitize::sanitize_option(ctx, name, &value)
            },
        )));
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_auth::register(&mut b);
    rf_blocks::register(&mut b);
    b.registry::<rf_blocks::BlockHookPoints>().wpautop =
        Some(std::sync::Arc::new(|_: &Ctx, s: &str| {
            rf_formatting::autop::wpautop(s, true)
        }));
    rf_blocks::init(&mut b);
    register_paragraph_class(&mut b);
    register_footnotes(&mut b);
    register_trim_excerpt(&mut b);
    rf_rest::register(&mut b);
    register_site_logo_settings(&mut b);
    setup(&mut b);
    Some(b.build())
}

/// A request context like the oracle's (`HTTP_HOST` 127.0.0.1:8082, `REQUEST_URI` /).
pub fn ctx(app: &Arc<App>, user: u64) -> Ctx {
    let mut r = Request::get("/");
    r.host = "127.0.0.1:8082".into();
    r.headers.insert("host".into(), "127.0.0.1:8082".into());
    r.remote_addr = "127.0.0.1".into();
    let ctx = Ctx::new(app.clone(), r);
    rf_auth::authenticate::wp_set_current_user(&ctx, user);
    ctx
}

/// Run PHP in the reference install against database `db`.
pub fn php(db: &str, user: u64, code: &str) -> String {
    let mut c = Command::new(WP_PHP);
    c.arg(code).env("RF_WP_DB", db);
    if user > 0 {
        c.env("WP_USER", user.to_string());
    }
    let out = c.output().expect("run wp-php");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        panic!(
            "wp-php failed: {}\n{}",
            String::from_utf8_lossy(&out.stderr),
            stdout
        );
    }
    stdout
}

fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// A REST request spec.
#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub route: String,
    pub query: Value,
    pub body: Value,
    pub headers: Value,
    pub embed: Value,
    /// Raw body (`set_body()`).
    pub raw: String,
}

impl Req {
    pub fn new(method: &str, route: &str) -> Req {
        Req {
            method: method.into(),
            route: route.into(),
            query: json!({}),
            body: json!({}),
            headers: json!({}),
            embed: json!(false),
            raw: String::new(),
        }
    }
    pub fn get(route: &str) -> Req {
        Req::new("GET", route)
    }
    pub fn query(mut self, q: Value) -> Req {
        self.query = q;
        self
    }
    pub fn body(mut self, b: Value) -> Req {
        self.body = b;
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Req {
        self.headers[k] = json!(v);
        self
    }
    pub fn raw(mut self, body: &str) -> Req {
        self.raw = body.into();
        self
    }
    pub fn embed(mut self, e: Value) -> Req {
        self.embed = e;
        self
    }
}

/// The PHP side: `{"status","headers","data"}` JSON.
pub fn php_rest(db: &str, user: u64, req: &Req) -> String {
    php(db, user, &php_rest_code(req))
}

/// The PHP code run by [`php_rest`].
pub fn php_rest_code(req: &Req) -> String {
    format!(
        r#"$r = new WP_REST_Request({m}, {route});
$r->set_query_params(json_decode({q}, true));
$r->set_body_params(json_decode({b}, true));
foreach (json_decode({h}, true) as $k => $v) {{ $r->set_header($k, $v); }}
if ({raw} !== '') {{ $r->set_body({raw}); }}
$res = rest_do_request($r);
$server = rest_get_server();
$data = $server->response_to_data($res, json_decode({e}, true));
echo wp_json_encode(array('status' => $res->get_status(), 'headers' => $res->get_headers(), 'data' => $data));"#,
        m = php_str(&req.method),
        route = php_str(&req.route),
        q = php_str(&rf_core::util::wp_json_encode(&req.query)),
        b = php_str(&rf_core::util::wp_json_encode(&req.body)),
        h = php_str(&rf_core::util::wp_json_encode(&req.headers)),
        e = php_str(&rf_core::util::wp_json_encode(&req.embed)),
        raw = php_str(&req.raw),
    )
}

fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    }
}

/// The Rust side, same shape as [`php_rest`].
pub fn rust_rest(app: &Arc<App>, user: u64, req: &Req) -> String {
    let ctx = ctx(app, user);
    rust_rest_ctx(&ctx, req)
}

/// [`rust_rest`] on an existing context.
pub fn rust_rest_ctx(ctx: &Ctx, req: &Req) -> String {
    let r = rf_rest::request::RestRequest::new(&req.method, &req.route);
    r.set_query_params(to_map(&req.query));
    r.set_body_params(to_map(&req.body));
    for (k, v) in to_map(&req.headers) {
        r.set_header(&k, vec![rf_core::php::to_php_string(&v)]);
    }
    if !req.raw.is_empty() {
        r.set_body(req.raw.as_bytes().to_vec());
    }
    let res = rf_rest::api::rest_do_request(ctx, &r).expect("rest_do_request");
    let server = rf_rest::api::rest_get_server(ctx);
    let embed = match &req.embed {
        Value::Bool(true) => rf_rest::server::Embed::All,
        Value::Array(a) => {
            rf_rest::server::Embed::Rels(a.iter().map(rf_core::php::to_php_string).collect())
        }
        _ => rf_rest::server::Embed::None,
    };
    let data = server
        .response_to_data(ctx, &res, &embed)
        .expect("response_to_data");
    let headers: Map<String, Value> = res
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let headers = if headers.is_empty() {
        json!([])
    } else {
        Value::Object(headers)
    };
    rf_core::util::wp_json_encode(&json!({"status": res.status, "headers": headers, "data": data}))
}

/// Replace volatile substrings (nonces, timestamps, ...) matched by `patterns` in both
/// outputs before comparing.
pub fn normalize(s: &str, patterns: &[&str]) -> String {
    let mut out = s.to_string();
    for p in patterns {
        let re = regex::Regex::new(p).unwrap();
        out = re.replace_all(&out, "<X>").to_string();
    }
    out
}

/// Print a readable first difference of two JSON strings.
pub fn diff(a: &str, b: &str) -> String {
    let pos = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let start = pos.saturating_sub(200);
    let end_a = (pos + 200).min(a.len());
    let end_b = (pos + 200).min(b.len());
    format!(
        "first difference at byte {pos}\n php: …{}…\nrust: …{}…",
        a.get(start..end_a).unwrap_or(""),
        b.get(start..end_b).unwrap_or("")
    )
}

/// Assert equal (after normalization), printing a diff.
pub fn assert_same(label: &str, php: &str, rust: &str, patterns: &[&str]) {
    let p = normalize(php, patterns);
    let r = normalize(rust, patterns);
    if p != r {
        panic!(
            "{label}: PHP and Rust differ\n{}\n--- full php ---\n{}\n--- full rust ---\n{}",
            diff(&p, &r),
            p,
            r
        );
    }
}

/// Compare one request as `user` (0 = anonymous).
pub fn check(app: &Arc<App>, db: &str, user: u64, req: &Req, patterns: &[&str]) {
    let p = php_rest(db, user, req);
    let r = rust_rest(app, user, req);
    assert_same(
        &format!("{} {} (user {user})", req.method, req.route),
        &p,
        &r,
        patterns,
    );
}
