//! Differential test harness for rf-feeds.
//!
//! * PHP side: the reference WordPress (`reference/wp-eval`) served by `php -S` on a free
//!   random port with `tests/php/router.php` (pretty permalinks like Apache) and
//!   `tests/php/prepend.php` (no cron / external HTTP), on its own scratch copy of `wp_ref`
//!   (`RF_WP_DB`).
//! * Rust side: the full application (`rustfolio::boot::register_all_with(…,
//!   rf_feeds::register)`) on another scratch copy, requests through
//!   `rustfolio::dispatch::dispatch`. `rustfolio::front` still answers feeds / templates with
//!   a placeholder (rf-frontend is built in parallel), so the test replaces `Routes::front`
//!   with a minimal `template-loader.php` ([`test_front`]): feeds through
//!   [`rf_feeds::templates::feed_response`], embeds through rf-media's theme-compat parts.
//!
//! Both copies are seeded with the same PHP code (explicit dates everywhere, so outputs are
//! deterministic) before either side runs. Neither `wp_ref` nor `wp_eval` is written.

#![allow(dead_code)]

use rf_core::hooks::{apply_filters_bool, do_action};
use rf_core::http::{Request, Response};
use rf_core::routes::Routes;
use rf_core::{App, Ctx, RfResult};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";
pub const HOST: &str = "127.0.0.1:8081";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        Duration::from_millis(300),
    )
    .is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(&format!("{WP_EVAL}/wp-load.php")).exists()
        && std::path::Path::new(WP_PHP).exists()
        && Command::new("php")
            .arg("-v")
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// Run PHP code in the reference WordPress against database `db`: the `wp-php` oracle's
/// bootstrap, with `DISABLE_WP_CRON` / `WP_HTTP_BLOCK_EXTERNAL` defined before WordPress
/// loads. (`wp-php` itself runs `_wp_cron()` on `wp_loaded`, and a copy of wp_ref has due
/// events and the site URL of the pristine :8081 server, so it would POST
/// `/wp-cron.php` there.)
pub fn wp_php(db: &str, code: &str) -> String {
    const BOOT: &str = r#"
$_SERVER["HTTP_HOST"]="127.0.0.1:8082"; $_SERVER["REQUEST_URI"]="/"; $_SERVER["SERVER_NAME"]="127.0.0.1";
define("DISABLE_WP_CRON", true); define("WP_HTTP_BLOCK_EXTERNAL", true); define("WP_USE_THEMES", false);
require "/var/www/wprust/reference/wp-eval/wp-load.php";
eval($argv[1]);"#;
    let out = Command::new("php")
        .args(["-d", "display_errors=stderr", "-r", BOOT, "--", code])
        .env("RF_WP_DB", db)
        .output()
        .expect("php");
    assert!(
        out.status.success(),
        "wp-php failed: {}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The `php -S` reference server (killed on drop, by pid).
pub struct PhpServer {
    child: Child,
    pub port: u16,
}

impl PhpServer {
    fn start(db: &str) -> Option<PhpServer> {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
            l.local_addr().ok()?.port()
        };
        let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
        let router = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/router.php");
        let child = Command::new("php")
            .args([
                "-d",
                &format!("auto_prepend_file={prepend}"),
                "-d",
                "display_errors=0",
                "-d",
                "log_errors=0",
                "-S",
            ])
            .arg(format!("127.0.0.1:{port}"))
            .args(["-t", WP_EVAL, router])
            .env("RF_WP_DB", db)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut s = PhpServer { child, port };
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = s.child.kill();
        let _ = s.child.wait();
        None
    }

    pub fn request(&self, r: &Req) -> Res {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let url = format!("http://127.0.0.1:{}{}", self.port, r.path);
        let mut q = agent.get(&url).header("Host", HOST);
        for (k, v) in &r.headers {
            q = q.header(k.as_str(), v.as_str());
        }
        let mut resp = q.call().expect("php request");
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .unwrap_or_default();
        Res {
            status,
            headers,
            body,
        }
    }
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A GET request (path + query) with optional extra headers.
#[derive(Clone)]
pub struct Req {
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl Req {
    pub fn get(path: &str) -> Req {
        Req {
            path: path.into(),
            headers: Vec::new(),
        }
    }
    pub fn with_header(mut self, name: &str, value: &str) -> Req {
        self.headers.push((name.into(), value.into()));
        self
    }
}

#[derive(Debug)]
pub struct Res {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Res {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// `template-loader.php` for the tests (see the module docs).
pub fn test_front(ctx: &Ctx) -> RfResult<Response> {
    rustfolio::front::wp(ctx)?;
    // `is_admin_bar_showing()` is false for embeds; rf-admin cannot see the main query, so
    // the front controller fixes it before `template_redirect` (as rf-frontend does).
    if rf_query::conditionals::is_embed(ctx) {
        rf_admin::admin_bar::show_admin_bar(ctx, false);
    }
    do_action(ctx, "template_redirect", &[]);
    ctx.check_exit()?;
    if ctx.req.method == "HEAD" && apply_filters_bool(ctx, "exit_on_http_head", true, &[]) {
        ctx.exit(None);
        ctx.check_exit()?;
    }
    use rf_query::conditionals as cond;
    if cond::is_robots(ctx) {
        return rf_login::robots::robots_response(ctx);
    }
    if cond::is_feed(ctx, &rf_core::Value::Null) {
        return rf_feeds::templates::feed_response(ctx);
    }
    if cond::is_embed(ctx) {
        // wp-includes/theme-compat/embed.php (twentytwentyfive has no embed template).
        use rf_media::embed_template as et;
        et::header_embed(ctx);
        if cond::have_posts(ctx) {
            while cond::have_posts(ctx) {
                cond::the_post(ctx);
                et::embed_content(ctx);
            }
        } else {
            et::embed_404(ctx);
        }
        et::footer_embed(ctx);
        let mut r = Response::new(200);
        r.body = ctx.take_output().into_bytes();
        return Ok(r);
    }
    Ok(rustfolio::dispatch::placeholder(ctx))
}

/// Both sides: a PHP server on `<name>_php` and the Rust app on `<name>_rs`, each a fresh
/// copy of `wp_ref` seeded with `seed` (PHP code run through `wp-php`). `None` = skip.
pub fn pair(name: &str, seed: &str) -> Option<(PhpServer, Arc<App>)> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: MySQL (127.0.0.1:3307) or php / {WP_EVAL} not available");
        return None;
    }
    let php_db = format!("{name}_php");
    let rs_db = format!("{name}_rs");
    drop(rf_core::testing::test_builder(&php_db));
    let mut b = rf_core::testing::test_builder(&rs_db);
    if !seed.is_empty() {
        for db in [&php_db, &rs_db] {
            let out = wp_php(db, seed);
            assert!(out.ends_with("ok"), "seed failed on {db}: {out}");
        }
    }
    rustfolio::boot::register_all_with(&mut b, rf_feeds::register);
    b.registry::<Routes>().front(Arc::new(test_front));
    // Same test switch as tests/php/prepend.php: `X-RF-Max-Urls: N`.
    b.hooks.add_filter(
        "wp_sitemaps_max_urls",
        "rf_test_max_urls",
        10,
        |ctx, v, _| match ctx
            .req
            .headers
            .get("x-rf-max-urls")
            .and_then(|h| h.parse::<i64>().ok())
        {
            Some(n) if n > 0 => rf_core::Value::from(n),
            _ => v,
        },
    );
    for c in [
        "DISABLE_WP_CRON",
        "WP_HTTP_BLOCK_EXTERNAL",
        "AUTOMATIC_UPDATER_DISABLED",
    ] {
        b.cfg.constants.insert(c.into(), "true".into());
    }
    let app = b.build();
    let php = PhpServer::start(&php_db)?;
    Some((php, app))
}

/// The Rust side of [`PhpServer::request`].
pub fn rust_request(app: &Arc<App>, r: &Req) -> Res {
    let mut req = Request::get(&r.path);
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    for (k, v) in &r.headers {
        req.headers.insert(k.to_ascii_lowercase(), v.clone());
        if k.eq_ignore_ascii_case("cookie") {
            for pair in v.split(';') {
                if let Some((n, val)) = pair.trim().split_once('=') {
                    req.cookies
                        .insert(n.to_string(), rf_core::util::urldecode(val));
                }
            }
        }
    }
    let resp: Response = rustfolio::dispatch::dispatch(app.clone(), req);
    Res {
        status: resp.status,
        body: String::from_utf8_lossy(&resp.body).into_owned(),
        headers: resp.headers,
    }
}

/// The only normalization: random values PHP draws per request (`wp_generate_password( 10,
/// false )` embed secrets, `mt_rand()` ids of the embed share dialog). Feeds and sitemaps
/// have no volatile parts (every seeded date is explicit) and are compared unmodified.
pub fn normalize(s: &str) -> String {
    let rules: &[(&str, &str)] = &[
        (
            r"(data-secret=(?:\\?\x22|&quot;)|secret=)[A-Za-z0-9]{10}",
            "${1}SECRET",
        ),
        (
            r"(wp-embed-share-(?:tab|description)-(?:wordpress|html)-\d+-)\d+",
            "${1}RAND",
        ),
    ];
    let mut s = s.to_string();
    for (re, rep) in rules {
        s = regex::Regex::new(re)
            .unwrap()
            .replace_all(&s, *rep)
            .into_owned();
    }
    s
}

/// Assert byte equality (after [`normalize`]), printing the first differing lines. `RF_FEEDS_DUMP=<dir>` writes
/// both bodies for inspection.
#[track_caller]
pub fn assert_same(what: &str, php: &str, rust: &str) {
    let (php, rust) = (&normalize(php), &normalize(rust));
    if php == rust {
        return;
    }
    if let Ok(dir) = std::env::var("RF_FEEDS_DUMP") {
        let slug: String = what
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let _ = std::fs::write(format!("{dir}/{slug}.php.txt"), php);
        let _ = std::fs::write(format!("{dir}/{slug}.rust.txt"), rust);
    }
    let al: Vec<&str> = php.split('\n').collect();
    let bl: Vec<&str> = rust.split('\n').collect();
    let n = al.iter().zip(bl.iter()).take_while(|(x, y)| x == y).count();
    let lo = n.saturating_sub(3);
    panic!(
        "{what}: outputs differ at line {} (php {} lines, rust {} lines)\n--- php\n{}\n--- rust\n{}\n",
        n + 1,
        al.len(),
        bl.len(),
        al[lo..(n + 3).min(al.len())].join("\n"),
        bl[lo..(n + 3).min(bl.len())].join("\n"),
    );
}

/// Headers compared between both sides (when PHP sends them).
pub const COMPARED_HEADERS: &[&str] = &[
    "content-type",
    "last-modified",
    "etag",
    "x-wp-embed",
    "location",
    "x-robots-tag",
];

/// Compare status, the [`COMPARED_HEADERS`] and the body of `path`.
#[track_caller]
pub fn compare(php: &PhpServer, app: &Arc<App>, r: &Req) -> (Res, Res) {
    compare_reqs(php, app, r, r)
}

/// [`compare`] with a different request per side (e.g. each side's own login cookie).
#[track_caller]
pub fn compare_reqs(php: &PhpServer, app: &Arc<App>, pr: &Req, rr: &Req) -> (Res, Res) {
    let p = php.request(pr);
    let x = rust_request(app, rr);
    let what = pr.path.clone();
    assert_eq!(
        p.status, x.status,
        "{what}: status\n--- php body\n{:.600}\n--- rust body\n{:.600}",
        p.body, x.body
    );
    for h in COMPARED_HEADERS {
        // Known deviation outside rf-feeds: on a `redirect_canonical()` redirect PHP keeps
        // the feed Content-Type sent by `WP::send_headers()`; RustFolio's exit response is
        // `text/html` (see the crate report). Redirect bodies are empty on both sides.
        if (300..400).contains(&p.status) && *h == "content-type" {
            continue;
        }
        let norm = |v: Option<&str>| v.map(|s| s.replace(' ', "").to_ascii_lowercase());
        assert_eq!(
            norm(p.header(h)),
            norm(x.header(h)),
            "{what}: header {h}\n--- rust body\n{:.800}",
            x.body
        );
    }
    assert_same(&what, &p.body, &x.body);
    (p, x)
}

/// Switch both databases to pretty permalinks (`/%postname%/`).
pub fn pretty_permalinks(name: &str) {
    for db in [format!("{name}_php"), format!("{name}_rs")] {
        let out = wp_php(
            &db,
            "update_option( 'permalink_structure', '/%postname%/' ); flush_rewrite_rules( false ); echo 'ok';",
        );
        assert_eq!(out, "ok");
    }
}

/// Run the same PHP code on both databases.
pub fn on_both(name: &str, code: &str) {
    for db in [format!("{name}_php"), format!("{name}_rs")] {
        let out = wp_php(&db, code);
        assert!(out.ends_with("ok"), "{db}: {out}");
    }
}

/// Seed data shared by the tests: an author with a quoted display name, a category, tags,
/// posts with special characters / `]]>` / emoji / a `<!--more-->` / enclosures, a
/// password-protected post, a private post, a post with an excerpt, a child page and
/// threaded comments plus a pingback. Every date is explicit.
pub const SEED: &str = r#"
$u = wp_insert_user( array( 'user_login' => 'editor1', 'user_pass' => 'pw-editor1', 'role' => 'author', 'display_name' => 'Ed & "Itor"', 'user_email' => 'ed@example.com', 'user_registered' => '2024-01-01 00:00:00' ) );
$cat = wp_insert_term( 'News & Views', 'category', array( 'slug' => 'news' ) );
$sub = wp_insert_term( 'Sub <Cat>', 'category', array( 'slug' => 'sub', 'parent' => $cat['term_id'] ) );
wp_insert_term( 'Tag One', 'post_tag', array( 'slug' => 'foo' ) );
$d = function ( $s ) { return array( 'post_date' => $s, 'post_date_gmt' => $s ); };
$p2 = wp_insert_post( array_merge( $d( '2024-03-01 10:00:00' ), array(
	'post_title' => 'Second & "quoted" <b>post</b>',
	'post_content' => "<!-- wp:paragraph -->\n<p>Para with ]]> and &amp; entity é ü 😀 &hellip;</p>\n<!-- /wp:paragraph -->\n\n<!--more-->\n\n<!-- wp:paragraph -->\n<p>After the more tag.</p>\n<!-- /wp:paragraph -->",
	'post_status' => 'publish', 'post_author' => $u,
	'post_category' => array( $cat['term_id'], $sub['term_id'] ), 'tags_input' => array( 'foo', 'bar baz' ),
) ) );
add_post_meta( $p2, 'enclosure', "https://example.com/a.mp3\n12345\naudio/mpeg" );
add_post_meta( $p2, 'enclosure', "https://example.com/b%20c.mp4\n999\nvideo/mp4\n" );
$p3 = wp_insert_post( array_merge( $d( '2024-04-01 08:30:00' ), array( 'post_title' => 'Protected', 'post_content' => 'Secret text', 'post_status' => 'publish', 'post_password' => 'pw', 'post_author' => 1 ) ) );
wp_insert_post( array_merge( $d( '2024-04-02 08:30:00' ), array( 'post_title' => 'Private one', 'post_content' => 'Hidden', 'post_status' => 'private', 'post_author' => 1 ) ) );
$p5 = wp_insert_post( array_merge( $d( '2024-05-01 12:00:00' ), array( 'post_title' => 'With excerpt', 'post_content' => "Plain <em>content</em>\n\nSecond paragraph with a link https://example.org/x?a=1&b=2", 'post_excerpt' => 'Hand-written excerpt & more', 'post_status' => 'publish', 'post_author' => 1, 'tags_input' => array( 'foo' ) ) ) );
wp_insert_post( array_merge( $d( '2024-02-01 09:00:00' ), array( 'post_title' => 'Child page', 'post_content' => 'Child', 'post_status' => 'publish', 'post_type' => 'page', 'post_parent' => 2, 'post_author' => $u ) ) );
$c = function ( $post, $date, $extra ) { return wp_insert_comment( array_merge( array( 'comment_post_ID' => $post, 'comment_date' => $date, 'comment_date_gmt' => $date, 'comment_approved' => 1, 'comment_author_email' => 'v@example.com', 'comment_author_url' => 'https://visitor.example' ), $extra ) ); };
$c1 = $c( $p2, '2024-03-02 11:00:00', array( 'comment_author' => 'Visitor <x> & co', 'comment_content' => "First <strong>comment</strong> & stuff ]]>\n\nSecond line" ) );
$c( $p2, '2024-03-03 12:00:00', array( 'comment_author' => 'Ed', 'user_id' => $u, 'comment_parent' => $c1, 'comment_content' => 'A reply' ) );
$c( $p2, '2024-03-04 13:00:00', array( 'comment_author' => 'Pinger', 'comment_type' => 'pingback', 'comment_content' => 'Ping body' ) );
$c( $p3, '2024-04-03 13:00:00', array( 'comment_author' => 'Someone', 'comment_content' => 'On a protected post' ) );
$c( $p5, '2024-05-02 10:00:00', array( 'comment_author' => 'Late', 'comment_content' => 'Newest comment' ) );
$c( $p5, '2024-05-03 10:00:00', array( 'comment_author' => 'Spam', 'comment_approved' => 'spam', 'comment_content' => 'Spam!' ) );
echo 'ok';
"#;

/// A logged-in administrator on database `db`: `(Cookie header, wp_rest nonce)` (session
/// token, auth cookie and nonce created in that database; both sides share the salts).
pub fn admin_login(db: &str) -> (String, String) {
    let out = wp_php(
        db,
        "$exp = time() + 86400; $tok = WP_Session_Tokens::get_instance( 1 )->create( $exp ); \
         $c = wp_generate_auth_cookie( 1, $exp, 'logged_in', $tok ); $_COOKIE[ LOGGED_IN_COOKIE ] = $c; \
         wp_set_current_user( 1 ); echo LOGGED_IN_COOKIE . '=' . rawurlencode( $c ) . \"\\n\" . wp_create_nonce( 'wp_rest' );",
    );
    let (cookie, nonce) = out.split_once('\n').expect("cookie + nonce");
    (cookie.to_string(), nonce.trim().to_string())
}

/// More seed data for the edge-case suites (run after [`SEED`]): an author URL, a sticky
/// post, a post with closed comments and no content, an untitled post with shortcodes /
/// scripts / a bare URL, a paginated (`<!--nextpage-->`) post, a post with a custom
/// `<!--more-->` text, a site icon attachment (with a 32px size) and comments on a post
/// whose comments are closed.
pub const SEED_EXTRA: &str = r#"
$u = get_user_by( 'login', 'editor1' )->ID;
wp_update_user( array( 'ID' => $u, 'user_url' => 'https://ed.example/a?b=1&c=2' ) );
$d = function ( $s ) { return array( 'post_date' => $s, 'post_date_gmt' => $s ); };
$s = wp_insert_post( array_merge( $d( '2023-12-01 00:00:00' ), array( 'post_title' => 'Sticky old', 'post_content' => 'Sticky body', 'post_status' => 'publish', 'post_author' => 1 ) ) );
stick_post( $s );
$cl = wp_insert_post( array_merge( $d( '2024-06-01 00:00:00' ), array( 'post_title' => 'Closed comments', 'post_content' => '', 'post_status' => 'publish', 'comment_status' => 'closed', 'ping_status' => 'closed', 'post_author' => $u ) ) );
wp_insert_post( array_merge( $d( '2024-06-02 00:00:00' ), array( 'post_title' => '', 'post_content' => "Inline [caption id=\"\" align=\"alignnone\" width=\"300\"]<img src=\"https://example.com/i.png\" width=\"300\" height=\"200\" /> Cap &amp; tion[/caption]\n\n<script>alert(1)</script>\n\nSee https://example.com/page?x=1&y=2 now.", 'post_status' => 'publish', 'post_author' => 1 ) ) );
wp_insert_post( array_merge( $d( '2024-06-03 00:00:00' ), array( 'post_title' => 'Paged post', 'post_content' => "Page one text\n<!--nextpage-->\nPage two text", 'post_status' => 'publish', 'post_author' => $u, 'tags_input' => array( 'Tag One', 'foo', 'Ünïcode & tag' ) ) ) );
wp_insert_post( array_merge( $d( '2024-06-04 00:00:00' ), array( 'post_title' => 'Custom more', 'post_content' => "Intro text that is long enough.\n<!--more Read the rest &raquo;-->\nRest of it.", 'post_status' => 'publish', 'post_author' => 1 ) ) );
$a = wp_insert_attachment( array_merge( $d( '2024-01-05 00:00:00' ), array( 'post_title' => 'icon', 'post_mime_type' => 'image/png', 'post_status' => 'inherit', 'post_content' => '' ) ), '2024/01/icon.png' );
wp_update_attachment_metadata( $a, array( 'width' => 512, 'height' => 512, 'file' => '2024/01/icon.png', 'sizes' => array( 'site_icon-32' => array( 'file' => 'icon-32x32.png', 'width' => 32, 'height' => 32, 'mime-type' => 'image/png' ) ) ) );
$c = function ( $post, $date, $extra ) { return wp_insert_comment( array_merge( array( 'comment_post_ID' => $post, 'comment_date' => $date, 'comment_date_gmt' => $date, 'comment_approved' => 1, 'comment_author_email' => 'w@example.com', 'comment_author_url' => '' ), $extra ) ); };
$c( $cl, '2024-06-05 10:00:00', array( 'comment_author' => '', 'comment_content' => 'Anonymous on closed <a href="https://x.example/">link</a>' ) );
$c( $s, '2024-06-06 10:00:00', array( 'comment_author' => 'Mallory', 'comment_content' => '<script>bad()</script> ok :) <b>bold</b>' ) );
echo 'ok';
"#;
