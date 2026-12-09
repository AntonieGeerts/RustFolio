//! Shared harness for the rf-login differential tests.
//!
//! * The Rust side runs on a scratch clone of `wp_ref` (`rf_core::testing::test_builder`)
//!   with the wave-1 crates registered and the integrator wiring this crate relies on.
//! * The PHP side is the reference WordPress (`/var/www/wprust/reference/wp-eval`) served by
//!   `php -S` on a free port against *its own* scratch clone of `wp_ref`
//!   (`RF_WP_DB=<db>`), with `tests/php/prepend.php` (no cron spawning, no external HTTP).
//!   Neither `wp_ref` nor `wp_eval` is ever written.
//!
//! Tests skip (with a message) when MySQL or PHP is unavailable.
#![allow(dead_code)]

use rf_core::http::{Request, Response, parse_str};
use rf_core::{App, AppBuilder, Ctx, Value, json};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(&format!("{WP_EVAL}/wp-load.php")).exists()
        && Command::new("php").arg("-v").stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Clone `wp_ref` into `db` (drops it first).
pub fn clone_db(db: &str) -> AppBuilder {
    rf_core::testing::test_builder(db)
}

/// Run SQL on a scratch database.
pub fn sql(db: &str, q: &str) {
    let cfg = rf_core::testing::test_config(db);
    let conn = rf_core::db::Db::connect(&cfg).expect("db");
    conn.query(q, ()).expect("sql");
}

/// Query one value from a scratch database.
pub fn sql_var(db: &str, q: &str) -> Option<String> {
    let cfg = rf_core::testing::test_config(db);
    let conn = rf_core::db::Db::connect(&cfg).expect("db");
    conn.get_var(q, ()).expect("sql")
}

/// A `php -S` server for the reference install bound to a scratch database.
pub struct PhpServer {
    child: Child,
    pub port: u16,
    pub db: String,
}

impl PhpServer {
    /// Clone `wp_ref` into `db` and serve it.
    pub fn start(db: &str) -> Option<PhpServer> {
        Self::start_env(db, &[])
    }

    /// [`PhpServer::start`] with extra environment variables for the server process
    /// (`RF_LANG_DIR` → `WP_LANG_DIR`, see `tests/php/prepend.php`).
    pub fn start_env(db: &str, envs: &[(&str, &str)]) -> Option<PhpServer> {
        if !php_available() {
            eprintln!("skipping PHP comparison: php or {WP_EVAL} missing");
            return None;
        }
        drop(clone_db(db));
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
            l.local_addr().ok()?.port()
        };
        let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
        let child = Command::new("php")
            .args(["-d", &format!("auto_prepend_file={prepend}"), "-d", "display_errors=0", "-d", "log_errors=0", "-S"])
            .arg(format!("127.0.0.1:{port}"))
            .args(["-t", WP_EVAL])
            .env("RF_WP_DB", db)
            .envs(envs.iter().copied())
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

    /// Send a request; no redirects are followed.
    pub fn request(&self, method: &str, path: &str, form: &[(&str, &str)], cookies: &[(String, String)]) -> HttpResult {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build().into();
        let url = format!("http://127.0.0.1:{}{}", self.port, path);
        let cookie = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let resp = if method == "POST" {
            let mut r = agent.post(&url).header("Host", "127.0.0.1:8081");
            if !cookie.is_empty() {
                r = r.header("Cookie", &cookie);
            }
            r.send_form(form.iter().copied())
        } else {
            let mut r = agent.get(&url).header("Host", "127.0.0.1:8081");
            if !cookie.is_empty() {
                r = r.header("Cookie", &cookie);
            }
            r.call()
        };
        let mut resp = resp.expect("php request");
        let status = resp.status().as_u16();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        HttpResult { status, headers, body }
    }
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A response from either side.
#[derive(Debug, Clone)]
pub struct HttpResult {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResult {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn headers_named(&self, name: &str) -> Vec<&str> {
        self.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
    }
    /// `(name, value)` of every `Set-Cookie`.
    pub fn cookies(&self) -> Vec<(String, String)> {
        self.headers_named("set-cookie")
            .iter()
            .filter_map(|c| {
                let first = c.split(';').next()?;
                let (k, v) = first.split_once('=')?;
                Some((k.trim().to_string(), v.trim().to_string()))
            })
            .collect()
    }
}

/// The Rust app: wave-1 crates + rf-login + the integrator wiring rf-login relies on.
pub fn build_app(db: &str, extra: impl FnOnce(&mut AppBuilder)) -> Arc<App> {
    build_app_pre(db, |_| {}, extra)
}

/// [`build_app`] with `pre` run before any crate registers (e.g. config constants such as
/// `WP_LANG_DIR` that are read at boot).
pub fn build_app_pre(db: &str, pre: impl FnOnce(&mut AppBuilder), extra: impl FnOnce(&mut AppBuilder)) -> Arc<App> {
    let mut b = clone_db(db);
    pre(&mut b);
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_html::register(&mut b);
    rf_models::register(&mut b);
    rf_auth::register(&mut b);
    rf_assets::register(&mut b);
    rf_login::register(&mut b);
    {
        let p = rf_assets::env::providers_mut(&mut b);
        p.create_nonce = Some(Arc::new(rf_auth::wp_create_nonce));
        p.locale = Some(Arc::new(rf_l10n::get_locale));
        p.user_locale = Some(Arc::new(|ctx| rf_l10n::get_user_locale(ctx, 0)));
        p.determine_locale = Some(Arc::new(rf_l10n::determine_locale));
    }
    {
        let bp = b.registry::<rf_core::bloginfo::BloginfoProviders>();
        bp.determine_locale = Some(Arc::new(rf_l10n::determine_locale));
        bp.is_rtl = Some(Arc::new(rf_l10n::is_rtl));
    }
    b.registry::<rf_auth::UserUpdater>().set(|ctx, m| rf_models::users::wp_update_user(ctx, &Value::Object(m.clone())));
    let arg = |a: &[Value], i: usize| a.get(i).map(rf_core::php::to_php_string).unwrap_or_default();
    b.hooks.add_filter("rf_wp_hash_password", "wp_hash_password", 10, move |ctx, _v, a| {
        Value::String(rf_auth::wp_hash_password(ctx, &arg(a, 0)))
    });
    b.hooks.add_filter("rf_verify_unfiltered_html_comment_nonce", "wp_verify_nonce", 10, move |ctx, _v, a| {
        json!(rf_auth::wp_verify_nonce(ctx, &arg(a, 0), &arg(a, 1)).is_some())
    });
    b.hooks.add_filter("rf_is_rtl", "is_rtl", 10, |ctx, _v, _| json!(rf_l10n::is_rtl(ctx)));
    // Undeliverable test mail never goes to the real web root's wp-content/.
    let log = std::env::temp_dir().join(format!("rf-login-test-mail-{db}.log"));
    b.cfg.constants.insert("RUSTFOLIO_MAIL_LOG".into(), log.to_string_lossy().into_owned());
    extra(&mut b);
    b.build()
}

/// Build a request like the HTTP server does.
pub fn make_request(method: &str, path_and_query: &str, form: &[(&str, &str)], cookies: &[(String, String)]) -> Request {
    let mut req = Request::get(path_and_query);
    req.method = method.to_string();
    req.host = "127.0.0.1:8081".into();
    req.headers.insert("host".into(), "127.0.0.1:8081".into());
    if method == "POST" {
        let body = form
            .iter()
            .map(|(k, v)| format!("{}={}", rf_core::util::urlencode(k), rf_core::util::urlencode(v)))
            .collect::<Vec<_>>()
            .join("&");
        req.post = parse_str(&body);
        req.body = body.into_bytes();
        req.headers.insert("content-type".into(), "application/x-www-form-urlencoded".into());
    }
    for (k, v) in cookies {
        req.cookies.insert(k.clone(), rf_core::util::urldecode(v));
    }
    if !cookies.is_empty() {
        req.headers.insert(
            "cookie".into(),
            cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "),
        );
    }
    req
}

/// Run one entry script through a bootstrap equivalent to the server's (`wp-settings.php`
/// actions), then the route handler; returns the final response and the context.
pub fn run(app: &Arc<App>, method: &str, path_and_query: &str, form: &[(&str, &str)], cookies: &[(String, String)]) -> HttpResult {
    let req = make_request(method, path_and_query, form, cookies);
    // `wp-trackback.php/1`: PATH_INFO after the script.
    let path = req.path.trim_start_matches('/');
    let script = match path.find(".php") {
        Some(i) => path[..i + 4].to_string(),
        None => path.to_string(),
    };
    let ctx = Ctx::new(app.clone(), req);
    let resp = run_ctx(&ctx, &script);
    to_result(resp)
}

/// [`run`] with an explicit handler (e.g. the robots.txt response of the front controller).
pub fn run_with(
    app: &Arc<App>,
    method: &str,
    path_and_query: &str,
    form: &[(&str, &str)],
    cookies: &[(String, String)],
    handler: fn(&Ctx) -> rf_core::RfResult<Response>,
) -> HttpResult {
    let req = make_request(method, path_and_query, form, cookies);
    let ctx = Ctx::new(app.clone(), req);
    to_result(run_ctx_with(&ctx, "index.php", Some(handler)))
}

pub fn run_ctx(ctx: &Ctx, script: &str) -> Response {
    run_ctx_with(ctx, script, None)
}

pub fn run_ctx_with(ctx: &Ctx, script: &str, handler: Option<fn(&Ctx) -> rf_core::RfResult<Response>>) -> Response {
    {
        let mut env = ctx.env_mut();
        env.pagenow = script.rsplit('/').next().unwrap_or("index.php").to_string();
        env.doing_cron = script == "wp-cron.php";
        env.installing = script == "wp-activate.php";
    }
    let env = ctx.env().clone();
    rf_l10n::set_request_env(
        ctx,
        rf_l10n::RequestEnv {
            is_admin: Some(false),
            is_network_admin: Some(false),
            installing: Some(env.installing),
            pagenow: Some(env.pagenow.clone()),
            text_direction: None,
            local_package: None,
        },
    );
    rf_auth::request::update_request_flags(ctx, |f| {
        f.doing_ajax = Some(false);
        f.rest_request = Some(false);
        f.xmlrpc_request = Some(false);
        f.is_admin = Some(false);
        f.is_blog_admin = Some(false);
    });
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_admin = Some(false);
        f.is_network_admin = Some(false);
        f.is_rest = Some(false);
        f.installing = Some(env.installing);
        f.pagenow = Some(env.pagenow.clone());
    });
    let boot = || -> rf_core::RfResult<()> {
        for tag in ["muplugins_loaded", "plugins_loaded", "sanitize_comment_cookies", "setup_theme", "after_setup_theme"] {
            rf_core::hooks::do_action(ctx, tag, &[]);
            ctx.check_exit()?;
        }
        ctx.current_user_id();
        if rf_core::hooks::did_action(ctx, "set_current_user") == 0 {
            rf_core::hooks::do_action(ctx, "set_current_user", &[]);
        }
        for tag in ["init", "wp_loaded"] {
            rf_core::hooks::do_action(ctx, tag, &[]);
            ctx.check_exit()?;
        }
        Ok(())
    };
    let result = match boot() {
        Ok(()) => match handler {
            Some(h) => h(ctx),
            None => {
                let h = ctx.reg::<rf_core::routes::Routes>().and_then(|r| r.get(script).cloned()).expect("route");
                h(ctx)
            }
        },
        Err(e) => Err(e),
    };
    match rf_login::util::respond(ctx, result) {
        Ok(r) => r,
        Err(e) => panic!("handler error: {e}"),
    }
}

pub fn to_result(r: Response) -> HttpResult {
    HttpResult { status: r.status, body: String::from_utf8_lossy(&r.body).into_owned(), headers: r.headers }
}

/// Replace volatile values: nonces, the test cookie expiry, generated passwords,
/// timestamps and the PHP server's port.
pub fn normalize(s: &str) -> String {
    let mut s = s.to_string();
    let rules: &[(&str, &str)] = &[
        (r#"(name="_wpnonce" value=")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(name="[a-z_]*nonce" value=")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(remind_me_later=)[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(_wpnonce=)[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(_wpnonce&#038;=|_wpnonce%3D)[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(data-pw=")[^"]*"#, "${1}PW"),
        (r#"(id="pass1"[^>]*value=")[^"]*"#, "${1}PW"),
        (r#"(name="rp_key" value=")[^"]*"#, "${1}KEY"),
        (r#"("nonce":")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(nonce\\*"\s*:\s*\\*")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"\d{2}:\d{2}:\d{2} GMT"#, "TIME GMT"),
        (r#"(expires=)[^;]+"#, "${1}EXPIRES"),
        (r#"(Max-Age=)\d+"#, "${1}AGE"),
        (r#"(wp-postpass_[0-9a-f]+=)%24P%24B[./0-9A-Za-z%]+"#, "${1}HASH"),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

/// Print a unified-ish diff of the first difference and panic.
pub fn assert_same(what: &str, php: &str, rust: &str) {
    let a = normalize(php);
    let b = normalize(rust);
    if a == b {
        return;
    }
    if let Ok(dir) = std::env::var("RF_LOGIN_DUMP") {
        let slug: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let _ = std::fs::write(format!("{dir}/{slug}.php.html"), &a);
        let _ = std::fs::write(format!("{dir}/{slug}.rust.html"), &b);
    }
    let al: Vec<&str> = a.lines().collect();
    let bl: Vec<&str> = b.lines().collect();
    let n = al.iter().zip(bl.iter()).take_while(|(x, y)| x == y).count();
    let lo = n.saturating_sub(3);
    panic!(
        "{what}: outputs differ at line {} (php {} lines, rust {} lines)\n--- php\n{}\n--- rust\n{}\n",
        n + 1,
        al.len(),
        bl.len(),
        al[lo..(n + 4).min(al.len())].join("\n"),
        bl[lo..(n + 4).min(bl.len())].join("\n"),
    );
}

/// Merge `Set-Cookie`s of a response into a cookie jar (deletions remove the cookie).
pub fn update_jar(jar: &mut Vec<(String, String)>, r: &HttpResult) {
    for c in r.headers_named("set-cookie") {
        let first = c.split(';').next().unwrap_or("");
        let Some((k, v)) = first.split_once('=') else { continue };
        let k = k.trim().to_string();
        let deleted = v.trim() == "deleted" || v.trim().is_empty() || c.to_lowercase().contains("max-age=0");
        jar.retain(|(n, _)| *n != k);
        if !deleted {
            jar.push((k, v.trim().to_string()));
        }
    }
}

/// Run PHP code inside the reference WordPress bound to scratch database `db` (like the
/// `wp-php` oracle, but with the test prepend so no cron is spawned). Returns stdout.
pub fn wp_php(db: &str, code: &str) -> String {
    wp_php_env(db, code, &[])
}

/// [`wp_php`] with extra environment variables (e.g. `RF_LANG_DIR`).
pub fn wp_php_env(db: &str, code: &str, envs: &[(&str, &str)]) -> String {
    let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
    let prog = format!(
        "require \"{prepend}\"; $_SERVER[\"HTTP_HOST\"]=\"127.0.0.1:8081\"; $_SERVER[\"REQUEST_URI\"]=\"/\"; $_SERVER[\"SERVER_NAME\"]=\"127.0.0.1\"; $_SERVER[\"REMOTE_ADDR\"]=\"127.0.0.1\";\
         define(\"WP_USE_THEMES\", false); require \"{WP_EVAL}/wp-load.php\"; eval($argv[1]);"
    );
    let out = Command::new("php")
        // `auto_prepend_file` does not apply to `php -r`: the prepend is required explicitly
        // (otherwise `_wp_cron()` would spawn a loopback request to the reference host).
        .args(["-d", "display_errors=stderr", "-r", &prog, "--", code])
        .env("RF_WP_DB", db)
        .envs(envs.iter().copied())
        .output()
        .expect("php");
    if !out.status.success() {
        panic!("wp_php failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A Ctx on the app for direct function calls (after `init`).
pub fn cli_ctx(app: &Arc<App>) -> Ctx {
    let ctx = Ctx::new(app.clone(), make_request("GET", "/", &[], &[]));
    rf_core::hooks::do_action(&ctx, "init", &[]);
    ctx
}

/// Cookie header strings with their values blanked (attributes kept), sorted.
pub fn cookie_shapes(r: &HttpResult) -> Vec<String> {
    let mut v: Vec<String> = r
        .headers_named("set-cookie")
        .iter()
        .map(|c| {
            let c = normalize(c);
            match c.split_once('=') {
                Some((name, rest)) => {
                    let attrs = rest.split_once(';').map(|(_, a)| a).unwrap_or("");
                    format!("{name}=VALUE;{attrs}")
                }
                None => c,
            }
        })
        .collect();
    v.sort();
    v
}
