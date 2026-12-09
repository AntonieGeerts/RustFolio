//! Differential tests of the full HTTP entry (`rest_api_loaded()` → `WP_REST_Server::serve_request()`):
//! status, every response header and the body, compared with a real PHP WordPress served by
//! `php -S` on the same database copy (so `header()` calls, cookie authentication, nonces,
//! `_envelope`, `_jsonp`, `_method`, HEAD, CORS and no-cache headers are all exercised).

mod common;

use common::*;
use indexmap::IndexMap;
use rf_core::{App, Ctx, Request};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
const DOCROOT: &str = "/var/www/wprust/reference/wp-eval";
const HOST: &str = "127.0.0.1:8081";

/// A `php -S` server on a private port serving the reference WordPress on database `db`.
struct PhpServer {
    child: Child,
    port: u16,
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl PhpServer {
    fn start(db: &str, salt: u16) -> Option<PhpServer> {
        Self::start_env(db, salt, &[])
    }

    fn start_env(db: &str, salt: u16, envs: &[(&str, &str)]) -> Option<PhpServer> {
        let base = 21000 + (std::process::id() % 2000) as u16 * 4 + salt;
        for port in [base, base + 8000] {
            if port_open(port) {
                continue;
            }
            let child = Command::new("php")
                .arg("-d")
                .arg(format!("auto_prepend_file={PREPEND}"))
                .arg("-S")
                .arg(format!("127.0.0.1:{port}"))
                .arg("-t")
                .arg(DOCROOT)
                .env("RF_WP_DB", db)
                .envs(envs.iter().copied())
                .env("PHP_CLI_SERVER_WORKERS", "1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let srv = PhpServer { child, port };
            for _ in 0..100 {
                if port_open(port) {
                    return Some(srv);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        None
    }
}

/// Is something listening on `127.0.0.1:port`? (Short timeout: connecting to a closed
/// port can hang for minutes on some network setups.)
fn port_open(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// One HTTP request, described for both sides.
#[derive(Clone, Default)]
struct HttpReq {
    method: String,
    /// Path + query string (`/?rest_route=/wp/v2/posts&per_page=1`).
    uri: String,
    headers: Vec<(String, String)>,
    cookies: IndexMap<String, String>,
    body: String,
}

impl HttpReq {
    fn new(method: &str, uri: &str) -> HttpReq {
        HttpReq {
            method: method.into(),
            uri: uri.into(),
            ..Default::default()
        }
    }
    fn header(mut self, k: &str, v: &str) -> HttpReq {
        self.headers.push((k.into(), v.into()));
        self
    }
    fn cookies(mut self, c: &IndexMap<String, String>) -> HttpReq {
        self.cookies = c.clone();
        self
    }
    fn form(mut self, body: &str) -> HttpReq {
        self.body = body.into();
        self.headers.push((
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        ));
        self
    }
    fn json(mut self, body: &str) -> HttpReq {
        self.body = body.into();
        self.headers
            .push(("Content-Type".into(), "application/json".into()));
        self
    }
}

/// `(status, sorted headers "name: value" with lower-cased names, body)`.
type Out = (u16, Vec<String>, String);

const IGNORED: &[&str] = &["host", "date", "connection", "x-powered-by", "content-length"];

fn php_http(srv: &PhpServer, r: &HttpReq) -> Out {
    let mut s = TcpStream::connect(("127.0.0.1", srv.port)).expect("connect php");
    s.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let mut req = format!("{} {} HTTP/1.0\r\nHost: {HOST}\r\n", r.method, r.uri);
    for (k, v) in &r.headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !r.cookies.is_empty() {
        let c: Vec<String> = r.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
        req.push_str(&format!("Cookie: {}\r\n", c.join("; ")));
    }
    if !r.body.is_empty() || r.method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", r.body.len()));
    }
    req.push_str("\r\n");
    req.push_str(&r.body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let mut headers: Vec<String> = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
        .filter(|(k, _)| !IGNORED.contains(&k.as_str()))
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    headers.sort();
    (status, headers, body.to_string())
}

fn rust_http(app: &Arc<App>, r: &HttpReq) -> Out {
    let mut req = Request::get(&r.uri);
    req.method = r.method.clone();
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    for (k, v) in &r.headers {
        req.headers.insert(k.to_ascii_lowercase(), v.clone());
    }
    req.cookies = r.cookies.clone();
    if !r.body.is_empty() {
        req.body = r.body.as_bytes().to_vec();
        if r
            .headers
            .iter()
            .any(|(_, v)| v == "application/x-www-form-urlencoded")
        {
            req.post = rf_core::http::parse_str(&r.body);
        }
    }
    let ctx = Ctx::new(app.clone(), req);
    let resp = match rf_rest::api::rest_api_loaded(&ctx) {
        Ok(Some(resp)) => resp,
        Ok(None) => panic!("not a REST request: {}", r.uri),
        Err(rf_core::RfError::Halt(resp)) => *resp,
        Err(e) => panic!("rest_api_loaded: {e:?}"),
    };
    let mut headers: Vec<String> = resp
        .headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .filter(|(k, _)| !IGNORED.contains(&k.as_str()))
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    headers.sort();
    (resp.status, headers, resp.body_str().into_owned())
}

fn compare_all(app: &Arc<App>, srv: &PhpServer, reqs: &[HttpReq], patterns: &[&str]) {
    let mut failures = Vec::new();
    for r in reqs {
        let p = php_http(srv, r);
        let rs = rust_http(app, r);
        let label = format!("{} {}", r.method, r.uri);
        let fmt = |o: &Out| normalize(&format!("{}\n{}\n\n{}", o.0, o.1.join("\n"), o.2), patterns);
        let (a, b) = (fmt(&p), fmt(&rs));
        if a != b {
            failures.push(format!("{label}: PHP and Rust differ\n{}\n--- php ---\n{}\n--- rust ---\n{}\n", diff(&a, &b), a.chars().take(3000).collect::<String>(), b.chars().take(3000).collect::<String>()));
        }
    }
    assert!(failures.is_empty(), "{} of {} requests differ:\n{}", failures.len(), reqs.len(), failures.join("\n=====\n"));
}

/// Auth cookies for `user_id` (one shared session token, valid for PHP and Rust).
fn login_cookies(app: &Arc<App>, user_id: u64) -> IndexMap<String, String> {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let exp = ctx.time() + 2 * 86400;
    let token = rf_auth::sessions::SessionTokens::get_instance(&ctx, user_id)
        .create(&ctx, exp)
        .expect("session");
    let li = rf_auth::cookies::wp_generate_auth_cookie(&ctx, user_id, exp, "logged_in", &token)
        .expect("cookie");
    let cc = rf_auth::constants::cookie_constants(&ctx);
    let mut m = IndexMap::new();
    m.insert(cc.logged_in_cookie.clone(), li);
    m
}

fn rest_nonce(app: &Arc<App>, cookies: &IndexMap<String, String>, user_id: u64) -> String {
    let mut req = Request::get("/");
    req.cookies = cookies.clone();
    let ctx = Ctx::new(app.clone(), req);
    rf_auth::authenticate::wp_set_current_user(&ctx, user_id);
    rf_auth::nonces::wp_create_nonce(&ctx, "wp_rest")
}

#[test]
fn serve_request_plain_permalinks() {
    let db = "rf_test_rf_rest_serve_plain";
    let Some(app) = boot(db, |_| {}) else { return };
    let Some(srv) = PhpServer::start(db, 0) else {
        eprintln!("skipping: cannot start php -S");
        return;
    };
    let reqs = [
        // The full index lists wave-3 namespaces too; compare the site part.
        HttpReq::new(
            "GET",
            "/?rest_route=/&_fields=name,description,url,home,gmt_offset,authentication,site_icon_url,_links",
        ),
        HttpReq::new("GET", "/?rest_route=/wp/v2&_fields=namespace,_links"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/pages&per_page=1&page=2"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&_envelope=1"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&_envelope&_embed=author"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&_embed=1&_fields=id,_links"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&_jsonp=myCb&_fields=id"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&_jsonp=bad-cb()"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&_pretty=1&_fields=id,title"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/nothing-here"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/999"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&per_page=abc"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&orderby=nope&status=draft"),
        HttpReq::new("HEAD", "/?rest_route=/wp/v2/posts"),
        HttpReq::new("OPTIONS", "/?rest_route=/wp/v2/categories")
            .header("Origin", "http://example.org"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users").header("Origin", "null"),
        HttpReq::new("POST", "/?rest_route=/wp/v2/posts/1&_method=DELETE"),
        HttpReq::new("POST", "/?rest_route=/wp/v2/posts/1")
            .header("X-HTTP-Method-Override", "DELETE"),
        HttpReq::new("POST", "/?rest_route=/wp/v2/posts").json("{\"title\":\"x\""),
        HttpReq::new("POST", "/?rest_route=/wp/v2/comments")
            .json("{\"post\":1,\"content\":\"\"}"),
        HttpReq::new("DELETE", "/?rest_route=/wp/v2/users/me"),
        HttpReq::new("GET", "/?rest_route=/batch/v1"),
        HttpReq::new("GET", "/?rest_route=/oembed/1.0/embed&url=nope"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/comments&_embed=up&_fields=id,_links,_embedded"),
        HttpReq::new("GET", "/?rest_route[]=/wp/v2/posts"),
        HttpReq::new("GET", "/?rest_route[]=/wp/v2/posts").header("Accept", "application/json"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&_fields=id&_jsonp=0"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/1&_envelope=1&_jsonp=cb.x"),
        HttpReq::new("PUT", "/?rest_route=/wp/v2/settings"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&_fields=id").header("Origin", "http://evil.example.org/<x>"),
    ];
    compare_all(&app, &srv, &reqs, &[]);
}

#[test]
fn serve_request_cookie_auth() {
    let db = "rf_test_rf_rest_serve_cookie";
    let Some(app) = boot(db, |_| {}) else { return };
    let Some(srv) = PhpServer::start(db, 1) else {
        eprintln!("skipping: cannot start php -S");
        return;
    };
    let cookies = login_cookies(&app, 1);
    let nonce = rest_nonce(&app, &cookies, 1);
    // Nonces and dates in headers/bodies are random or time dependent.
    let pats = [
        r"x-wp-nonce: [0-9a-f]{10}",
        r#""modified(_gmt)?":"[0-9T:-]+""#,
    ];
    let reqs = [
        // Cookie without nonce: treated as anonymous.
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me").cookies(&cookies),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&context=edit").cookies(&cookies),
        // Invalid nonce: 403 rest_cookie_invalid_nonce.
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me")
            .cookies(&cookies)
            .header("X-WP-Nonce", "0123456789"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me&_wpnonce=abc").cookies(&cookies),
        // Valid nonce (header and query arg): authenticated, nocache headers, nonce refresh.
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me&_fields=id,name,roles")
            .cookies(&cookies)
            .header("X-WP-Nonce", &nonce),
        HttpReq::new(
            "GET",
            &format!("/?rest_route=/wp/v2/settings&_wpnonce={nonce}"),
        )
        .cookies(&cookies),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts/1&context=edit&_fields=id,status")
            .cookies(&cookies)
            .header("X-WP-Nonce", &nonce)
            .header("Origin", "http://127.0.0.1:8081"),
        HttpReq::new("HEAD", "/?rest_route=/wp/v2/types")
            .cookies(&cookies)
            .header("X-WP-Nonce", &nonce),
        HttpReq::new("POST", "/?rest_route=/wp/v2/posts/1&_method=PUT")
            .cookies(&cookies)
            .header("X-WP-Nonce", &nonce)
            .json("{\"status\":\"bogus\"}"),
        HttpReq::new("POST", "/?rest_route=/wp/v2/posts/1")
            .cookies(&cookies)
            .header("X-WP-Nonce", &nonce)
            .header("X-HTTP-Method-Override", "PATCH")
            .form("menu_order=abc"),
    ];
    compare_all(&app, &srv, &reqs, &pats);
}

#[test]
fn serve_request_pretty_permalinks() {
    let db = "rf_test_rf_rest_serve_pretty";
    let Some(app) = boot(db, |_| {}) else { return };
    {
        let ctx = Ctx::new(app.clone(), Request::get("/"));
        rf_core::options::update_option(
            &ctx,
            "permalink_structure",
            rf_core::json!("/%postname%/"),
            None,
        )
        .unwrap();
    }
    let Some(srv) = PhpServer::start(db, 2) else {
        eprintln!("skipping: cannot start php -S");
        return;
    };
    let reqs = [
        HttpReq::new("GET", "/wp-json/?_fields=name,url,home,_links"),
        // (Single posts carry a `Link: rel=alternate` permalink, which needs rf-rewrite.)
        HttpReq::new("GET", "/wp-json/wp/v2/categories/1?_fields=id,_links"),
        HttpReq::new("GET", "/wp-json/wp/v2/categories/1/?_fields=id,name"),
        HttpReq::new("GET", "/wp-json/wp/v2/posts?per_page=1&_fields=id"),
        HttpReq::new("GET", "/wp-json/wp/v2/pages?per_page=1&page=1&_fields=id&status[]=publish"),
        HttpReq::new("GET", "/wp-json/wp/v2/types?_envelope=1&_fields=post.slug"),

        HttpReq::new("GET", "/index.php?rest_route=/wp/v2/types/post"),
        HttpReq::new("GET", "/wp-json/wp/v2/types/%70age?_fields=slug,rest_base"),
        HttpReq::new("GET", "/wp-json?_fields=name,home"),
        HttpReq::new("GET", "/wp-json/wp/v2/nope/"),
    ];
    compare_all(&app, &srv, &reqs, &[]);
}

#[test]
fn serve_request_application_passwords() {
    let db = "rf_test_rf_rest_serve_apppw";
    // Application passwords need HTTPS or a local environment.
    let Some(app) = boot(db, |b| {
        b.cfg
            .constants
            .insert("WP_ENVIRONMENT_TYPE".into(), "local".into());
    }) else {
        return;
    };
    let Some(srv) = PhpServer::start_env(db, 3, &[("WP_ENVIRONMENT_TYPE", "local")]) else {
        eprintln!("skipping: cannot start php -S");
        return;
    };
    let pw = php(
        db,
        0,
        "$r = WP_Application_Passwords::create_new_application_password( 1, array( 'name' => 'cli' ) ); echo $r[0];",
    );
    let pw = pw.trim();
    assert_eq!(pw.len(), 24, "{pw}");
    let b64 = |s: &str| {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(s)
    };
    let good = format!("Basic {}", b64(&format!("admin:{pw}")));
    let spaced = format!(
        "Basic {}",
        b64(&format!("admin:{} {} {}", &pw[..8], &pw[8..16], &pw[16..]))
    );
    let bad = format!("Basic {}", b64("admin:aaaabbbbccccddddeeeeffff"));
    let nouser = format!("Basic {}", b64(&format!("nobody:{pw}")));
    let pats = [
        r#""last_used":("[0-9T:-]+"|null)"#,
        r#""last_ip":("[0-9.]+"|null)"#,
        r#""uuid":"[0-9a-f-]{36}""#,
        r#""created":"[0-9T:-]+""#,
    ];
    let reqs = [
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me&_fields=id,name")
            .header("Authorization", &good),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me&_fields=id")
            .header("Authorization", &spaced),
        HttpReq::new(
            "GET",
            "/?rest_route=/wp/v2/users/me/application-passwords/introspect",
        )
        .header("Authorization", &good),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me/application-passwords/introspect"),
        HttpReq::new("GET", "/?rest_route=/wp/v2/users/me").header("Authorization", &bad),
        HttpReq::new("GET", "/?rest_route=/wp/v2/posts&_fields=id").header("Authorization", &nouser),
        HttpReq::new("GET", "/?rest_route=/&_fields=name").header("Authorization", "Basic !!!"),
        HttpReq::new("GET", "/?rest_route=/&_fields=authentication"),
    ];
    compare_all(&app, &srv, &reqs, &pats);
}
