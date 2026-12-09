//! End-to-end differential tests: whole HTTP requests through `rustfolio::dispatch` (the
//! server's routing, bootstrap, front controller, REST, login, admin and XML-RPC wiring)
//! compared with the reference WordPress served by `php -S` (`reference/wp-eval`).
//!
//! Each side runs on its own scratch clone of `wp_ref` (`rf_core::testing::test_builder`);
//! neither `wp_ref` nor `wp_eval` is written. Requests carry `Host: 127.0.0.1:8081` (the
//! clones' `home`). Tests skip when MySQL or PHP is unavailable.

mod common;

use rf_core::http::{Request, Response, parse_str};
use rf_core::{App, Value};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
const HOST: &str = "127.0.0.1:8081";

fn php_server_available() -> bool {
    std::path::Path::new(&format!("{WP_EVAL}/wp-load.php")).exists()
        && Command::new("php").arg("-v").stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

struct PhpServer {
    child: Child,
    port: u16,
}

impl PhpServer {
    fn start(db: &str) -> Option<PhpServer> {
        if !common::db_available() || !php_server_available() {
            eprintln!("SKIP: MySQL or php / {WP_EVAL} not available");
            return None;
        }
        drop(rf_core::testing::test_builder(db));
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
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(PhpServer { child, port });
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    fn request(&self, r: &Req) -> Res {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build().into();
        let url = format!("http://127.0.0.1:{}{}", self.port, r.path);
        let cookie = cookie_header(&r.cookies);
        let resp = if r.method == "POST" {
            let mut q = agent.post(&url).header("Host", HOST).header("Content-Type", &r.content_type);
            if !cookie.is_empty() {
                q = q.header("Cookie", &cookie);
            }
            for (k, v) in &r.headers {
                q = q.header(k.as_str(), v.as_str());
            }
            q.send(r.body.as_bytes())
        } else {
            let mut q = agent.get(&url).header("Host", HOST);
            if !cookie.is_empty() {
                q = q.header("Cookie", &cookie);
            }
            for (k, v) in &r.headers {
                q = q.header(k.as_str(), v.as_str());
            }
            q.call()
        };
        let mut resp = resp.expect("php request");
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = resp.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string().unwrap_or_default();
        Res { status, headers, body }
    }
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Req {
    method: &'static str,
    path: String,
    body: String,
    content_type: String,
    cookies: Vec<(String, String)>,
    headers: Vec<(String, String)>,
}

impl Req {
    fn get(path: &str) -> Req {
        Req { method: "GET", path: path.into(), body: String::new(), content_type: String::new(), cookies: Vec::new(), headers: Vec::new() }
    }
    fn form(path: &str, form: &[(&str, &str)]) -> Req {
        let body = form
            .iter()
            .map(|(k, v)| format!("{}={}", rf_core::util::urlencode(k), rf_core::util::urlencode(v)))
            .collect::<Vec<_>>()
            .join("&");
        Req {
            method: "POST",
            path: path.into(),
            body,
            content_type: "application/x-www-form-urlencoded".into(),
            cookies: Vec::new(),
            headers: Vec::new(),
        }
    }
    fn raw(path: &str, content_type: &str, body: &str) -> Req {
        Req { method: "POST", path: path.into(), body: body.into(), content_type: content_type.into(), cookies: Vec::new(), headers: Vec::new() }
    }
    fn with_cookies(mut self, jar: &[(String, String)]) -> Req {
        self.cookies = jar.to_vec();
        self
    }
    fn with_header(mut self, name: &str, value: &str) -> Req {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

#[derive(Debug)]
struct Res {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Res {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn jar(&self) -> Vec<(String, String)> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .filter_map(|(_, c)| {
                let (k, v) = c.split(';').next()?.split_once('=')?;
                let v = v.trim();
                (v != "deleted" && !v.is_empty() && !v.contains('+') && !c.to_lowercase().contains("max-age=0"))
                    .then(|| (k.trim().to_string(), v.to_string()))
            })
            .collect()
    }
}

fn cookie_header(jar: &[(String, String)]) -> String {
    jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
}

/// The Rust side of [`PhpServer::request`]: the same request through `rustfolio::dispatch`.
fn rust_request(app: &Arc<App>, r: &Req) -> Res {
    let mut req = Request::get(&r.path);
    req.method = r.method.to_string();
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    if r.method == "POST" {
        req.headers.insert("content-type".into(), r.content_type.clone());
        if r.content_type == "application/x-www-form-urlencoded" {
            req.post = parse_str(&r.body);
        }
        req.body = r.body.clone().into_bytes();
    }
    for (k, v) in &r.cookies {
        req.cookies.insert(k.clone(), rf_core::util::urldecode(v));
    }
    if !r.cookies.is_empty() {
        req.headers.insert("cookie".into(), cookie_header(&r.cookies));
    }
    for (k, v) in &r.headers {
        req.headers.insert(k.to_ascii_lowercase(), v.clone());
    }
    let resp: Response = rustfolio::dispatch::dispatch(app.clone(), req);
    Res { status: resp.status, body: String::from_utf8_lossy(&resp.body).into_owned(), headers: resp.headers }
}

fn rust_app(db: &str) -> Option<Arc<App>> {
    common::app_with(db, |b| {
        for c in ["DISABLE_WP_CRON", "WP_HTTP_BLOCK_EXTERNAL", "AUTOMATIC_UPDATER_DISABLED"] {
            b.cfg.constants.insert(c.into(), "true".into());
        }
    })
}

/// Both sides on fresh clones (`<name>_php` / `<name>_rs`).
fn pair(name: &str) -> Option<(PhpServer, Arc<App>)> {
    let php = PhpServer::start(&format!("{name}_php"))?;
    let app = rust_app(&format!("{name}_rs"))?;
    Some((php, app))
}

/// Volatile values: nonces, hashes in cookies/keys, times.
fn normalize(s: &str) -> String {
    let mut s = s.to_string();
    let rules: &[(&str, &str)] = &[
        (r#"(_wpnonce" value=")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(name="[a-z_-]*nonce[a-z_-]*" value=")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(_wpnonce=|_wpnonce%3D|nonce=)[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"("[a-zA-Z_]*[nN]once"\s*:\s*")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(nonce\\*"\s*:\s*\\*")[0-9a-f]{10}"#, "${1}NONCE"),
        (r#"(createNonceMiddleware\( ")[0-9a-f]{10}"#, "${1}NONCE"),
        // Any other 10-hex-digit JSON / JS string value is a nonce (`sendToEditor`,
        // `compressionNonce`, ...).
        (r#"(":"|": "|= ")[0-9a-f]{10}""#, "${1}NONCE\""),
        (r#"(data-pw=")[^"]*"#, "${1}PW"),
        // options-writing.php's three random wp_generate_password( 8, false ) strings.
        (r#"<kbd>[A-Za-z0-9]{8}</kbd>"#, "<kbd>RANDOM</kbd>"),
        (r#"\d{2}:\d{2}:\d{2} GMT"#, "TIME GMT"),
        (r#"(ver=)[0-9a-f]{20,}"#, "${1}HASH"),
        // Known deviation: RustFolio's image editor cannot encode AVIF (PHP's GD can), so
        // plupload settings flag `avif_upload_error` (correctly for its own capabilities).
        (r#""avif_upload_error":true,"#, ""),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

fn assert_same(what: &str, php: &str, rust: &str) {
    let a = normalize(php);
    let b = normalize(rust);
    if a == b {
        return;
    }
    if let Ok(dir) = std::env::var("RF_E2E_DUMP") {
        let slug: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let _ = std::fs::write(format!("{dir}/{slug}.php.txt"), &a);
        let _ = std::fs::write(format!("{dir}/{slug}.rust.txt"), &b);
    }
    let al: Vec<&str> = a.lines().collect();
    let bl: Vec<&str> = b.lines().collect();
    let n = al.iter().zip(bl.iter()).take_while(|(x, y)| x == y).count();
    let lo = n.saturating_sub(2);
    panic!(
        "{what}: outputs differ at line {} (php {} lines, rust {} lines)\n--- php\n{}\n--- rust\n{}\n",
        n + 1,
        al.len(),
        bl.len(),
        al[lo..(n + 3).min(al.len())].join("\n"),
        bl[lo..(n + 3).min(bl.len())].join("\n"),
    );
}

/// Compare status, content type and body.
fn compare(php: &PhpServer, app: &Arc<App>, r: &Req) -> (Res, Res) {
    let p = php.request(r);
    let x = rust_request(app, r);
    let what = format!("{} {}", r.method, r.path);
    assert_eq!(p.status, x.status, "{what}: status (php body: {:.300})", p.body);
    let ct = |r: &Res| r.header("content-type").unwrap_or("").replace(' ', "").to_lowercase();
    assert_eq!(ct(&p), ct(&x), "{what}: content-type");
    (p, x)
}

/// Compare JSON bodies structurally (pretty-printed, so a difference shows its path).
fn compare_json(what: &str, p: &Res, x: &Res) {
    let pv: Value = serde_json::from_str(&p.body).unwrap_or_else(|e| panic!("{what}: php JSON: {e}: {:.300}", p.body));
    let xv: Value = serde_json::from_str(&x.body).unwrap_or_else(|e| panic!("{what}: rust JSON: {e}: {:.300}", x.body));
    assert_same(
        what,
        &serde_json::to_string_pretty(&pv).unwrap(),
        &serde_json::to_string_pretty(&xv).unwrap(),
    );
}

#[test]
fn rest_index_and_posts_collection() {
    let Some((php, app)) = pair("rf_test_e2e_rest") else { return };
    // The index: everything but the route table matches; every route RustFolio serves is
    // described exactly like PHP's. Controllers of later waves (site health, block editor,
    // abilities, themes, plugins, widgets, menus ...) are not registered yet.
    let (p, x) = compare(&php, &app, &Req::get("/?rest_route=/"));
    let mut pv: Value = serde_json::from_str(&p.body).expect("php index JSON");
    let mut xv: Value = serde_json::from_str(&x.body).expect("rust index JSON");
    let (Some(Value::Object(proutes)), Some(Value::Object(xroutes))) =
        (pv.as_object_mut().and_then(|o| o.remove("routes")), xv.as_object_mut().and_then(|o| o.remove("routes")))
    else {
        panic!("index without routes");
    };
    for v in [&mut pv, &mut xv] {
        v.as_object_mut().unwrap().remove("namespaces");
    }
    assert_same("REST index (without routes)", &serde_json::to_string_pretty(&pv).unwrap(), &serde_json::to_string_pretty(&xv).unwrap());
    let missing: Vec<&String> = proutes.keys().filter(|k| !xroutes.contains_key(*k)).collect();
    eprintln!("REST routes: php {}, rust {} ({} not registered yet)", proutes.len(), xroutes.len(), missing.len());
    // Routes whose controller (or parent controller) is a later-wave port: the REST
    // controllers of menus (`menu-items` autosaves/revisions use the menu items controller's
    // schema), navigation, templates, global styles and fonts.
    const LATER_WAVES: &[&str] = &["/wp/v2/menu-items", "/wp/v2/navigation", "/wp/v2/template", "/wp/v2/global-styles", "/wp/v2/font"];
    let mut differ = Vec::new();
    for (route, xr) in &xroutes {
        let pr = proutes.get(route).unwrap_or_else(|| panic!("rust registers {route}, php does not"));
        let (a, b) = (serde_json::to_string_pretty(pr).unwrap(), serde_json::to_string_pretty(xr).unwrap());
        if a != b {
            if LATER_WAVES.iter().any(|p| route.starts_with(p)) {
                eprintln!("later-wave route differs: {route}");
                continue;
            }
            differ.push(route.clone());
            eprintln!("route differs: {route}");
            if differ.len() == 1
                && let Err(e) = std::panic::catch_unwind(|| assert_same(route, &a, &b))
            {
                eprintln!("{}", e.downcast_ref::<String>().cloned().unwrap_or_default());
            }
        }
    }
    assert!(differ.is_empty(), "REST routes differ: {differ:?}");
    for path in ["/?rest_route=/wp/v2/posts", "/?rest_route=/wp/v2/posts/1", "/?rest_route=/wp/v2/nope", "/?rest_route=/wp/v2/posts&per_page=1&_fields=id,title"] {
        let (p, x) = compare(&php, &app, &Req::get(path));
        compare_json(path, &p, &x);
        for h in ["x-wp-total", "x-wp-totalpages", "allow", "link"] {
            assert_eq!(p.header(h), x.header(h), "{path}: header {h}");
        }
    }
}

#[test]
fn wp_login_markup() {
    let Some((php, app)) = pair("rf_test_e2e_login") else { return };
    let (p, x) = compare(&php, &app, &Req::get("/wp-login.php"));
    assert_same("GET /wp-login.php", &p.body, &x.body);
    // Wrong password: the error screen.
    let r = Req::form("/wp-login.php", &[("log", "admin"), ("pwd", "wrong"), ("testcookie", "1")])
        .with_cookies(&[("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())]);
    let (p, x) = compare(&php, &app, &r);
    assert_same("POST /wp-login.php (wrong password)", &p.body, &x.body);
}

/// Log in on each side with a real form post; returns both cookie jars.
/// Cookie jar: `(name, value)` pairs.
type Jar = Vec<(String, String)>;

fn login(php: &PhpServer, app: &Arc<App>, pwd: &str) -> (Jar, Jar) {
    let test_cookie: Vec<(String, String)> = vec![("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())];
    let r = Req::form("/wp-login.php", &[("log", "admin"), ("pwd", pwd), ("testcookie", "1"), ("redirect_to", "/wp-admin/")])
        .with_cookies(&test_cookie);
    let p = php.request(&r);
    let x = rust_request(app, &r);
    assert_eq!(p.status, 302, "php login failed: {:.500}", p.body);
    assert_eq!(x.status, 302, "rust login failed: {:.500}", x.body);
    assert_eq!(p.header("location"), x.header("location"));
    let names = |j: &[(String, String)]| {
        let mut n: Vec<String> = j.iter().map(|(k, _)| k.clone()).collect();
        n.sort();
        n
    };
    let (pj, xj) = (p.jar(), x.jar());
    assert_eq!(names(&pj), names(&xj), "auth cookie names");
    (pj, xj)
}

#[test]
fn options_general_as_admin() {
    let Some((php, app)) = pair("rf_test_e2e_admin") else { return };
    let (pj, xj) = login(&php, &app, "admin");
    let r = |jar: &[(String, String)]| Req::get("/wp-admin/options-general.php").with_cookies(jar);
    let p = php.request(&r(&pj));
    let x = rust_request(&app, &r(&xj));
    assert_eq!(p.status, 200, "php: {:.300}", p.body);
    assert_eq!(x.status, 200, "rust: {:.300}", x.body);
    assert_same("GET /wp-admin/options-general.php", &p.body, &x.body);
    // wp_user_settings(): empty `user-settings` -> PHP setcookie( '', … ) sends a deletion.
    let ts = regex::Regex::new(r"\d{9,}|expires=[^;]+|Max-Age=\d+").unwrap();
    let settings = |r: &Res| {
        let mut v: Vec<String> = r
            .headers
            .iter()
            .filter(|(k, c)| k.eq_ignore_ascii_case("set-cookie") && c.starts_with("wp-settings-"))
            .map(|(_, c)| {
                if c.contains("=deleted;") { c.clone() } else { ts.replace_all(c, "{T}").into_owned() }
            })
            .collect();
        v.sort();
        v
    };
    let ps = settings(&p);
    assert!(ps.iter().any(|c| c.starts_with("wp-settings-1=deleted;")), "php: {ps:?}");
    assert_eq!(ps, settings(&x), "wp-settings cookies");
}

#[test]
fn login_with_slashed_password() {
    let Some((php, app)) = pair("rf_test_e2e_pwd") else { return };
    // The web installer and wp-login.php both see the password slashed (wp_magic_quotes):
    // hash `wp_slash( $pwd )` like install.php does, on both clones.
    let pwd = r#"a'b"c\d"#;
    let code = format!("wp_set_password( wp_slash( {} ), 1 ); echo 'ok';", php_str(pwd));
    for db in ["rf_test_e2e_pwd_php", "rf_test_e2e_pwd_rs"] {
        assert_eq!(common::php(db, 0, &code).as_deref(), Some("ok"));
    }
    login(&php, &app, pwd);
}

fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[test]
fn xmlrpc_list_methods() {
    let Some((php, app)) = pair("rf_test_e2e_xmlrpc") else { return };
    let body = "<?xml version=\"1.0\"?><methodCall><methodName>system.listMethods</methodName><params></params></methodCall>";
    let (p, x) = compare(&php, &app, &Req::raw("/xmlrpc.php", "text/xml", body));
    assert_same("system.listMethods", &p.body, &x.body);
    let (p, x) = compare(&php, &app, &Req::get("/xmlrpc.php"));
    assert_same("GET /xmlrpc.php", &p.body, &x.body);
}

#[test]
fn robots_txt() {
    let Some((php, app)) = pair("rf_test_e2e_robots") else { return };
    // Plain permalinks: /?robots=1. (`/robots.txt` is a 404 of the PHP built-in server,
    // which has no `try_files`; RustFolio routes it to the front controller like nginx.)
    let (p, x) = compare(&php, &app, &Req::get("/?robots=1"));
    assert_same("/?robots=1", &p.body, &x.body);
}


#[test]
fn wp_json_with_pretty_permalinks() {
    let Some((php, app)) = pair("rf_test_e2e_pretty") else { return };
    let code = "update_option( 'permalink_structure', '/%postname%/' ); flush_rewrite_rules( false ); echo 'ok';";
    for db in ["rf_test_e2e_pretty_php", "rf_test_e2e_pretty_rs"] {
        assert_eq!(common::php(db, 0, code).as_deref(), Some("ok"));
    }
    // With rewrite rules (Apache / nginx `try_files`), WordPress serves a virtual robots.txt;
    // the PHP built-in server has none and answers 404, so compare with `/?robots=1`.
    let p = php.request(&Req::get("/?robots=1"));
    let x = rust_request(&app, &Req::get("/robots.txt"));
    assert_eq!((p.status, p.header("content-type")), (x.status, x.header("content-type")));
    assert_same("/robots.txt (pretty permalinks)", &p.body, &x.body);
    for path in ["/wp-json/", "/wp-json/wp/v2/posts", "/wp-json/wp/v2/posts/1", "/wp-json/wp/v2/nope", "/hello-world/"] {
        let (p, x) = compare(&php, &app, &Req::get(path));
        if path.starts_with("/wp-json/") && path != "/wp-json/" {
            compare_json(path, &p, &x);
        }
        for h in ["x-wp-total", "link", "location"] {
            let all = |r: &Res| r.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(h)).map(|(_, v)| v.clone()).collect::<Vec<_>>();
            assert_eq!(all(&p), all(&x), "{path}: header {h}");
        }
    }
}

/// The other admin screens rf-admin serves (settings screens with the dropdown template
/// tags, the profile, the dashboard, tools), after a real login on both sides.
#[test]
fn admin_screens_as_admin() {
    let Some((php, app)) = pair("rf_test_e2e_screens") else { return };
    let (pj, xj) = login(&php, &app, "admin");
    let mut failures = Vec::new();
    for path in [
        "/wp-admin/options-writing.php",
        "/wp-admin/options-reading.php",
        "/wp-admin/options-discussion.php",
        "/wp-admin/options-media.php",
        "/wp-admin/options-permalink.php",
        "/wp-admin/options-privacy.php",
        "/wp-admin/profile.php",
        "/wp-admin/user-edit.php?user_id=1",
        "/wp-admin/tools.php",
    ] {
        let p = php.request(&Req::get(path).with_cookies(&pj));
        let x = rust_request(&app, &Req::get(path).with_cookies(&xj));
        if p.status != x.status {
            failures.push(format!("{path}: status php {} rust {}", p.status, x.status));
            continue;
        }
        let r = std::panic::catch_unwind(|| assert_same(&format!("GET {path}"), &p.body, &x.body));
        if let Err(e) = r {
            let msg = e.downcast_ref::<String>().cloned().unwrap_or_default();
            failures.push(msg.chars().take(1500).collect());
        }
    }
    assert!(failures.is_empty(), "{} screen(s) differ:\n{}", failures.len(), failures.join("\n\n"));
}

/// `wp-admin/load-styles.php` / `load-scripts.php` (the concatenated assets every admin
/// screen links to): same body, Etag, Cache-Control; 400 without `load`; 304 for a
/// matching `If-None-Match`.
#[test]
fn load_styles_and_scripts() {
    let Some((php, app)) = pair("rf_test_e2e_loadassets") else { return };
    let paths = [
        "/wp-admin/load-styles.php?c=0&dir=ltr&load%5Bchunk_0%5D=dashicons,admin-bar,common,forms,admin-menu,dashboard,list-tables,edit,revisions,media,themes,about,nav-menus,wp-pointer,widgets&load%5Bchunk_1%5D=,site-icon,l10n,wp-base-styles,buttons,wp-auth-check&ver=7.1.5",
        "/wp-admin/load-styles.php?c=0&dir=rtl&load%5Bchunk_0%5D=dashicons,admin-bar,common,nope&ver=7.1.5",
        "/wp-admin/load-scripts.php?c=0&load%5Bchunk_0%5D=jquery-core,jquery-migrate,utils&ver=7.1.5",
        "/wp-admin/load-scripts.php?c=0&load%5Bchunk_0%5D=hoverIntent,wp-dom-ready,wp-hooks&ver=7.1.5",
        "/wp-admin/load-styles.php",
    ];
    for path in paths {
        let (p, x) = compare(&php, &app, &Req::get(path));
        assert!(p.body == x.body, "{path}: bodies differ (php {} bytes, rust {} bytes)", p.body.len(), x.body.len());
        for h in ["etag", "cache-control"] {
            assert_eq!(p.header(h), x.header(h), "{path}: header {h}");
        }
        assert_eq!(p.header("expires").is_some(), x.header("expires").is_some(), "{path}: expires");
        assert_eq!(x.header("set-cookie"), None, "{path}: no WordPress cookies");
        if let Some(etag) = p.header("etag") {
            let r = Req::get(path).with_header("If-None-Match", etag);
            assert_eq!((php.request(&r).status, rust_request(&app, &r).status), (304, 304), "{path}: If-None-Match");
        }
    }
}

/// admin-ajax.php term actions: `ajax-tag-search` (rf-admin) and `get-tagcloud` (glue over
/// rf-query's tag cloud), plus the CSP/X-Frame-Options headers of `admin_init`.
#[test]
fn admin_ajax_term_actions() {
    let Some((php, app)) = pair("rf_test_e2e_ajax_terms") else { return };
    let code = "foreach ( array( 'alpha', 'alphabet', 'Beta', 'C++' ) as $t ) { wp_insert_term( $t, 'post_tag' ); }
        wp_set_post_tags( 1, array( 'alpha', 'Beta' ) ); echo 'ok';";
    for db in ["rf_test_e2e_ajax_terms_php", "rf_test_e2e_ajax_terms_rs"] {
        assert_eq!(common::php(db, 0, code).as_deref(), Some("ok"));
    }
    let (pj, xj) = login(&php, &app, "admin");
    let gets = [
        "/wp-admin/admin-ajax.php?action=ajax-tag-search&tax=post_tag&q=al",
        "/wp-admin/admin-ajax.php?action=ajax-tag-search&tax=post_tag&q=x,%20alp",
        "/wp-admin/admin-ajax.php?action=ajax-tag-search&tax=post_tag&q=a",
        "/wp-admin/admin-ajax.php?action=ajax-tag-search&tax=nope&q=al",
        "/wp-admin/admin-ajax.php?action=ajax-tag-search&tax=post_tag&q=al&number=1",
    ];
    for path in gets {
        let p = php.request(&Req::get(path).with_cookies(&pj));
        let x = rust_request(&app, &Req::get(path).with_cookies(&xj));
        assert_eq!((p.status, &p.body), (x.status, &x.body), "{path}");
        if path.ends_with("tax=post_tag&q=al") {
            assert_eq!((x.status, x.body.as_str()), (200, "alpha\nalphabet"), "php: {} {:?} jar {:?}", p.status, p.body, pj);
        }
        for h in ["content-security-policy", "x-frame-options", "content-type"] {
            assert_eq!(p.header(h), x.header(h), "{path}: {h}");
        }
    }
    for tax in ["post_tag", "category", "nope"] {
        let r = |jar: &[(String, String)]| Req::form("/wp-admin/admin-ajax.php", &[("action", "get-tagcloud"), ("tax", tax)]).with_cookies(jar);
        let p = php.request(&r(&pj));
        let x = rust_request(&app, &r(&xj));
        assert_eq!(p.status, x.status, "get-tagcloud {tax}");
        assert_same(&format!("get-tagcloud {tax}"), &p.body, &x.body);
        if tax == "post_tag" {
            assert!(x.body.contains("tag-cloud-link"), "{}", x.body);
        }
    }
}

/// admin-ajax.php `query-attachments` (media modal), `oembed-cache` and
/// `wp-remove-post-lock` (no nonce / missing arguments).
#[test]
fn admin_ajax_media_and_post_lock() {
    let Some((php, app)) = pair("rf_test_e2e_ajax_media") else { return };
    let code = "foreach ( array( 'One', 'Two', 'Three' ) as $i => $t ) {
            $id = wp_insert_attachment( array( 'post_title' => $t, 'post_mime_type' => 'image/png', 'post_status' => 'inherit',
                'post_date' => '2026-01-0' . ( $i + 1 ) . ' 10:00:00', 'post_date_gmt' => '2026-01-0' . ( $i + 1 ) . ' 10:00:00',
                'guid' => 'http://example.org/wp-content/uploads/2026/01/f' . $i . '.png' ), '2026/01/f' . $i . '.png', 1 );
            update_post_meta( $id, '_wp_attachment_metadata', array( 'width' => 10, 'height' => 20, 'file' => '2026/01/f' . $i . '.png', 'sizes' => array() ) );
        } echo 'ok';";
    for db in ["rf_test_e2e_ajax_media_php", "rf_test_e2e_ajax_media_rs"] {
        assert_eq!(common::php(db, 0, code).as_deref(), Some("ok"));
    }
    let (pj, xj) = login(&php, &app, "admin");
    let forms: &[&[(&str, &str)]] = &[
        &[("action", "query-attachments"), ("query[posts_per_page]", "2"), ("query[paged]", "1"), ("query[orderby]", "date"), ("query[order]", "DESC")],
        &[("action", "query-attachments"), ("query[posts_per_page]", "2"), ("query[paged]", "9")],
        &[("action", "query-attachments"), ("query[s]", "Tw"), ("query[foo]", "bar")],
        &[("action", "oembed-cache"), ("post", "1")],
        &[("action", "wp-remove-post-lock"), ("post_ID", "1"), ("active_post_lock", "1:1")],
        &[("action", "wp-remove-post-lock"), ("post_ID", "999"), ("active_post_lock", "1:1")],
        &[("action", "wp-remove-post-lock"), ("post_ID", "1")],
    ];
    for form in forms {
        let r = |jar: &[(String, String)]| Req::form("/wp-admin/admin-ajax.php", form).with_cookies(jar);
        let (p, x) = (php.request(&r(&pj)), rust_request(&app, &r(&xj)));
        let what = format!("{form:?}");
        assert_eq!(p.status, x.status, "{what}: status (php body: {:.300})", p.body);
        assert_eq!(p.header("content-type"), x.header("content-type"), "{what}: content-type");
        if p.body.starts_with('{') {
            compare_json(&what, &p, &x);
        } else {
            assert_same(&what, &p.body, &x.body);
        }
        for h in ["x-wp-total", "x-wp-totalpages"] {
            assert_eq!(p.header(h), x.header(h), "{what}: {h}");
        }
    }
    let r = Req::form("/wp-admin/admin-ajax.php", forms[0]).with_cookies(&xj);
    let x = rust_request(&app, &r);
    assert!(x.body.contains("\"title\":\"Three\""), "{}", x.body);
}
