//! Differential test harness: boot the RustFolio app (wave-1 crates + rf-admin + the
//! integrator glue, included from `crates/rustfolio/src` by path) on a scratch copy of
//! `wp_ref`, run a wp-admin request through Rust and through the reference PHP WordPress
//! (`tests/php/run.php`, same database via `RF_WP_DB`, same auth cookies), and compare.

#![allow(dead_code)]

use indexmap::IndexMap;
use rf_core::{App, AppBuilder, Ctx, Request, Response, Value};
use serde_json::json;
use std::process::{Command, Stdio};
use std::sync::Arc;

pub const PHP_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/run.php");
pub const PHP_PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const HOST: &str = "127.0.0.1:8081";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_EVAL).join("wp-load.php").exists()
        && Command::new("php").arg("-v").output().map(|o| o.status.success()).unwrap_or(false)
}

/// The full application: `rustfolio::boot::register_all` (every crate + glue).
pub fn register_all(b: &mut AppBuilder) {
    rustfolio::boot::register_all_with(b, rf_admin_content::register);
}

/// The app on a fresh copy `db` of `wp_ref`; `None` (skip) without the dev database.
pub fn app_with(db: &str, extra: impl FnOnce(&mut AppBuilder)) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    register_all(&mut b);
    extra(&mut b);
    Some(b.build())
}

pub fn app(db: &str) -> Option<Arc<App>> {
    app_with(db, |_| {})
}

/// The deterministic demo content of rf-difftest (`tests/data/cmp.sql`, a snapshot of its
/// generated database) loaded into a fresh `db`.
pub fn app_cmp(db: &str) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    let sql = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cmp.sql")).expect("cmp.sql");
    let st = Command::new("mysql")
        .args(["-h127.0.0.1", "-P3307", "-uroot", db])
        .stdin(Stdio::from(sql))
        .status()
        .expect("mysql client");
    assert!(st.success(), "loading cmp.sql failed");
    register_all(&mut b);
    Some(b.build())
}

/// [`app_cmp`] with extra SQL statements run on the loaded database before the app boots
/// (theme / permalink / front page variants).
pub fn app_cmp_with(db: &str, sql: &[&str]) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    let dump = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cmp.sql")).expect("cmp.sql");
    let st = Command::new("mysql").args(["-h127.0.0.1", "-P3307", "-uroot", db]).stdin(Stdio::from(dump)).status().expect("mysql client");
    assert!(st.success(), "loading cmp.sql failed");
    for q in sql {
        let st = Command::new("mysql").args(["-h127.0.0.1", "-P3307", "-uroot", db, "-e", q]).status().expect("mysql client");
        assert!(st.success(), "{q}");
    }
    register_all(&mut b);
    Some(b.build())
}

/// Auth cookies (`wordpress_*` + `wordpress_logged_in_*`) for `user_id`, sharing one
/// session token, valid for both Rust and PHP (same salts).
pub fn login_cookies(app: &Arc<App>, user_id: u64) -> IndexMap<String, String> {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let exp = ctx.time() + 2 * 86400;
    let token = rf_auth::sessions::SessionTokens::get_instance(&ctx, user_id).create(&ctx, exp).expect("session");
    let auth = rf_auth::cookies::wp_generate_auth_cookie(&ctx, user_id, exp, "auth", &token).expect("cookie");
    let li = rf_auth::cookies::wp_generate_auth_cookie(&ctx, user_id, exp, "logged_in", &token).expect("cookie");
    let cc = rf_auth::constants::cookie_constants(&ctx);
    let mut m = IndexMap::new();
    m.insert(cc.auth_cookie.clone(), auth);
    m.insert(cc.logged_in_cookie.clone(), li);
    m
}

/// A request description shared by both sides.
#[derive(Clone, Default)]
pub struct Req {
    pub script: String,
    pub query: String,
    pub post: String,
    pub cookies: IndexMap<String, String>,
    pub referer: String,
}

impl Req {
    pub fn get(script: &str, query: &str, cookies: &IndexMap<String, String>) -> Req {
        Req { script: script.into(), query: query.into(), cookies: cookies.clone(), ..Default::default() }
    }
    pub fn post(script: &str, query: &str, body: &str, cookies: &IndexMap<String, String>) -> Req {
        Req { script: script.into(), query: query.into(), post: body.into(), cookies: cookies.clone(), ..Default::default() }
    }
    pub fn with_referer(mut self, r: &str) -> Req {
        self.referer = r.into();
        self
    }
}

/// The outcome of a request on either side.
#[derive(Debug, Clone)]
pub struct Out {
    pub status: u16,
    pub redirect: Option<String>,
    pub body: String,
    pub content_type: Option<String>,
}

fn rust_request(r: &Req) -> Request {
    let path = format!("/{}", r.script);
    let mut req = Request::get(&if r.query.is_empty() { path.clone() } else { format!("{path}?{}", r.query) });
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    req.headers.insert("user-agent".into(), "Mozilla/5.0 (X11; Linux x86_64) RustFolioTest".into());
    if !r.referer.is_empty() {
        req.headers.insert("referer".into(), r.referer.clone());
    }
    req.cookies = r.cookies.clone();
    if !r.post.is_empty() {
        req.method = "POST".into();
        req.post = rf_core::http::parse_str(&r.post);
        req.body = r.post.as_bytes().to_vec();
        req.headers.insert("content-type".into(), "application/x-www-form-urlencoded".into());
    }
    req
}

/// Run `r` through RustFolio (bootstrap + route + response assembly, like the server).
pub fn rust(app: &Arc<App>, r: &Req) -> Out {
    let ctx = Ctx::new(app.clone(), rust_request(r));
    let result = crate::dispatch::handle(&ctx);
    let resp: Response = crate::dispatch::respond(&ctx, result);
    let redirect = resp.header("location").map(str::to_string);
    let content_type = resp.header("content-type").map(str::to_string);
    Out { status: resp.status, redirect, body: resp.body_str().into_owned(), content_type }
}

/// Run `r` through the reference PHP WordPress on database `db`. `None` without PHP.
pub fn php(db: &str, r: &Req) -> Option<Out> {
    php_env(db, r, &[])
}

/// [`php`] with extra environment variables for the PHP process (e.g. `WP_ENVIRONMENT_TYPE`).
pub fn php_env(db: &str, r: &Req, envs: &[(&str, &str)]) -> Option<Out> {
    if !php_available() {
        eprintln!("SKIP: php / reference WordPress not available");
        return None;
    }
    let input = json!({
        "script": r.script, "query": r.query, "post": r.post,
        "method": if r.post.is_empty() { "GET" } else { "POST" },
        "cookies": r.cookies, "host": HOST, "referer": r.referer,
    });
    let mut child = Command::new("php")
        .arg("-d")
        .arg(format!("auto_prepend_file={PHP_PREPEND}"))
        .arg(PHP_RUNNER)
        .env("RF_WP_DB", db)
        .envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    {
        use std::io::Write;
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    }
    let out = child.wait_with_output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let start = stdout.rfind("{\"status\"").unwrap_or_else(|| panic!("php runner failed: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)));
    let v: Value = serde_json::from_str(&stdout[start..]).expect("runner json");
    let redirect = v["redirect"].get(0).and_then(|x| x.as_str()).map(str::to_string);
    let content_type = v["headers"].as_array().and_then(|h| {
        h.iter().filter_map(|x| x.as_str()).filter_map(|x| x.split_once(": ")).filter(|(n, _)| n.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_string()).next_back()
    });
    Some(Out { status: v["status"].as_u64().unwrap_or(200) as u16, redirect, body: v["body"].as_str().unwrap_or("").to_string(), content_type })
}

/// Replace volatile parts (nonces, timestamps) so both sides compare byte-for-byte.
pub fn normalize(s: &str) -> String {
    let mut s = s.to_string();
    let rules: &[(&str, &str)] = &[
        (r#"("time":")\d+(")"#, "${1}T${2}"),
        (r#"(var userSettings = \{[^}]*"time":")\d+"#, "${1}T"),
        (r#"(&#038;|&amp;|&|\?)ver=\d{10}"#, "${1}ver=T"),
        // Theme-file pattern caches are keyed by md5( theme root path ): differs per install.
        (r#"wp_theme_files_patterns-[0-9a-f]{32}"#, "wp_theme_files_patterns-H"),
        // Each side caches its own copy (Rust + PHP share the database): drop those rows
        // from the All Settings screen.
        (r#"(?s)<tr>\n\t<th scope="row"><label for="_site_transient(_timeout)?_wp_theme_files_patterns-H">.*?</tr>\n"#, ""),
        (r#"(_site_transient_timeout_wp_theme_files_patterns-H,)+"#, ""),
        // wp_generate_password( 8, false ) samples on options-writing.php.
        (r#"<kbd>[A-Za-z0-9]{8}</kbd>"#, "<kbd>PW</kbd>"),
        // wp_generate_password( 24 ) on the profile / user-new screens.
        (r#"data-pw="[^"]*""#, "data-pw=\"PW\""),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re).unwrap().replace_all(&s, *rep).into_owned();
    }
    s
}

/// Assert equality, printing the first differing lines.
#[track_caller]
pub fn assert_same(what: &str, rust: &str, php: &str) {
    if rust == php {
        return;
    }
    let r: Vec<&str> = rust.split('\n').collect();
    let p: Vec<&str> = php.split('\n').collect();
    let mut diff = String::new();
    let mut n = 0;
    for i in 0..r.len().max(p.len()) {
        let (a, b) = (r.get(i).copied(), p.get(i).copied());
        if a != b {
            diff.push_str(&format!("line {}:\n  rust: {:?}\n  php:  {:?}\n", i + 1, a.map(|x| x.chars().take(400).collect::<String>()), b.map(|x| x.chars().take(400).collect::<String>())));
            n += 1;
            if n > 12 {
                break;
            }
        }
    }
    let dir = std::env::temp_dir().join("rf-admin-content-diff");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{what}.rust.html")), rust);
    let _ = std::fs::write(dir.join(format!("{what}.php.html")), php);
    panic!("{what}: Rust and PHP differ (full output in {})\n{diff}", dir.display());
}

/// Two fresh copies of `wp_ref` for a mutating flow: `(rust app, php db name, cookies)` with
/// the same logged-in session for `user_id` on both sides.
pub struct Pair {
    pub rs: Arc<App>,
    pub ph: Arc<App>,
    pub php_db: String,
    pub cookies: IndexMap<String, String>,
}

pub fn pair(db: &str, user_id: u64) -> Option<Pair> {
    let rs = app(&format!("{db}_rs"))?;
    let php_db = format!("{db}_php");
    let ph = app(&php_db)?;
    let cookies = login_cookies(&rs, user_id);
    copy_sessions(&rs, &ph, user_id);
    Some(Pair { rs, ph, php_db, cookies })
}

/// Copy `session_tokens` user meta between apps (same token valid on both databases).
pub fn copy_sessions(from: &Arc<App>, to: &Arc<App>, user_id: u64) {
    let c1 = Ctx::new(from.clone(), Request::get("/"));
    let v = rf_models::users::get_user_meta(&c1, user_id, "session_tokens", true);
    let c2 = Ctx::new(to.clone(), Request::get("/"));
    rf_models::users::update_user_meta(&c2, user_id, "session_tokens", v).expect("copy sessions");
}

/// `wp_create_nonce( $action )` for the user logged in with `cookies`.
pub fn nonce(app: &Arc<App>, cookies: &IndexMap<String, String>, user_id: u64, action: &str) -> String {
    let mut req = Request::get("/wp-admin/");
    req.cookies = cookies.clone();
    let ctx = Ctx::new(app.clone(), req);
    rf_auth::authenticate::wp_set_current_user(&ctx, user_id);
    rf_auth::nonces::wp_create_nonce(&ctx, action)
}

/// Run a SQL query returning one string column (comparison of database effects).
pub fn sql_col(app: &Arc<App>, sql: &str) -> Vec<String> {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    ctx.db().get_col(sql, ()).unwrap_or_default()
}

/// Create `n` users (`user{i}`, roles cycling through subscriber/author/editor) and give
/// some of them posts, for list-table tests. Returns the new IDs.
pub fn seed_users(app: &Arc<App>, n: usize) -> Vec<u64> {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let roles = ["subscriber", "author", "editor", "contributor"];
    let mut ids = Vec::new();
    for i in 0..n {
        let role = roles[i % roles.len()];
        let r = rf_models::users::wp_insert_user(
            &ctx,
            &json!({
                "user_login": format!("user{i:02}"),
                "user_pass": "x",
                "user_email": format!("user{i:02}@example.org"),
                "first_name": if i % 3 == 0 { format!("First{i}") } else { String::new() },
                "last_name": if i % 2 == 0 { format!("Last{i}") } else { String::new() },
                "display_name": format!("User {i}"),
                "role": role,
            }),
        )
        .expect("db")
        .expect("insert user");
        ids.push(r);
    }
    for (k, id) in ids.iter().enumerate().filter(|(k, _)| k % 4 == 1) {
        for j in 0..(k % 3 + 1) {
            rf_models::posts::insert::wp_insert_post(
                &ctx,
                &json!({"post_title": format!("P{k}-{j}"), "post_status": "publish", "post_author": id, "post_content": "x"}),
                true,
            )
            .expect("db")
            .expect("insert post");
        }
    }
    ids
}

/// Set the current user for direct API calls in tests.
pub fn ctx_as(app: &Arc<App>, user_id: u64) -> Ctx {
    let ctx = Ctx::new(app.clone(), Request::get("/wp-admin/"));
    rf_auth::authenticate::wp_set_current_user(&ctx, user_id);
    ctx
}

/// Seed `n` categories (every third one a child of the previous root, some with
/// descriptions) and `n` tags; returns the category ids.
pub fn seed_terms(app: &Arc<App>, n: usize) -> Vec<u64> {
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let mut cats = Vec::new();
    let mut root = 0u64;
    for i in 0..n {
        let parent = if i % 3 == 2 { root } else { 0 };
        let desc = if i % 2 == 0 { format!("Desc {i} & <b>x</b>") } else { String::new() };
        let (id, _) = rf_models::terms::wp_insert_term(&ctx, &format!("Cat {i:02}"), "category", &json!({"parent": parent, "description": desc}))
            .expect("db")
            .expect("insert category");
        if parent == 0 {
            root = id;
        }
        cats.push(id);
    }
    for i in 0..n {
        rf_models::terms::wp_insert_term(&ctx, &format!("Tag {i:02}"), "post_tag", &json!({"description": if i % 4 == 0 { "tagged" } else { "" }}))
            .expect("db")
            .expect("insert tag");
    }
    cats
}

/// `normalize()` plus the current-time fields of `touch_time()` (`ss`, `cur_*`, `hidden_*`).
pub fn time_norm(s: &str) -> String {
    let s = normalize(s);
    regex::Regex::new(r#"((?:name|id)="(?:ss|cur_[a-z]{2}|hidden_[a-z]{2})"[^>]*value=")\d+"#).unwrap().replace_all(&s, "${1}N").into_owned()
}

/// Replace the JSON value that starts right after `marker` with `X`.
pub fn cut_json(s: &str, marker: &str) -> String {
    let Some(i) = s.find(marker) else { return s.to_string() };
    let start = i + marker.len();
    let mut it = serde_json::Deserializer::from_str(&s[start..]).into_iter::<serde_json::Value>();
    match it.next() {
        Some(Ok(_)) => format!("{}X{}", &s[..start], &s[start + it.byte_offset()..]),
        _ => s.to_string(),
    }
}

/// Parts owned by other crates that differ today (documented in the crate report): the REST
/// preload data, the server-side block definitions, the plupload settings (AVIF support), the
/// latex-to-mathml script-module position, the "Logo" media state.
pub fn strip_external(s: &str) -> String {
    let mut s = cut_json(s, "createPreloadingMiddleware( ");
    s = cut_json(&s, "unstable__bootstrapServerSideBlockDefinitions(");
    s = cut_json(&s, "var _wpPluploadSettings = ");
    s = regex::Regex::new(r#"(var _wpPluploadSettings = |wpUploaderInit = )\{[^\n]*\};"#).unwrap().replace_all(&s, "${1}X;").into_owned();
    s = s.replace("<span class='post-state'>Site Icon, </span><span class='post-state'>Logo</span>", "<span class='post-state'>Site Icon</span>");
    // rf-blocklib-content (accordion / tabs interactivity state) is not wired into the app yet.
    let re = regex::Regex::new(r#"<script id="wp-script-module-data-@wordpress/interactivity" type="application/json">\n[^\n]*\n</script>\n"#).unwrap();
    re.replace_all(&s, "").into_owned()
}

/// [`time_norm`] + [`strip_external`] + the post lock timestamp (written by the first side,
/// refreshed by the second).
pub fn lock_norm(s: &str) -> String {
    let s = strip_external(&time_norm(s));
    let s = regex::Regex::new(r#""activePostLock":"\d+:\d+""#).unwrap().replace_all(&s, "LOCK").into_owned();
    regex::Regex::new(r#"id="active_post_lock" value="\d+:\d+""#).unwrap().replace_all(&s, "LOCK").into_owned()
}

/// Runs every `(script, query, user)` request (user 0 = logged out) through both sides and
/// collects the differences (status / redirect / normalised body). Bodies of differing
/// pages are written to `$TMPDIR/rf-admin-content-diff` (`RF_SWEEP_RAW=1`: also the raw
/// ones); `RF_SWEEP_ONLY=<substring>` restricts the run.
pub fn compare_all(db: &str, app: &Arc<App>, reqs: &[(String, String, u64)], norm: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut sessions: IndexMap<u64, IndexMap<String, String>> = IndexMap::new();
    let mut bad = Vec::new();
    let only = std::env::var("RF_SWEEP_ONLY").ok();
    for (script, q, user) in reqs {
        if only.as_ref().is_some_and(|o| !format!("{script}?{q}").contains(o.as_str())) {
            continue;
        }
        let cookies = if *user == 0 { IndexMap::new() } else { sessions.entry(*user).or_insert_with(|| login_cookies(app, *user)).clone() };
        let r = Req::get(script, q, &cookies);
        let rs = rust(app, &r);
        let Some(ph) = php(db, &r) else { return bad };
        let what = format!("[user {user}] {script}?{q}");
        if rs.status != ph.status || rs.redirect != ph.redirect {
            bad.push(format!("{what}: status/redirect rust {} {:?} php {} {:?}", rs.status, rs.redirect, ph.status, ph.redirect));
            continue;
        }
        let (a, b) = (norm(&rs.body), norm(&ph.body));
        if a != b {
            let name = format!("{db}-{what}").replace(['/', '?', '=', '&', ' ', ':', '[', ']'], "_");
            let dir = std::env::temp_dir().join("rf-admin-content-diff");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(format!("{name}.rust.html")), &a);
            let _ = std::fs::write(dir.join(format!("{name}.php.html")), &b);
            if std::env::var("RF_SWEEP_RAW").is_ok() {
                let _ = std::fs::write(dir.join(format!("{name}.raw.rust.html")), &rs.body);
                let _ = std::fs::write(dir.join(format!("{name}.raw.php.html")), &ph.body);
            }
            let line = a.split('\n').zip(b.split('\n')).position(|(x, y)| x != y).unwrap_or(0) + 1;
            bad.push(format!("{what}: body differs (first at line {line})"));
        }
    }
    bad
}
