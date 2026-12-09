//! Differential REST harness: the full RustFolio app (every crate + rf-rest-site, through
//! `rustfolio::dispatch`) on one scratch copy of `wp_ref`, the reference PHP WordPress
//! (`php -S` serving `reference/wp-eval`) on another copy, same admin session on both
//! (auth cookies + `X-WP-Nonce`). Tests skip when MySQL or PHP is unavailable.

#![allow(dead_code)]

use rf_core::http::{Request, Response};
use rf_core::{App, Ctx, Value};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const HOST: &str = "127.0.0.1:8081";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(&format!("{WP_EVAL}/wp-load.php")).exists()
        && Command::new("php").arg("-v").stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub struct PhpServer {
    child: Child,
    pub port: u16,
    pub db: String,
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub body: String,
    pub content_type: String,
    pub admin: bool,
    pub headers: Vec<(String, String)>,
}

impl Req {
    pub fn get(path: &str) -> Req {
        Req { method: "GET".into(), path: path.into(), body: String::new(), content_type: String::new(), admin: false, headers: Vec::new() }
    }
    pub fn admin(mut self) -> Req {
        self.admin = true;
        self
    }
    pub fn method(mut self, m: &str) -> Req {
        self.method = m.into();
        self
    }
    pub fn json(mut self, body: &str) -> Req {
        if self.method == "GET" {
            self.method = "POST".into();
        }
        self.body = body.into();
        self.content_type = "application/json".into();
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Req {
        self.headers.push((k.into(), v.into()));
        self
    }
}

#[derive(Debug, Clone)]
pub struct Res {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Res {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {:.500}", self.body))
    }
}

/// Both sides plus the shared admin session.
pub struct Env {
    pub php: PhpServer,
    pub app: Arc<App>,
    pub cookies: Vec<(String, String)>,
    pub nonce: String,
}

/// Set an option (raw `option_value`) in a database.
pub fn set_db_option(db: &str, name: &str, value: &str) {
    let c = rf_core::db::Db::connect(&rf_core::testing::test_config(db)).expect("db");
    c.query(
        "INSERT INTO wp_options (option_name, option_value, autoload) VALUES (?, ?, 'on') ON DUPLICATE KEY UPDATE option_value = VALUES(option_value)",
        rf_core::db::params(&[name.to_string(), value.to_string()]),
    )
    .expect("sql");
}

/// The app on a fresh clone with `options` set before boot (boot-time registries such as
/// the active theme's patterns see them).
pub fn rust_app_with(db: &str, options: &[(&str, &str)]) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    for (k, v) in options {
        set_db_option(db, k, v);
    }
    for c in ["DISABLE_WP_CRON", "WP_HTTP_BLOCK_EXTERNAL", "AUTOMATIC_UPDATER_DISABLED"] {
        b.cfg.constants.insert(c.into(), "true".into());
    }
    rustfolio::boot::register_all_with(&mut b, rf_rest_site::register);
    Some(b.build())
}

fn start_php(db: &str, options: &[(&str, &str)]) -> Option<PhpServer> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: MySQL or php / {WP_EVAL} not available");
        return None;
    }
    drop(rf_core::testing::test_builder(db));
    for (k, v) in options {
        set_db_option(db, k, v);
    }
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        l.local_addr().ok()?.port()
    };
    let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
    let child = Command::new("php")
        .args(["-d", &format!("auto_prepend_file={prepend}"), "-d", "display_errors=0", "-d", "log_errors=0", "-d", "memory_limit=512M", "-S"])
        .arg(format!("127.0.0.1:{port}"))
        .args(["-t", WP_EVAL])
        .env("RF_WP_DB", db)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(PhpServer { child, port, db: db.to_string() });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Start both sides on fresh clones `<name>_php` / `<name>_rs`.
pub fn env(name: &str) -> Option<Env> {
    env_with(name, &[])
}

/// [`env`] with options (raw `option_value`s) set on both clones before either side boots.
pub fn env_with(name: &str, options: &[(&str, &str)]) -> Option<Env> {
    let php = start_php(&format!("{name}_php"), options)?;
    let app = rust_app_with(&format!("{name}_rs"), options)?;
    // One session for user 1, valid on both databases (same salts, same siteurl).
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let exp = ctx.time() + 2 * 86400;
    let token = rf_auth::sessions::SessionTokens::get_instance(&ctx, 1).create(&ctx, exp).expect("session");
    let auth = rf_auth::cookies::wp_generate_auth_cookie(&ctx, 1, exp, "auth", &token).expect("cookie");
    let li = rf_auth::cookies::wp_generate_auth_cookie(&ctx, 1, exp, "logged_in", &token).expect("cookie");
    let cc = rf_auth::constants::cookie_constants(&ctx);
    let cookies = vec![(cc.auth_cookie.clone(), auth), (cc.logged_in_cookie.clone(), li)];
    let meta: Vec<String> = ctx
        .db()
        .get_col(&format!("SELECT meta_value FROM {} WHERE user_id = 1 AND meta_key = 'session_tokens'", ctx.db().usermeta()), ())
        .unwrap_or_default();
    let tokens = meta.first().cloned().unwrap_or_default();
    drop(ctx);
    {
        let pdb = rf_core::db::Db::connect(&rf_core::testing::test_config(&php.db)).expect("db");
        let um = "wp_usermeta";
        pdb.query(&format!("DELETE FROM {um} WHERE user_id = 1 AND meta_key = 'session_tokens'"), ()).expect("sql");
        pdb
            .query(&format!("INSERT INTO {um} (user_id, meta_key, meta_value) VALUES (1, 'session_tokens', ?)"), rf_core::db::params(&[tokens]))
            .expect("sql");
    }
    let mut req = Request::get("/");
    for (k, v) in &cookies {
        req.cookies.insert(k.clone(), v.clone());
    }
    let ctx = Ctx::new(app.clone(), req);
    rf_auth::authenticate::wp_set_current_user(&ctx, 1);
    let nonce = rf_auth::nonces::wp_create_nonce(&ctx, "wp_rest");
    drop(ctx);
    Some(Env { php, app, cookies, nonce })
}

fn cookie_header(jar: &[(String, String)]) -> String {
    jar.iter().map(|(k, v)| format!("{k}={}", rf_core::util::urlencode(v))).collect::<Vec<_>>().join("; ")
}

impl Env {
    pub fn php_request(&self, r: &Req) -> Res {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        let url = format!("http://127.0.0.1:{}{}", self.php.port, r.path);
        let mut hdrs: Vec<(String, String)> = vec![("Host".into(), HOST.into())];
        if r.admin {
            hdrs.push(("Cookie".into(), cookie_header(&self.cookies)));
            hdrs.push(("X-WP-Nonce".into(), self.nonce.clone()));
        }
        hdrs.extend(r.headers.iter().cloned());
        let resp = match r.method.as_str() {
            "GET" | "DELETE" | "OPTIONS" | "HEAD" if r.body.is_empty() => {
                let mut q = match r.method.as_str() {
                    "DELETE" => agent.delete(&url),
                    "OPTIONS" => agent.options(&url),
                    "HEAD" => agent.head(&url),
                    _ => agent.get(&url),
                };
                for (k, v) in &hdrs {
                    q = q.header(k.as_str(), v.as_str());
                }
                q.call()
            }
            m => {
                let mut q = match m {
                    "PUT" => agent.put(&url),
                    "PATCH" => agent.patch(&url),
                    "DELETE" => agent.delete(&url).force_send_body(),
                    _ => agent.post(&url),
                };
                for (k, v) in &hdrs {
                    q = q.header(k.as_str(), v.as_str());
                }
                if !r.content_type.is_empty() {
                    q = q.header("Content-Type", &r.content_type);
                }
                q.send(r.body.as_bytes())
            }
        };
        let mut resp = resp.expect("php request");
        let status = resp.status().as_u16();
        let headers = resp.headers().iter().map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string())).collect();
        let body = resp.body_mut().with_config().limit(256 * 1024 * 1024).read_to_vec().unwrap_or_default();
        Res { status, headers, body: String::from_utf8_lossy(&body).into_owned() }
    }

    pub fn rust_request(&self, r: &Req) -> Res {
        let mut req = Request::get(&r.path);
        req.method = r.method.clone();
        req.host = HOST.into();
        req.headers.insert("host".into(), HOST.into());
        if !r.body.is_empty() {
            req.headers.insert("content-type".into(), r.content_type.clone());
            if r.content_type == "application/x-www-form-urlencoded" {
                req.post = rf_core::http::parse_str(&r.body);
            }
            req.body = r.body.clone().into_bytes();
        }
        if r.admin {
            for (k, v) in &self.cookies {
                req.cookies.insert(k.clone(), v.clone());
            }
            req.headers.insert("cookie".into(), cookie_header(&self.cookies));
            req.headers.insert("x-wp-nonce".into(), self.nonce.clone());
        }
        for (k, v) in &r.headers {
            req.headers.insert(k.to_ascii_lowercase(), v.clone());
        }
        let resp: Response = rustfolio::dispatch::dispatch(self.app.clone(), req);
        Res { status: resp.status, body: String::from_utf8_lossy(&resp.body).into_owned(), headers: resp.headers }
    }

    pub fn both(&self, r: &Req) -> (Res, Res) {
        (self.php_request(r), self.rust_request(r))
    }

    /// Compare status, the REST headers and the JSON body; returns a description of the
    /// first difference (None when identical).
    pub fn diff(&self, r: &Req) -> Option<String> {
        let (p, x) = self.both(r);
        diff_res(r, &p, &x)
    }

    /// The first column of a query on both databases (PHP side first).
    pub fn col_both(&self, sql: &str) -> (Vec<String>, Vec<String>) {
        let col = |db: &str| {
            let c = rf_core::db::Db::connect(&rf_core::testing::test_config(db)).expect("db");
            c.get_col(sql, ()).unwrap_or_else(|e| panic!("{sql}: {e}"))
        };
        (col(&self.php.db), col(&self.php.db.replace("_php", "_rs")))
    }

    /// Set an option (raw `option_value`) on both databases.
    pub fn set_option(&self, name: &str, value: &str) {
        set_db_option(&self.php.db, name, value);
        set_db_option(&self.php.db.replace("_php", "_rs"), name, value);
    }
}

/// Volatile values: nonces and ISO / MySQL timestamps are normalized; IDs of freshly
/// inserted rows are not (both sides start from identical clones).
pub fn normalize(s: &str) -> String {
    // Nonces and time-dependent values (timestamps of rows written during the test run).
    let rules: &[(&str, &str)] = &[
        (r#"("[a-zA-Z_]*[nN]once"\s*:\s*")[0-9a-f]{10}"#, "${1}NONCE"),
        (r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d", "DATETIME"),
        (r"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d", "DATETIME"),
    ];
    let mut s = s.to_string();
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

pub fn diff_res(r: &Req, p: &Res, x: &Res) -> Option<String> {
    let what = format!("{} {}{}", r.method, r.path, if r.admin { " (admin)" } else { "" });
    if p.status != x.status {
        return Some(format!("{what}: status php {} rust {}\nphp: {:.600}\nrust: {:.600}", p.status, x.status, p.body, x.body));
    }
    for h in ["x-wp-total", "x-wp-totalpages", "allow", "link", "content-type", "content-disposition"] {
        if p.header(h) != x.header(h) {
            return Some(format!("{what}: header {h}: php {:?} rust {:?}", p.header(h), x.header(h)));
        }
    }
    let ct = p.header("content-type").unwrap_or("");
    if ct.contains("json") {
        let pv: Result<Value, _> = serde_json::from_str(&p.body);
        let xv: Result<Value, _> = serde_json::from_str(&x.body);
        match (pv, xv) {
            (Ok(pv), Ok(xv)) => {
                let a = normalize(&serde_json::to_string_pretty(&pv).unwrap());
                let b = normalize(&serde_json::to_string_pretty(&xv).unwrap());
                if a != b {
                    return Some(format!("{what}: JSON differs\n{}", first_line_diff(&a, &b)));
                }
                // Byte-level (escaping, key order are covered by the pretty form; this
                // catches slash/unicode escaping).
                if normalize(&p.body) != normalize(&x.body) {
                    return Some(format!("{what}: raw JSON bytes differ\n{}", first_char_diff(&normalize(&p.body), &normalize(&x.body))));
                }
            }
            _ => {
                if p.body != x.body {
                    return Some(format!("{what}: body differs\n{}", first_char_diff(&p.body, &x.body)));
                }
            }
        }
    } else if normalize(&p.body) != normalize(&x.body) {
        return Some(format!("{what}: body differs\n{}", first_char_diff(&p.body, &x.body)));
    }
    None
}

pub fn first_line_diff(a: &str, b: &str) -> String {
    let al: Vec<&str> = a.lines().collect();
    let bl: Vec<&str> = b.lines().collect();
    let n = al.iter().zip(bl.iter()).take_while(|(x, y)| x == y).count();
    let lo = n.saturating_sub(6);
    format!(
        "at line {} (php {} lines, rust {} lines)\n--- php\n{}\n--- rust\n{}",
        n + 1,
        al.len(),
        bl.len(),
        al[lo..(n + 4).min(al.len())].join("\n"),
        bl[lo..(n + 4).min(bl.len())].join("\n")
    )
}

pub fn first_char_diff(a: &str, b: &str) -> String {
    let n = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let lo = n.saturating_sub(120);
    let sa = String::from_utf8_lossy(&a.as_bytes()[lo..(n + 200).min(a.len())]).into_owned();
    let sb = String::from_utf8_lossy(&b.as_bytes()[lo..(n + 200).min(b.len())]).into_owned();
    format!("at byte {n} (php {} bytes, rust {} bytes)\n--- php\n{sa}\n--- rust\n{sb}", a.len(), b.len())
}

/// Assert that every request gives identical responses; reports all differences.
#[track_caller]
pub fn assert_all_same(env: &Env, reqs: &[Req]) {
    let mut fails = Vec::new();
    for r in reqs {
        if let Some(d) = env.diff(r) {
            fails.push(d);
        }
    }
    if !fails.is_empty() {
        panic!("{} of {} requests differ:\n\n{}", fails.len(), reqs.len(), fails.join("\n\n"));
    }
}
