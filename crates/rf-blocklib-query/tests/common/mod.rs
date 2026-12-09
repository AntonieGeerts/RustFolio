//! Shared helpers: boot the full RustFolio app (with this crate in the wave-3 slot) on a
//! scratch copy of `wp_ref`, fill it with rich content through the reference PHP WordPress
//! (`wp-php`, same database via `RF_WP_DB`), and render the same block markup on both sides.

#![allow(dead_code)]

use rf_core::{App, Ctx, Request, Value};
use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_PHP).exists() && Command::new("php").arg("-v").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Run PHP inside the reference WordPress on database `db` (as `user`, 0 = logged out).
pub fn php(db: &str, user: u64, code: &str) -> String {
    let mut cmd = Command::new(WP_PHP);
    cmd.arg(code).env("RF_WP_DB", db);
    if user > 0 {
        cmd.env("WP_USER", user.to_string());
    }
    let out = cmd.output().expect("run wp-php");
    if !out.status.success() {
        panic!("wp-php failed: {}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        eprintln!("wp-php stderr: {err}");
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// PHP single-quoted string literal.
pub fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Assert equality, printing a line diff on failure.
#[track_caller]
pub fn assert_same(what: &str, rust: &str, php: &str) {
    if rust == php {
        return;
    }
    let r: Vec<&str> = rust.lines().collect();
    let p: Vec<&str> = php.lines().collect();
    let mut diff = String::new();
    for i in 0..r.len().max(p.len()) {
        let (a, b) = (r.get(i).copied(), p.get(i).copied());
        if a != b {
            diff.push_str(&format!("line {}:\n  rust: {:?}\n  php:  {:?}\n", i + 1, a, b));
        }
    }
    panic!("{what}: Rust and PHP differ\n{diff}\n--- rust ---\n{rust}\n--- php ---\n{php}");
}

/// The rich fixture content (created by PHP): authors, a category tree, tags, sticky,
/// private, password-protected and draft posts, an untitled post, a featured image with
/// attachment metadata, a page. Prints the ids as JSON.
pub const FIXTURE: &str = r#"
$alice = wp_insert_user( array( 'user_login' => 'alice', 'user_pass' => 'x', 'user_email' => 'alice@example.com', 'display_name' => 'Alice Writer', 'role' => 'author', 'description' => 'Alice writes <b>things</b> & more.', 'user_url' => 'https://alice.example' ) );
$bob   = wp_insert_user( array( 'user_login' => 'bob', 'user_pass' => 'x', 'user_email' => 'bob@example.com', 'display_name' => 'Bob', 'role' => 'editor' ) );
$news  = wp_insert_term( 'News', 'category', array( 'description' => 'All the <em>news</em>.' ) )['term_id'];
$local = wp_insert_term( 'Local', 'category', array( 'parent' => $news ) )['term_id'];
$empty = wp_insert_term( 'Empty', 'category' )['term_id'];
$red   = wp_insert_term( 'Red', 'post_tag' )['term_id'];
$blue  = wp_insert_term( 'Blue', 'post_tag' )['term_id'];
$long  = str_repeat( 'Lorem ipsum dolor sit amet, consectetur adipiscing elit. ', 60 );
$mk = function ( $title, $date, $author, $args = array() ) {
	return wp_insert_post( array_merge( array( 'post_title' => $title, 'post_date' => $date, 'post_author' => $author, 'post_status' => 'publish',
		'post_content' => "<!-- wp:paragraph -->\n<p>Content of {$title}.</p>\n<!-- /wp:paragraph -->" ), $args ) );
};
$p1 = $mk( 'First post', '2024-01-05 10:00:00', $alice, array( 'post_excerpt' => 'Manual excerpt', 'post_category' => array( $news ), 'tags_input' => array( 'red' ) ) );
$p2 = $mk( 'Second & <em>post</em>', '2024-01-10 11:00:00', $bob, array( 'post_category' => array( $local ), 'tags_input' => array( 'blue' ),
	'post_content' => "<!-- wp:paragraph -->\n<p>{$long}</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:paragraph -->\n<p>{$long}</p>\n<!-- /wp:paragraph -->" ) );
$p3 = $mk( 'Sticky one', '2024-02-02 09:00:00', 1 );
$p4 = $mk( 'Protected', '2024-02-14 12:00:00', $alice, array( 'post_password' => 'pw' ) );
$p5 = $mk( 'Private thoughts', '2024-02-20 12:00:00', 1, array( 'post_status' => 'private' ) );
$p6 = $mk( 'With image', '2024-03-01 08:30:00', $alice, array( 'post_category' => array( $news ),
	'post_content' => "<!-- wp:paragraph -->\n<p>Has an image <img src=\"http://127.0.0.1:8081/wp-content/uploads/inline.png\" class=\"inline\" alt=\"Inline\" style=\"border:0;\"> here.</p>\n<!-- /wp:paragraph -->" ) );
$p7 = $mk( 'Draft', '2024-03-05 10:00:00', 1, array( 'post_status' => 'draft' ) );
$p8 = $mk( 'Third', '2024-03-10 10:00:00', $bob, array( 'tags_input' => array( 'red', 'blue' ), 'post_excerpt' => '',
	'post_content' => "<!-- wp:paragraph -->\n<p>Third <img src='http://127.0.0.1:8081/wp-content/uploads/first.png' alt=\"First &amp; only\" width=\"10\" style=\"color:red;\" data-x> image.</p>\n<!-- /wp:paragraph -->" ) );
$p9 = $mk( '', '2024-03-15 10:00:00', 1 );
$page = wp_insert_post( array( 'post_type' => 'page', 'post_title' => 'About', 'post_status' => 'publish', 'post_date' => '2024-01-01 00:00:00', 'post_author' => 1, 'post_content' => 'About page' ) );
update_option( 'sticky_posts', array( $p3 ) );
$att = wp_insert_attachment( array( 'post_mime_type' => 'image/jpeg', 'post_title' => 'Pic', 'post_status' => 'inherit', 'post_date' => '2024-03-01 08:00:00', 'post_excerpt' => '', 'post_content' => '' ), '2024/03/pic.jpg', $p6 );
update_post_meta( $att, '_wp_attachment_image_alt', 'A picture' );
update_post_meta( $att, '_wp_attachment_metadata', array( 'width' => 1200, 'height' => 800, 'file' => '2024/03/pic.jpg', 'filesize' => 12345,
	'sizes' => array(
		'thumbnail' => array( 'file' => 'pic-150x150.jpg', 'width' => 150, 'height' => 150, 'mime-type' => 'image/jpeg', 'filesize' => 100 ),
		'medium' => array( 'file' => 'pic-300x200.jpg', 'width' => 300, 'height' => 200, 'mime-type' => 'image/jpeg', 'filesize' => 200 ),
		'medium_large' => array( 'file' => 'pic-768x512.jpg', 'width' => 768, 'height' => 512, 'mime-type' => 'image/jpeg', 'filesize' => 300 ),
		'large' => array( 'file' => 'pic-1024x683.jpg', 'width' => 1024, 'height' => 683, 'mime-type' => 'image/jpeg', 'filesize' => 400 ),
	),
	'image_meta' => array( 'aperture' => '0', 'credit' => '', 'camera' => '', 'caption' => '', 'created_timestamp' => '0', 'copyright' => '', 'focal_length' => '0', 'iso' => '0', 'shutter_speed' => '0', 'title' => '', 'orientation' => '0', 'keywords' => array() ) ) );
set_post_thumbnail( $p6, $att );
set_post_thumbnail( $p1, $att );
$c1 = wp_insert_comment( array( 'comment_post_ID' => $p1, 'comment_author' => 'Carol <b>C</b>', 'comment_author_email' => 'carol@example.com', 'comment_author_url' => 'https://carol.example', 'comment_content' => 'Nice', 'comment_approved' => 1, 'comment_date' => '2024-01-06 10:00:00' ) );
$c2 = wp_insert_comment( array( 'comment_post_ID' => $p1, 'comment_author' => 'Dan', 'comment_author_email' => '', 'comment_author_url' => '', 'comment_content' => 'Hi', 'comment_approved' => 1, 'comment_date' => '2024-01-07 10:00:00', 'user_id' => $alice ) );
echo json_encode( compact( 'c1', 'c2', 'alice', 'bob', 'news', 'local', 'empty', 'red', 'blue', 'p1', 'p2', 'p3', 'p4', 'p5', 'p6', 'p7', 'p8', 'p9', 'page', 'att' ) );
"#;

/// The shared fixture: the app and the ids (`{alice}` … placeholders).
pub struct Fixture {
    pub db: String,
    pub app: Arc<App>,
    pub ids: HashMap<String, u64>,
}

impl Fixture {
    /// Boot the app on a fresh copy `db` and create the content. `None` = skip.
    pub fn new(db: &str) -> Option<Fixture> {
        Self::new_with(db, "")
    }

    /// [`Self::new`] with PHP `setup` code (theme switch, permalinks, extra content …) run on
    /// the copy before the content fixture and before the Rust app is built (the app caches
    /// theme and rewrite state at boot). `setup` may add ids to the printed JSON through
    /// `$GLOBALS['rf_extra_ids']`.
    pub fn new_with(db: &str, setup: &str) -> Option<Fixture> {
        if !db_available() {
            eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
            return None;
        }
        if !php_available() {
            eprintln!("SKIP: php / wp-php not available");
            return None;
        }
        let mut b = rf_core::testing::test_builder(db);
        let code = FIXTURE.replace("echo json_encode( compact(", &format!("{setup}\necho json_encode( ( $GLOBALS['rf_extra_ids'] ?? array() ) + compact("));
        let out = php(db, 0, &code);
        rustfolio::boot::register_all_with(&mut b, rf_blocklib_query::register);
        let app = b.build();
        let v: Value = serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("fixture output {out:?}: {e}"));
        let ids = v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap())).collect();
        Some(Fixture { db: db.into(), app, ids })
    }

    /// Replace `{name}` placeholders with fixture ids.
    pub fn fill(&self, s: &str) -> String {
        let mut out = s.to_string();
        for (k, v) in &self.ids {
            out = out.replace(&format!("{{{k}}}"), &v.to_string());
        }
        out
    }

    /// A front-end context for `path` after `wp()` (and `the_post()` on singular views,
    /// like `get_the_block_template_html()`).
    pub fn ctx(&self, path: &str, user: u64) -> Ctx {
        let ctx = Ctx::new(self.app.clone(), Request::get(path));
        rustfolio::bootstrap::bootstrap(&ctx, "index.php").expect("bootstrap");
        if user > 0 {
            // wp-php: wp_set_current_user() after wp-load.php.
            rf_models::users::wp_set_current_user(&ctx, user);
        }
        rustfolio::front::wp(&ctx).expect("wp()");
        if rf_query::conditionals::is_singular(&ctx, &Value::Null) && rf_query::conditionals::have_posts(&ctx) {
            rf_query::conditionals::the_post(&ctx);
        }
        ctx
    }

    /// Render `markup` for request `path` in Rust.
    pub fn rust(&self, path: &str, user: u64, markup: &str) -> String {
        self.rust_with(path, user, |_| {}, markup)
    }

    /// [`Self::rust`] with request-time `setup` (hooks) before rendering.
    pub fn rust_with(&self, path: &str, user: u64, setup: impl Fn(&Ctx), markup: &str) -> String {
        let ctx = self.ctx(&self.fill(path), user);
        setup(&ctx);
        rf_blocks::do_blocks(&ctx, &self.fill(markup))
    }

    /// Render `markup` for request `path` in PHP (`setup` runs before `wp()`).
    pub fn php(&self, path: &str, user: u64, setup: &str, markup: &str) -> String {
        let qs = path.split_once('?').map(|(_, q)| q).unwrap_or("");
        let code = format!(
            "$_SERVER['REQUEST_URI'] = {uri}; parse_str( {qs}, $_GET ); $_REQUEST = $_GET; {setup}
            wp();
            if ( is_singular() && have_posts() ) {{ the_post(); }}
            echo do_blocks( {markup} );",
            uri = php_str(&self.fill(path)),
            qs = php_str(&self.fill(qs)),
            markup = php_str(&self.fill(markup)),
        );
        php(&self.db, user, &code)
    }

    /// Render on both sides and compare byte for byte.
    #[track_caller]
    pub fn check(&self, what: &str, path: &str, markup: &str) -> String {
        self.check_as(what, path, 0, markup)
    }

    #[track_caller]
    pub fn check_as(&self, what: &str, path: &str, user: u64, markup: &str) -> String {
        let path = &self.fill(path);
        let rust = self.rust(path, user, markup);
        let php = self.php(path, user, "", markup);
        if std::env::var("RF_BQ_DUMP").is_ok() {
            eprintln!("===== {what} ({path})\n{rust}");
        }
        assert_same(what, &rust, &php);
        rust
    }
}

/// A one-shot local HTTP server for feeds (no network access in tests).
pub fn feed_server() -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let req = String::from_utf8_lossy(&buf).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, ctype, body) = match path.as_str() {
                "/feed.xml" => ("200 OK", "application/rss+xml; charset=UTF-8", RSS_FEED.to_string()),
                "/atom.xml" => ("200 OK", "application/atom+xml; charset=UTF-8", ATOM_FEED.to_string()),
                "/page.html" => ("200 OK", "text/html; charset=UTF-8", "<!DOCTYPE html><html><head><link rel=\"stylesheet alternate\" type=\"application/rss+xml\" href=\"/nope.xml\"><link rel=\"alternate\" type=\"application/rss+xml\" title=\"Feed\" href=\"atom.xml\"></head><body><a rel=\"feed\" href=\"/feed.xml\">feed</a></body></html>".to_string()),
                "/nofeed.html" => ("200 OK", "text/html; charset=UTF-8", "<!DOCTYPE html><html><head><title>x</title></head><body><a href=\"/feed.xml\">feed</a></body></html>".to_string()),
                "/plain.txt" => ("200 OK", "text/plain", "hello".to_string()),
                "/notafeed.xml" => ("200 OK", "application/xml", "<?xml version=\"1.0\"?><foo><bar/></foo>".to_string()),
                "/emptybody.xml" => ("200 OK", "application/rss+xml", String::new()),
                "/redirect" => ("302 Found\r\nLocation: /feed.xml", "text/plain", String::new()),
                "/broken.xml" => ("200 OK", "application/rss+xml; charset=UTF-8", "<rss><channel><item><title>x</item></rss>".to_string()),
                "/empty.xml" => ("200 OK", "application/rss+xml; charset=UTF-8", "<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>E</title></channel></rss>".to_string()),
                _ => ("404 Not Found", "text/plain", "nope".to_string()),
            };
            let resp = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = s.write_all(resp.as_bytes());
        }
    });
    port
}

pub const RSS_FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
<channel><title>Local feed</title><link>http://example.org/</link><description>Feed</description>
<item><title>Older &amp; wiser</title><link>http://example.org/older</link><pubDate>Mon, 01 Jan 2024 10:00:00 +0000</pubDate><dc:creator>Ann &lt;b&gt;</dc:creator><description><![CDATA[<p>One two three four five six seven eight nine ten eleven twelve.</p>]]></description></item>
<item><title>Newest item</title><link>http://example.org/newest?a=1&amp;b=2</link><pubDate>Wed, 03 Jan 2024 10:00:00 +0000</pubDate><description>Short [...]</description></item>
<item><title></title><link>http://example.org/untitled</link><pubDate>Tue, 02 Jan 2024 10:00:00 +0000</pubDate><dc:creator>Zed</dc:creator></item>
</channel></rss>"#;

pub const ATOM_FEED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title>Atom</title><id>urn:x</id><updated>2024-01-02T00:00:00Z</updated>
<entry><title>Atom one</title><link rel="alternate" href="http://example.org/a1"/><id>urn:a1</id><updated>2024-01-01T00:00:00Z</updated><author><name>Bea</name></author><summary>Atom summary text</summary></entry>
<entry><title>Atom two</title><link href="http://example.org/a2"/><id>urn:a2</id><updated>2024-01-02T00:00:00Z</updated><author><name>Cy</name></author><summary>Second</summary></entry>
</feed>"#;

