//! Differential test harness for the front end: a scratch database loaded with the
//! deterministic difftest content (`tests/fixtures/base.sql`, site URL
//! `http://127.0.0.1:8083`), RustFolio (the full app with rf-frontend, in process) and the
//! reference PHP WordPress (`/var/www/wprust/reference/wp-cmp`, a `php -S` server on a free
//! port started for the test database), both answering the same requests.

#![allow(dead_code)]

use indexmap::IndexMap;
use rf_core::{App, AppBuilder, Ctx, Request};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

pub const FIXTURE_SQL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/base.sql");
pub const ROUTER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/router.php");
pub const PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
pub const PHP_ROOT: &str = "/var/www/wprust/reference/wp-cmp";
pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";
/// The host every URL of the fixture uses.
pub const HOST: &str = "127.0.0.1:8083";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(PHP_ROOT).join("wp-load.php").exists()
        && Command::new("php")
            .arg("-v")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

/// Load the fixture into database `db` (dropping it first).
fn load_fixture(db: &str) {
    // test_builder() creates the database (and checks the name); the dump replaces the tables.
    drop(rf_core::testing::test_builder(db));
    let sql = std::fs::read(FIXTURE_SQL).expect("fixture");
    let mut child = Command::new("mysql")
        .args(["-h127.0.0.1", "-P3307", "-uwp", "-pwp", db])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("mysql client");
    child.stdin.take().unwrap().write_all(&sql).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "loading the fixture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Run PHP inside WordPress on `db` (`wp-php`), e.g. to switch themes or permalinks.
pub fn wp_php(db: &str, code: &str) -> String {
    let out = Command::new(WP_PHP)
        .arg(code)
        .env("RF_WP_DB", db)
        .output()
        .expect("wp-php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A site variant: theme + permalink structure + front page setting.
#[derive(Clone, Copy, Debug)]
pub struct Variant {
    pub theme: &'static str,
    pub permalinks: &'static str,
    /// `true`: static front page ("Front Page") + posts page ("Blog").
    pub static_front: bool,
}

pub const TT5_PRETTY: Variant = Variant {
    theme: "twentytwentyfive",
    permalinks: "/%postname%/",
    static_front: false,
};

/// Prepare `db` for `v` (PHP's switch_theme() / set_permalink_structure() / front page options).
fn apply_variant(db: &str, v: Variant) {
    let mut code = String::new();
    if v.theme != "twentytwentyfive" {
        code.push_str(&format!("switch_theme('{}');", v.theme));
    }
    if v.permalinks != "/%postname%/" {
        code.push_str(&format!(
            "global $wp_rewrite; $wp_rewrite->set_permalink_structure('{}'); flush_rewrite_rules();",
            v.permalinks
        ));
    }
    if v.static_front {
        code.push_str(
            "$f = get_page_by_path('front-page'); $b = get_page_by_path('blog'); update_option('show_on_front','page'); update_option('page_on_front',$f->ID); update_option('page_for_posts',$b->ID);",
        );
    }
    if !code.is_empty() {
        wp_php(db, &code);
    }
}

/// The reference PHP server for one test database.
pub struct PhpServer {
    child: Child,
    pub port: u16,
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    loop {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let p = l.local_addr().unwrap().port();
        if ![8080, 8081, 8082, 8083, 8084, 8090, 8097, 8098].contains(&p) {
            return p;
        }
    }
}

impl PhpServer {
    pub fn start(db: &str, mask: &[String]) -> PhpServer {
        let port = free_port();
        let child = Command::new("php")
            .args(["-S", &format!("127.0.0.1:{port}"), "-t", PHP_ROOT, ROUTER])
            .env("RF_WP_DB", db)
            .env("RF_MASK_BLOCKS", mask.join(","))
            .env("PHP_CLI_SERVER_WORKERS", "2")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("php -S");
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        PhpServer { child, port }
    }
}

/// A request (shared by both sides).
#[derive(Clone, Debug, Default)]
pub struct Req {
    pub method: String,
    pub uri: String,
    pub cookies: IndexMap<String, String>,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Req {
    pub fn get(uri: &str) -> Req {
        Req {
            method: "GET".into(),
            uri: uri.into(),
            ..Default::default()
        }
    }
    pub fn with_cookies(mut self, c: &IndexMap<String, String>) -> Req {
        self.cookies = c.clone();
        self
    }
    pub fn header(mut self, n: &str, v: &str) -> Req {
        self.headers.push((n.into(), v.into()));
        self
    }
}

/// A response.
#[derive(Clone, Debug)]
pub struct Out {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Out {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A prepared site: database, RustFolio app, PHP server.
pub struct Site {
    pub db: String,
    pub app: Arc<App>,
    pub php: PhpServer,
    /// The masked blocks (rendered as `''` on both sides).
    pub mask: Vec<String>,
}

/// The blocks masked by [`site`]: every dynamic core block of PHP WordPress that has no Rust
/// render callback in `app` (they belong to the block-library crates ported in parallel).
/// `RF_FRONTEND_NO_MASK=1` disables masking (full-page comparison).
pub fn unported_dynamic_blocks(db: &str, app: &Arc<App>) -> Vec<String> {
    if std::env::var("RF_FRONTEND_NO_MASK").is_ok_and(|v| v == "1") {
        return Vec::new();
    }
    static PHP_DYNAMIC: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let php = PHP_DYNAMIC.get_or_init(|| {
        let out = wp_php(db, "echo json_encode(get_dynamic_block_names());");
        let start = out.find('[').unwrap_or(0);
        serde_json::from_str(&out[start..]).unwrap_or_default()
    });
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    php.iter()
        .filter(|n| {
            rf_blocks::registry::get_block_type(&ctx, n)
                .is_none_or(|bt| bt.render_callback.is_none())
        })
        .cloned()
        .collect()
}

/// The configuration of the reference install (`wp-cmp/wp-config.php`: dev salts,
/// `DISABLE_WP_CRON`, `WP_HTTP_BLOCK_EXTERNAL`, `AUTOMATIC_UPDATER_DISABLED`) on database `db`.
/// The web root is the difftest RustFolio web root when present (it has the generated uploads),
/// else the workspace `web/`.
pub fn test_config(db: &str) -> rf_core::Config {
    let src = std::fs::read_to_string(format!("{PHP_ROOT}/wp-config.php"))
        .expect("wp-cmp wp-config.php")
        .replace("getenv( 'RF_WP_DB' ) ?: 'rf_cmp_php'", &format!("'{db}'"))
        + "\ndefine( 'RUSTFOLIO_BRANDING', false );\n";
    let rs_web = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../rf-difftest/env/state/rs-web"
    ));
    let root = if rs_web.join("wp-content/uploads").is_dir() {
        rs_web
    } else {
        rf_core::testing::web_root()
    };
    rf_core::Config::parse_wp_config(&src, root)
}

/// Build the RustFolio app on `db` with rf-frontend wired in like the integrator will do;
/// blocks named in `mask` render as `''` (`pre_render_block`).
pub fn build_app(db: &str, mask: Arc<std::sync::RwLock<Vec<String>>>) -> Arc<App> {
    let cfg = test_config(db);
    let conn = rf_core::Db::connect(&cfg).expect("db");
    let mut b = AppBuilder::new(cfg, Some(conn));
    rustfolio::boot::register_all_with(&mut b, rf_frontend::register);
    // rustfolio's placeholder front controller registers after the extra crates: replace it
    // again (the integrator removes front.rs), and re-sort the hooks added later.
    b.registry::<rf_core::routes::Routes>()
        .front(Arc::new(rf_frontend::controller::front_controller));
    rf_frontend::order::sort_front_hooks(&mut b.hooks);
    // wp-trackback.php's `wp( array( 'tb' => '1' ) )` (the integrator installs this).
    b.registry::<rf_login::bridges::LoginBridges>()
        .main_query_post_id = Some(Arc::new(
        rf_frontend::controller::trackback_main_query_post_id,
    ));
    b.hooks.add_filter(
        "pre_render_block",
        "rf_test_mask",
        100,
        move |_ctx, v, args| {
            let name = args
                .first()
                .and_then(|b| b.get("blockName"))
                .and_then(|n| n.as_str())
                .unwrap_or("");
            if mask.read().unwrap().iter().any(|m| m == name) {
                serde_json::json!("")
            } else {
                v
            }
        },
    );
    b.hooks
        .add_action("template_redirect", "rf_test_comments", 1000, |ctx, _| {
            rf_test_comments(ctx)
        });
    b.hooks
        .add_action("template_redirect", "rf_test_hooks", 1000, |ctx, _| {
            rf_test_hooks(ctx)
        });
    // `?rf_no_themes=1` (mirrors tests/php/prepend.php): `wp_using_themes` → false.
    b.hooks
        .add_filter("wp_using_themes", "rf_test_no_themes", 10, |ctx, v, _| {
            if ctx.req.get.get("rf_no_themes").is_some() {
                serde_json::json!(false)
            } else {
                v
            }
        });
    b.build()
}

/// `?rf_test_comments=MODE` (mirrors tests/php/prepend.php): print comment-template.php output
/// instead of the page.
fn rf_test_comments(ctx: &rf_core::Ctx) {
    use rf_frontend::comments::*;
    use serde_json::json;
    let Some(mode) = ctx
        .req
        .get
        .get("rf_test_comments")
        .map(rf_core::php::to_php_string)
    else {
        return;
    };
    ctx.echo("<!--rf-test-comments-->\n");
    if mode == "tags" {
        ctx.echo(&format!(
            "{}|{}|{}|{}|{}|{}|{}",
            get_comments_number_text(ctx, None, None, None, 0),
            get_comments_number_text(ctx, Some("none"), Some("one"), Some("% replies"), 0),
            get_comments_link(ctx, 0),
            get_post_reply_link(ctx, &json!({}), 0).unwrap_or_default(),
            get_comment_id_fields(ctx, 0),
            get_cancel_comment_reply_link(ctx, "", 0),
            comment_form_title(
                ctx,
                &rf_l10n::__(ctx, "Leave a Reply", "default"),
                &rf_l10n::__(ctx, "Leave a Reply to %s", "default"),
                true,
                0
            ),
        ));
        ctx.exit(None);
        return;
    }
    comments_template(ctx, "/comments.php", false);
    if mode == "xhtml" {
        let a = json!({"format": "xhtml", "style": "div", "short_ping": true, "echo": false});
        ctx.echo(&wp_list_comments(ctx, &a, None).unwrap_or_default());
        let b = json!({"style": "ol", "max_depth": 2, "reverse_top_level": true, "per_page": 3, "page": 2, "echo": false});
        ctx.echo(&wp_list_comments(ctx, &b, None).unwrap_or_default());
        comment_form(ctx, &json!({"format": "xhtml"}), 0);
    }
    ctx.exit(None);
}

/// `?rf_test_hooks=tag1,tag2` (mirrors tests/php/prepend.php): print `tag priority id` lines
/// of the request's hooks instead of the page.
fn rf_test_hooks(ctx: &rf_core::Ctx) {
    let Some(tags) = ctx
        .req
        .get
        .get("rf_test_hooks")
        .map(rf_core::php::to_php_string)
    else {
        return;
    };
    let mut out = String::new();
    for t in tags.split(',') {
        for (id, p) in ctx.hooks.borrow().callback_ids(t) {
            out.push_str(&format!("{t} {p} {id}\n"));
        }
    }
    ctx.echo(&out);
    ctx.exit(None);
}

/// Set up `db` (fixture + variant), the app and the PHP server; `None` (skip) without MySQL/PHP.
pub fn site(db: &str, v: Variant) -> Option<Site> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: dev MySQL or PHP reference not available");
        return None;
    }
    load_fixture(db);
    apply_variant(db, v);
    let mask_slot = Arc::new(std::sync::RwLock::new(Vec::new()));
    let app = build_app(db, mask_slot.clone());
    let mask = unported_dynamic_blocks(db, &app);
    *mask_slot.write().unwrap() = mask.clone();
    let php = PhpServer::start(db, &mask);
    Some(Site {
        db: db.into(),
        app,
        php,
        mask,
    })
}

impl Site {
    /// The request through RustFolio (bootstrap, route, response assembly, shutdown).
    pub fn rust(&self, r: &Req) -> Out {
        let mut req = Request::get(&r.uri);
        req.method = r.method.clone();
        req.host = HOST.into();
        req.headers.insert("host".into(), HOST.into());
        req.headers.insert(
            "user-agent".into(),
            "Mozilla/5.0 (X11; Linux x86_64) RustFolioTest".into(),
        );
        for (n, v) in &r.headers {
            req.headers.insert(n.to_ascii_lowercase(), v.clone());
        }
        req.cookies = r.cookies.clone();
        if !r.body.is_empty() {
            req.post = rf_core::http::parse_str(&r.body);
            req.body = r.body.as_bytes().to_vec();
            req.headers.insert(
                "content-type".into(),
                "application/x-www-form-urlencoded".into(),
            );
        }
        let ctx = Ctx::new(self.app.clone(), req);
        let result = rustfolio::dispatch::handle(&ctx);
        let mut resp = rustfolio::dispatch::respond(&ctx, result);
        rustfolio::dispatch::shutdown(&ctx, &mut resp);
        Out {
            status: resp.status,
            headers: resp.headers.clone(),
            body: resp.body_str().into_owned(),
        }
    }

    /// The request through PHP WordPress.
    pub fn php(&self, r: &Req) -> Out {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.php.port)).expect("php server");
        s.set_read_timeout(Some(std::time::Duration::from_secs(60)))
            .ok();
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) RustFolioTest\r\nConnection: close\r\n",
            r.method, r.uri
        );
        for (n, v) in &r.headers {
            head.push_str(&format!("{n}: {v}\r\n"));
        }
        if !r.cookies.is_empty() {
            let c: Vec<String> = r.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
            head.push_str(&format!("Cookie: {}\r\n", c.join("; ")));
        }
        if !r.body.is_empty() {
            head.push_str(&format!(
                "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n",
                r.body.len()
            ));
        }
        head.push_str("\r\n");
        head.push_str(&r.body);
        s.write_all(head.as_bytes()).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        parse_http(&raw)
    }

    /// Logged-in cookies for `user_id` (one session, valid on both sides: same DB and salts).
    pub fn login_cookies(&self, user_id: u64) -> IndexMap<String, String> {
        let ctx = Ctx::new(self.app.clone(), Request::get("/"));
        let exp = ctx.time() + 2 * 86400;
        let token = rf_auth::sessions::SessionTokens::get_instance(&ctx, user_id)
            .create(&ctx, exp)
            .expect("session");
        let auth = rf_auth::cookies::wp_generate_auth_cookie(&ctx, user_id, exp, "auth", &token)
            .expect("cookie");
        let li = rf_auth::cookies::wp_generate_auth_cookie(&ctx, user_id, exp, "logged_in", &token)
            .expect("cookie");
        let cc = rf_auth::constants::cookie_constants(&ctx);
        let mut m = IndexMap::new();
        m.insert(cc.auth_cookie.clone(), auth);
        m.insert(cc.logged_in_cookie.clone(), li);
        m
    }

    /// The `wp-postpass_{COOKIEHASH}` cookie wp-login.php?action=postpass sets for
    /// `password` (a portable phpass hash made by PHP).
    pub fn post_password_cookie(&self, password: &str) -> IndexMap<String, String> {
        let out = wp_php(
            &self.db,
            &format!(
                "require_once ABSPATH . WPINC . '/class-phpass.php'; $h = new PasswordHash( 8, true ); echo 'wp-postpass_' . COOKIEHASH . '=' . $h->HashPassword( '{password}' );"
            ),
        );
        let (k, v) = out.trim().split_once('=').expect("postpass cookie");
        IndexMap::from([(k.to_string(), v.to_string())])
    }
}

fn parse_http(raw: &[u8]) -> Out {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut body = raw.get(split + 4..).unwrap_or(&[]).to_vec();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    if headers
        .iter()
        .any(|(n, v)| n.eq_ignore_ascii_case("transfer-encoding") && v.contains("chunked"))
    {
        let mut out = Vec::new();
        let mut rest = &body[..];
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n =
                usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            out.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = &rest[i + 2 + n + 2..];
        }
        body = out;
    }
    Out {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

/// Replace volatile parts so both sides compare byte for byte: nonces (`_wpnonce`,
/// `wp_rest`/`wpApiSettings` nonces, comment form `_wp_unfiltered_html_comment`), the
/// oEmbed `data-secret`, and the `ver=` cache busters of `time()`-versioned assets.
pub fn normalize(s: &str) -> String {
    let mut s = s.to_string();
    let rules: &[(&str, &str)] = &[
        (
            r#"([?&;](?:amp;|#038;)?_wpnonce=)[0-9a-f]{10}"#,
            "${1}NONCE",
        ),
        (r#"("nonce":")[0-9a-f]{10}(")"#, "${1}NONCE${2}"),
        (
            r#"(name="_wp_unfiltered_html_comment(?:_disabled)?" value=")[0-9a-f]{10}"#,
            "${1}NONCE",
        ),
        (r#"(data-secret=(?:"|&quot;))[A-Za-z0-9]{10}"#, "${1}SECRET"),
        (r#"(#\?secret=)[A-Za-z0-9]{10}"#, "${1}SECRET"),
        (r#"(&#038;|&amp;|&|\?)ver=\d{10}"#, "${1}ver=T"),
        // print_embed_sharing_dialog(): `$post->ID . '-' . wp_rand()` element ids.
        (
            r#"(wp-embed-share-(?:tab|description)-(?:wordpress|html)-\d+-)\d+"#,
            "${1}R",
        ),
        // core/image lightbox: `uniqid()` image ids (context, key, interactivity state).
        (r#"(imageId&quot;:&quot;)[0-9a-f]{13}"#, "${1}UNIQID"),
        (r#"(data-wp-key=")[0-9a-f]{13}"#, "${1}UNIQID"),
        (r#""[0-9a-f]{13}"(:\{"uploadedSrc")"#, "\"UNIQID\"${1}"),
    ];
    for (re, rep) in rules {
        s = regex::Regex::new(re)
            .unwrap()
            .replace_all(&s, *rep)
            .into_owned();
    }
    s
}

/// Assert equality, printing the first differing lines; full bodies are written to
/// `$TMPDIR/rf-frontend-diff/`.
#[track_caller]
pub fn assert_same(what: &str, rust: &str, php: &str) {
    if rust == php {
        return;
    }
    let dir = std::env::temp_dir().join("rf-frontend-diff");
    let _ = std::fs::create_dir_all(&dir);
    let name = what.replace(['/', '?', '&', '='], "_");
    let _ = std::fs::write(dir.join(format!("{name}.rust.html")), rust);
    let _ = std::fs::write(dir.join(format!("{name}.php.html")), php);
    panic!(
        "{what}: Rust and PHP differ (full output in {})\n{}",
        dir.display(),
        first_diff(rust, php, 8)
    );
}

/// The first differing lines of two texts.
pub fn first_diff(rust: &str, php: &str, max: usize) -> String {
    let r: Vec<&str> = rust.split('\n').collect();
    let p: Vec<&str> = php.split('\n').collect();
    let mut diff = String::new();
    let mut n = 0;
    for i in 0..r.len().max(p.len()) {
        let (a, b) = (r.get(i).copied(), p.get(i).copied());
        if a != b {
            diff.push_str(&format!(
                "line {}:\n  rust: {:?}\n  php:  {:?}\n",
                i + 1,
                a.map(|x| x.chars().take(300).collect::<String>()),
                b.map(|x| x.chars().take(300).collect::<String>())
            ));
            n += 1;
            if n >= max {
                break;
            }
        }
    }
    diff
}

/// Headers compared between the sides (others such as `Date`, `Host`, `X-Powered-By`,
/// `Connection` come from the web server).
pub const COMPARED_HEADERS: &[&str] = &[
    "content-type",
    "location",
    "x-pingback",
    "link",
    "cache-control",
    "expires",
    "last-modified",
    "etag",
    "x-redirect-by",
    "vary",
];

/// The compared headers of a response, lower-cased names, in order.
pub fn compared_headers(o: &Out) -> Vec<(String, String)> {
    o.headers
        .iter()
        .filter(|(n, _)| COMPARED_HEADERS.contains(&n.to_ascii_lowercase().as_str()))
        .map(|(n, v)| (n.to_ascii_lowercase(), v.clone()))
        .collect()
}

/// Compare status, compared headers and the normalized body of `r` on both sides.
#[track_caller]
pub fn compare(site: &Site, what: &str, r: &Req) -> (Out, Out) {
    let rs = site.rust(r);
    let ph = site.php(r);
    let mut rh = compared_headers(&rs);
    let mut phh = compared_headers(&ph);
    rh.sort();
    phh.sort();
    assert_same(what, &normalize(&rs.body), &normalize(&ph.body));
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rh, phh, "{what}: headers");
    (rs, ph)
}
