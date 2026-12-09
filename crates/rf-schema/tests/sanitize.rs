//! rf-schema's self-contained formatting ports compared with WordPress (`wp-php`):
//! `sanitize_user()`, `sanitize_title()`, `remove_accents()`, `esc_url()`, `sanitize_url()`,
//! `sanitize_email()` and `sanitize_option()` for the options install writes.
//! Skipped when PHP is unavailable.

mod common;

use base64::Engine;
use common::*;
use rf_core::{Ctx, Value, json};
use rf_schema::sanitize;

const INPUTS: &[&str] = &[
    "admin",
    "Jösé Ñandú",
    "  John   Doe  ",
    "o'brien & sons",
    "<b>bold</b> user",
    "user%20name",
    "a&amp;b &copy; c",
    "Ærøskøbing straße",
    "Đorđe Œuvre ŀl",
    "tab\there\nnew\u{a0}nbsp",
    "émoji 😀 test",
    "Hello — World – “quoted” …",
    "100% sure/not.sure",
    "über-cool_name@example.com",
    "<script>alert(1)</script>x",
    "Ελληνικά Кириллица",
];

const URLS: &[&str] = &[
    "http://example.com/a b?x=1&y='2'",
    "example.com/path",
    "https://wordpress.org/",
    "javascript:alert(1)",
    "«https://wordpress.org/»",
    "Ühttps://x.org",
    "feed:http://example.com/feed",
    "mailto:a@b.c?subject=%0Ahi",
    "/relative/path?q=[1]",
    "http://example.com/[x]?a=[b]",
    "http://ex%0d%0aample.com",
    "index.php?p=1",
    "#anchor",
    "http;//typo.com",
    "&#106;avascript:alert(1)",
    "  http://lead.space/ ",
    "http://example.com/?a=1&amp;b=2&#039;",
    "tel:+123",
    "xyz:abc",
];

fn rust_results(ctx: &Ctx) -> Value {
    let mut users = Vec::new();
    let mut users_loose = Vec::new();
    let mut titles = Vec::new();
    let mut titles_query = Vec::new();
    let mut accents = Vec::new();
    for s in INPUTS {
        users.push(json!(sanitize::sanitize_user(ctx, s, true)));
        users_loose.push(json!(sanitize::sanitize_user(ctx, s, false)));
        titles.push(json!(sanitize::sanitize_title(ctx, s)));
        titles_query.push(json!(sanitize::sanitize_title_ctx(
            ctx, s, "fallback", "query"
        )));
        accents.push(json!(sanitize::remove_accents(ctx, s, "")));
    }
    let mut esc = Vec::new();
    let mut db = Vec::new();
    for u in URLS {
        esc.push(json!(sanitize::esc_url(ctx, u)));
        db.push(json!(sanitize::sanitize_url(ctx, u)));
    }
    let de: Vec<Value> = ["Äpfel Öl Übel ß", "Ærø Åse"]
        .iter()
        .map(|s| json!(sanitize::remove_accents(ctx, s, "de_DE")))
        .collect();
    let da: Vec<Value> = ["Äpfel Öl Übel ß", "Ærø Åse"]
        .iter()
        .map(|s| json!(sanitize::remove_accents(ctx, s, "da_DK")))
        .collect();
    let opts = json!({
        "blogname": sanitize::sanitize_option(ctx, "blogname", json!("Tom & Jerry's <b>\"Blog\"</b> &amp; &copy;")),
        "date_format": sanitize::sanitize_option(ctx, "date_format", json!("<i>j</i> F & Y &amp; &bogus; &#0065; &#x0041;")),
        "ping_sites": sanitize::sanitize_option(ctx, "ping_sites", json!(" http://a.com \n\n0\nb.com/x y\njavascript:x\n")),
        "posts_per_page": sanitize::sanitize_option(ctx, "posts_per_page", json!("-5")),
        "start_of_week": sanitize::sanitize_option(ctx, "start_of_week", json!("-3")),
        "default_ping_status": sanitize::sanitize_option(ctx, "default_ping_status", json!("0")),
        "blog_charset": sanitize::sanitize_option(ctx, "blog_charset", json!("UTF-8\\\"x")),
        "gmt_offset": sanitize::sanitize_option(ctx, "gmt_offset", json!("+5.5")),
        "moderation_keys": sanitize::sanitize_option(ctx, "moderation_keys", json!(" a \nb\n a\n0\n\nc ")),
        "admin_email": sanitize::sanitize_option(ctx, "admin_email", json!(" Some.One+x@Example..COM ")),
        "home": sanitize::sanitize_option(ctx, "home", json!("https://example.com/my site/")),
        "permalink_structure": sanitize::sanitize_option(ctx, "permalink_structure", json!("/%year%/%postname%/")),
    });
    json!({
        "users": users, "users_loose": users_loose, "titles": titles, "titles_query": titles_query,
        "accents": accents, "esc": esc, "db": db, "de": de, "da": da, "opts": opts,
    })
}

const PHP: &str = r#"
$in = json_decode( base64_decode( '@IN@' ), true );
$urls = json_decode( base64_decode( '@URLS@' ), true );
$r = array( 'users' => array(), 'users_loose' => array(), 'titles' => array(), 'titles_query' => array(), 'accents' => array(), 'esc' => array(), 'db' => array() );
foreach ( $in as $s ) {
  $r['users'][] = sanitize_user( $s, true );
  $r['users_loose'][] = sanitize_user( $s, false );
  $r['titles'][] = sanitize_title( $s );
  $r['titles_query'][] = sanitize_title( $s, 'fallback', 'query' );
  $r['accents'][] = remove_accents( $s );
}
foreach ( $urls as $u ) { $r['esc'][] = esc_url( $u ); $r['db'][] = sanitize_url( $u ); }
$r['de'] = array( remove_accents( 'Äpfel Öl Übel ß', 'de_DE' ), remove_accents( 'Ærø Åse', 'de_DE' ) );
$r['da'] = array( remove_accents( 'Äpfel Öl Übel ß', 'da_DK' ), remove_accents( 'Ærø Åse', 'da_DK' ) );
$r['opts'] = array(
  'blogname' => sanitize_option( 'blogname', "Tom & Jerry's <b>\"Blog\"</b> &amp; &copy;" ),
  'date_format' => sanitize_option( 'date_format', '<i>j</i> F & Y &amp; &bogus; &#0065; &#x0041;' ),
  'ping_sites' => sanitize_option( 'ping_sites', " http://a.com \n\n0\nb.com/x y\njavascript:x\n" ),
  'posts_per_page' => sanitize_option( 'posts_per_page', '-5' ),
  'start_of_week' => sanitize_option( 'start_of_week', '-3' ),
  'default_ping_status' => sanitize_option( 'default_ping_status', '0' ),
  'blog_charset' => sanitize_option( 'blog_charset', 'UTF-8\\"x' ),
  'gmt_offset' => sanitize_option( 'gmt_offset', '+5.5' ),
  'moderation_keys' => sanitize_option( 'moderation_keys', " a \nb\n a\n0\n\nc " ),
  'admin_email' => sanitize_option( 'admin_email', ' Some.One+x@Example..COM ' ),
  'home' => sanitize_option( 'home', 'https://example.com/my site/' ),
  'permalink_structure' => sanitize_option( 'permalink_structure', '/%year%/%postname%/' ),
);
echo json_encode( $r );
"#;

#[test]
fn formatting_ports_match_php() {
    let b64 = |v: &[&str]| base64::engine::general_purpose::STANDARD.encode(json!(v).to_string());
    let code = PHP
        .replace("@IN@", &b64(INPUTS))
        .replace("@URLS@", &b64(URLS));
    let Some(out) = wp_php(&code) else {
        eprintln!("skipping: wp-php unavailable");
        return;
    };
    let php: Value = serde_json::from_str(out.trim()).expect("wp-php JSON");
    // A database-less app: sanitize_option() falls back to get_option() only on errors.
    let Some(app) = reference_copy("rf_test_schema_sanitize") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let ours = rust_results(&ctx);
    for key in [
        "users",
        "users_loose",
        "titles",
        "titles_query",
        "accents",
        "de",
        "da",
    ] {
        let (a, b) = (&ours[key], &php[key]);
        for (i, (x, y)) in a
            .as_array()
            .unwrap()
            .iter()
            .zip(b.as_array().unwrap())
            .enumerate()
        {
            assert_eq!(x, y, "{key}[{i}] for {:?}", INPUTS.get(i));
        }
    }
    for key in ["esc", "db"] {
        for (i, (x, y)) in ours[key]
            .as_array()
            .unwrap()
            .iter()
            .zip(php[key].as_array().unwrap())
            .enumerate()
        {
            assert_eq!(x, y, "{key} for {:?}", URLS[i]);
        }
    }
    for (k, v) in php["opts"].as_object().unwrap() {
        // PHP ints and numeric strings both serialize the same way.
        let ours_v = rf_core::php::to_php_string(&ours["opts"][k]);
        assert_eq!(
            ours_v,
            rf_core::php::to_php_string(v),
            "sanitize_option {k}"
        );
    }
}
