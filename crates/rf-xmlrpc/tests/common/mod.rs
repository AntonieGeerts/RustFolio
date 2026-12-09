//! Differential test harness: boot the RustFolio app (wave-1 crates + rf-xmlrpc + the
//! integrator glue, included from `crates/rustfolio/src` by path) on a scratch copy of
//! `wp_ref`, and a PHP built-in server running the reference WordPress
//! (`/var/www/wprust/reference/wp-eval`) on the same database (`RF_WP_DB`). Each request is
//! sent to both and the responses are compared byte for byte.

#![allow(dead_code)]

use rf_core::{App, AppBuilder, Ctx, Request};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const PHP_PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
/// The shared evaluation instance (database `wp_eval`): read-only / create-then-delete use.
pub const LIVE: &str = "http://127.0.0.1:8082";

static NEXT_PORT: AtomicU16 = AtomicU16::new(8240);

pub fn db_available() -> bool {
    TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_EVAL).join("wp-load.php").exists()
        && Command::new("php")
            .arg("-v")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

pub fn live_available() -> bool {
    TcpStream::connect_timeout(
        &"127.0.0.1:8082".parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok()
}

/// The full application: `rustfolio::boot::register_all` (every crate + glue).
pub fn register_all(b: &mut AppBuilder) {
    rustfolio::boot::register_all(b);
}

/// A PHP built-in server on its own port serving the reference WordPress on `db`.
pub struct PhpServer {
    child: Child,
    pub base: String,
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl PhpServer {
    pub fn start(db: &str) -> Option<PhpServer> {
        Self::start_with(db, PHP_PREPEND)
    }

    /// [`PhpServer::start`] with another `auto_prepend_file`.
    pub fn start_with(db: &str, prepend: &str) -> Option<PhpServer> {
        if !php_available() {
            eprintln!("SKIP: php / reference WordPress not available");
            return None;
        }
        for _ in 0..20 {
            let port = NEXT_PORT.fetch_add(1, Ordering::SeqCst);
            if TcpStream::connect_timeout(
                &format!("127.0.0.1:{port}").parse().unwrap(),
                Duration::from_millis(100),
            )
            .is_ok()
            {
                continue; // taken
            }
            let child = Command::new("php")
                .arg("-d")
                .arg(format!("auto_prepend_file={prepend}"))
                .arg("-S")
                .arg(format!("127.0.0.1:{port}"))
                .arg("-t")
                .arg(WP_EVAL)
                .env("RF_WP_DB", db)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let srv = PhpServer {
                child,
                base: format!("http://127.0.0.1:{port}"),
            };
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(5) {
                if TcpStream::connect_timeout(
                    &format!("127.0.0.1:{port}").parse().unwrap(),
                    Duration::from_millis(100),
                )
                .is_ok()
                {
                    return Some(srv);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        None
    }
}

/// One side's response.
#[derive(Debug, Clone, PartialEq)]
pub struct Out {
    pub status: u16,
    pub content_type: String,
    pub allow: Option<String>,
    /// `Cache-Control` (set by `nocache_headers()` in die handlers).
    pub cache_control: Option<String>,
    pub body: String,
}

/// The app on a fresh copy `db` of `wp_ref` (+ `WP_HTTP_BLOCK_EXTERNAL` like the PHP
/// prepend); `None` (skip) without the dev database.
pub fn app(db: &str) -> Option<Arc<App>> {
    app_with(db, |_| {})
}

/// [`app`] with extra registrations.
pub fn app_with(db: &str, extra: impl FnOnce(&mut AppBuilder)) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    b.cfg
        .constants
        .insert("WP_HTTP_BLOCK_EXTERNAL".into(), "1".into());
    b.cfg.constants.insert("DISABLE_WP_CRON".into(), "1".into());
    register_all(&mut b);
    extra(&mut b);
    Some(b.build())
}

/// The app on an existing database `db` (no fresh copy).
pub fn app_on(db: &str) -> Option<Arc<App>> {
    if !db_available() {
        return None;
    }
    let mut cfg = rf_core::testing::test_config(db);
    cfg.constants
        .insert("WP_HTTP_BLOCK_EXTERNAL".into(), "1".into());
    cfg.constants.insert("DISABLE_WP_CRON".into(), "1".into());
    let conn = rf_core::db::Db::connect(&cfg).ok()?;
    let mut b = AppBuilder::new(cfg, Some(conn));
    register_all(&mut b);
    Some(b.build())
}

/// A fresh copy `db` of `wp_ref` without an app (for the PHP side).
pub fn app_copy(db: &str) -> Option<()> {
    if !db_available() {
        return None;
    }
    drop(rf_core::testing::test_builder(db));
    Some(())
}

/// Run a request through RustFolio (bootstrap + route + response assembly).
pub fn rust(app: &Arc<App>, method: &str, query: &str, body: &str) -> Out {
    let path = if query.is_empty() {
        "/xmlrpc.php".to_string()
    } else {
        format!("/xmlrpc.php?{query}")
    };
    let mut req = Request::get(&path);
    req.host = "127.0.0.1:8081".into();
    req.headers.insert("host".into(), "127.0.0.1:8081".into());
    req.headers
        .insert("user-agent".into(), "RustFolioTest".into());
    req.method = method.into();
    req.remote_addr = "127.0.0.1".into();
    if method == "POST" {
        req.body = body.as_bytes().to_vec();
        req.headers.insert("content-type".into(), "text/xml".into());
    }
    let ctx = Ctx::new(app.clone(), req);
    let result = crate::dispatch::handle(&ctx);
    let resp = crate::dispatch::respond(&ctx, result);
    Out {
        status: resp.status,
        content_type: resp.header("content-type").unwrap_or("").to_string(),
        allow: resp.header("allow").map(str::to_string),
        cache_control: resp.header("cache-control").map(str::to_string),
        body: resp.body_str().into_owned(),
    }
}

/// Send a request to a PHP server (`base` = `http://host:port`).
pub fn php(base: &str, method: &str, query: &str, body: &str) -> Out {
    let url = if query.is_empty() {
        format!("{base}/xmlrpc.php")
    } else {
        format!("{base}/xmlrpc.php?{query}")
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut resp = match method {
        "POST" => agent
            .post(&url)
            .header("Content-Type", "text/xml")
            .header("User-Agent", "RustFolioTest")
            .send(body),
        "PUT" => agent
            .put(&url)
            .header("User-Agent", "RustFolioTest")
            .send(body),
        _ => agent.get(&url).header("User-Agent", "RustFolioTest").call(),
    }
    .unwrap_or_else(|e| panic!("php request {url}: {e}"));
    let h = |n: &str| {
        resp.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let content_type = h("content-type").unwrap_or_default();
    let allow = h("allow");
    let cache_control = h("cache-control");
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap_or_default();
    Out {
        status,
        content_type,
        allow,
        cache_control,
        body,
    }
}

/// Build a `<methodCall>` document; `params` are `<value>` inner XML snippets.
pub fn call(method: &str, params: &[String]) -> String {
    let mut x =
        format!("<?xml version=\"1.0\"?>\n<methodCall><methodName>{method}</methodName><params>");
    for p in params {
        x.push_str(&format!("<param><value>{p}</value></param>"));
    }
    x.push_str("</params></methodCall>");
    x
}

pub fn s(v: &str) -> String {
    format!(
        "<string>{}</string>",
        v.replace('&', "&amp;").replace('<', "&lt;")
    )
}
pub fn i(v: i64) -> String {
    format!("<int>{v}</int>")
}
pub fn b(v: bool) -> String {
    format!("<boolean>{}</boolean>", u8::from(v))
}
pub fn st(members: &[(&str, String)]) -> String {
    let mut x = String::from("<struct>");
    for (k, v) in members {
        x.push_str(&format!(
            "<member><name>{k}</name><value>{v}</value></member>"
        ));
    }
    x.push_str("</struct>");
    x
}
pub fn arr(items: &[String]) -> String {
    let mut x = String::from("<array><data>");
    for v in items {
        x.push_str(&format!("<value>{v}</value>"));
    }
    x.push_str("</data></array>");
    x
}

/// Assert equality, printing the first differing lines.
#[track_caller]
pub fn assert_same(what: &str, rust: &Out, php: &Out) {
    if rust == php {
        return;
    }
    let mut diff = String::new();
    if rust.status != php.status
        || rust.content_type != php.content_type
        || rust.allow != php.allow
        || rust.cache_control != php.cache_control
    {
        diff.push_str(&format!(
            "status/headers: rust {} {:?} {:?} {:?} / php {} {:?} {:?} {:?}\n",
            rust.status,
            rust.content_type,
            rust.allow,
            rust.cache_control,
            php.status,
            php.content_type,
            php.allow,
            php.cache_control
        ));
    }
    let r: Vec<&str> = rust.body.split('\n').collect();
    let p: Vec<&str> = php.body.split('\n').collect();
    let mut n = 0;
    for i in 0..r.len().max(p.len()) {
        let (a, b) = (r.get(i).copied(), p.get(i).copied());
        if a != b {
            diff.push_str(&format!(
                "line {}:\n  rust: {:?}\n  php:  {:?}\n",
                i + 1,
                a,
                b
            ));
            n += 1;
            if n > 12 {
                break;
            }
        }
    }
    let dir = std::env::temp_dir().join("rf-xmlrpc-diff");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{what}.rust.xml")), &rust.body);
    let _ = std::fs::write(dir.join(format!("{what}.php.xml")), &php.body);
    panic!(
        "{what}: Rust and PHP differ (full output in {})\n{diff}",
        dir.display()
    );
}

/// Normalize the request-time dependent parts of a response.
pub fn normalize(mut o: Out, rules: &[(&str, &str)]) -> Out {
    for (re, rep) in rules {
        o.body = regex::Regex::new(re)
            .unwrap()
            .replace_all(&o.body, *rep)
            .into_owned();
    }
    o
}

/// Compare the content tables of two databases (request-time dates/timestamps, password
/// hashes, cron and transients normalized).
pub fn assert_same_db(a: &str, b: &str) {
    let dump = |db: &str| -> Vec<String> {
        let d = rf_core::db::Db::connect(&rf_core::testing::test_config(db)).unwrap();
        let date = regex::Regex::new(r"20\d\d-\d\d-\d\d \d\d:\d\d:\d\d").unwrap();
        let stamp = regex::Regex::new(r"\b1[6-9]\d{8}\b").unwrap();
        let mut out = Vec::new();
        for (table, order, skip) in [
            ("wp_posts", "ID", ""),
            ("wp_postmeta", "meta_id", ""),
            ("wp_terms", "term_id", ""),
            ("wp_term_taxonomy", "term_taxonomy_id", ""),
            ("wp_term_relationships", "object_id, term_taxonomy_id", ""),
            ("wp_termmeta", "meta_id", ""),
            ("wp_comments", "comment_ID", ""),
            ("wp_commentmeta", "meta_id", ""),
            ("wp_users", "ID", ""),
            ("wp_usermeta", "umeta_id", "meta_key IN ('session_tokens')"),
            (
                "wp_options",
                "option_name",
                // `fresh_site` (`_delete_option_fresh_site` on `publish_post`) and the
                // calendar block's flag are hooked by crates other than rf-xmlrpc (not
                // wired in this test app).
                "option_name LIKE '%transient%' OR option_name IN ('fresh_site', 'wp_calendar_block_has_published_posts')",
            ),
        ] {
            let wh = if skip.is_empty() {
                String::new()
            } else {
                format!(" WHERE NOT ({skip})")
            };
            for row in d
                .get_results(&format!("SELECT * FROM {table}{wh} ORDER BY {order}"), ())
                .unwrap()
            {
                let mut v = row.to_value();
                if let Some(o) = v.as_object_mut() {
                    o.remove("user_pass");
                    o.remove("option_id");
                    // WP-Cron: events scheduled with `time()` in different requests land in
                    // the same second in PHP but not always in a (slower, debug) Rust
                    // build: compare the sorted events, not the timestamp grouping.
                    if o.get("option_name").and_then(|n| n.as_str()) == Some("cron") {
                        let raw = o.get("option_value").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let mut events: Vec<String> = Vec::new();
                        if let Some(serde_json::Value::Object(m)) = rf_core::php::unserialize(&raw) {
                            for (k, hooks) in m {
                                if k == "version" {
                                    events.push(format!("version={hooks}"));
                                    continue;
                                }
                                if let serde_json::Value::Object(h) = hooks {
                                    for (hook, ev) in h {
                                        events.push(format!("{hook}:{ev}"));
                                    }
                                }
                            }
                        }
                        events.sort();
                        o.insert("option_value".into(), serde_json::json!(events));
                    }
                }
                let mut line = format!("{table}: {v}");
                // Dates of the request (the fixture uses fixed past dates).
                line = date
                    .replace_all(&line, |c: &regex::Captures| {
                        if c[0].starts_with("2026") || c[0].starts_with("2027") {
                            "NOW".to_string()
                        } else {
                            c[0].to_string()
                        }
                    })
                    .into_owned();
                line = stamp.replace_all(&line, "STAMP").into_owned();
                // rf-models' get_permalink() fallback (guid of revisions), see the crate docs.
                line = line.replace("?post_type=revision&p=", "?p=");
                out.push(line);
            }
        }
        out
    };
    let (ra, rb) = (dump(a), dump(b));
    let mut diffs = Vec::new();
    for i in 0..ra.len().max(rb.len()) {
        if ra.get(i) != rb.get(i) {
            diffs.push(format!("rust: {:?}\nphp:  {:?}", ra.get(i), rb.get(i)));
        }
    }
    assert!(diffs.is_empty(), "{} DB differences:\n{}", diffs.len(), diffs[..diffs.len().min(30)].join("\n"));
}

