//! The front-controller pieces end to end: `WP::main()` (parse → query callback → 404 →
//! headers → `wp` action), conditional GET on feeds (304 exit), and
//! `wp_redirect_admin_locations()` compared with real WordPress.

mod common;

use common::*;
use rf_core::http::{Request, Response};
use rf_core::{Ctx, RfError, Value, json};
use rf_rewrite::query::{QueriedObject, SimpleQuery};
use std::rc::Rc;

fn finalize(ctx: &Ctx) -> Response {
    ctx.finalize(Response::default())
}

fn header<'a>(r: &'a Response, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

#[test]
fn main_404_and_singular() {
    if !available() {
        return;
    }
    let db = "rf_test_rewrite_fc_main";
    let mut sql = content_sql();
    sql.push(set_option("permalink_structure", "/%postname%/"));
    sql.push(set_option("rewrite_rules", ""));
    let app = app(db, &sql);

    // A pretty URL no rule matches → error=404 → the (empty) main query is a 404.
    let ctx = ctx(&app, "/no/such/thing/here/");
    let seen = std::cell::RefCell::new(Value::Null);
    rf_rewrite::wp::main(&ctx, &Value::Null, |ctx, qv| {
        *seen.borrow_mut() = Value::Object(qv.clone());
        rf_rewrite::query::set_main_query(ctx, Rc::new(SimpleQuery::default()));
        Ok(())
    })
    .expect("main");
    assert_eq!(*seen.borrow(), json!({"error": "404"}));
    assert!(rf_rewrite::query::main_query(&ctx).is_404());
    let r = finalize(&ctx);
    assert_eq!(r.status, 404);
    assert_eq!(header(&r, "Content-Type"), Some("text/html; charset=UTF-8"));
    assert!(header(&r, "Cache-Control").is_some_and(|v| v.contains("no-cache")), "{:?}", r.headers);
    assert_eq!(rf_core::hooks::did_action(&ctx, "wp"), 1);
    assert_eq!(rf_rewrite::state::wp(&ctx).query_string, "error=404");

    // A singular post with pings open: 200, X-Pingback, query string built from the vars.
    let ctx = common::ctx(&app, "/hello-world/");
    rf_rewrite::wp::main(&ctx, &Value::Null, |ctx, _qv| {
        let post = rf_models::posts::get_post(ctx, 1).unwrap().unwrap();
        let q = SimpleQuery {
            is_singular: true,
            is_single: true,
            post: Some(post.clone()),
            post_count: 1,
            queried_object: QueriedObject::Post(post),
            queried_object_id: 1,
            ..Default::default()
        };
        rf_rewrite::query::set_main_query(ctx, Rc::new(q));
        Ok(())
    })
    .expect("main");
    let r = finalize(&ctx);
    assert_eq!(r.status, 200);
    assert_eq!(header(&r, "X-Pingback"), Some("http://127.0.0.1:8081/xmlrpc.php"));
    assert_eq!(rf_rewrite::state::wp(&ctx).query_string, "name=hello-world");
    assert!(rf_rewrite::wp::registered_globals(&ctx).single);
}

#[test]
fn feed_conditional_get() {
    if !available() {
        return;
    }
    let db = "rf_test_rewrite_fc_feed";
    let app = app(db, &[set_option("permalink_structure", "/%postname%/"), set_option("rewrite_rules", "")]);
    let run = |etag: Option<&str>| -> (Result<(), RfError>, Ctx) {
        let mut req = Request::get("/feed/");
        req.host = "127.0.0.1:8081".into();
        if let Some(e) = etag {
            req.headers.insert("if-none-match".into(), e.to_string());
        }
        let ctx = Ctx::new(app.clone(), req);
        let r = rf_rewrite::wp::main(&ctx, &Value::Null, |ctx, _| {
            rf_rewrite::query::set_main_query(ctx, Rc::new(SimpleQuery { is_feed: true, ..Default::default() }));
            Ok(())
        });
        (r, ctx)
    };
    let (r, ctx) = run(None);
    r.expect("first request");
    let resp = finalize(&ctx);
    assert_eq!(header(&resp, "Content-Type"), Some("application/rss+xml; charset=UTF-8"));
    let etag = header(&resp, "ETag").expect("etag").to_string();
    let lm = header(&resp, "Last-Modified").expect("last-modified").to_string();
    assert_eq!(etag, format!("\"{}\"", rf_core::util::md5_hex(lm.as_bytes())));
    // Same ETag → 304 and exit (no `wp` action).
    let (r, ctx) = run(Some(&etag));
    match r {
        Err(RfError::Halt(resp)) => assert_eq!(resp.status, 304),
        other => panic!("expected a 304 exit, got {other:?}"),
    }
    assert_eq!(rf_core::hooks::did_action(&ctx, "wp"), 0);
}

const PHP_ADMIN_LOC: &str = r#"
add_filter( 'wp_redirect', function ( $l, $s ) { throw new Exception( $s . ' ' . $l ); }, 10, 2 );
$out = array();
foreach ( json_decode( $URIS, true ) as $u ) {
    $_SERVER['REQUEST_URI'] = $u;
    $GLOBALS['wp_query']->is_404 = true;
    try { wp_redirect_admin_locations(); $out[] = null; } catch ( Exception $e ) { $out[] = $e->getMessage(); }
}
echo "\n", json_encode( $out );
"#;

fn admin_locations(db: &str, extra: &[String], uris: &[&str]) {
    if !available() {
        return;
    }
    let mut sql = vec![set_option("permalink_structure", "/%postname%/"), set_option("rewrite_rules", "")];
    sql.extend(extra.iter().cloned());
    let app = app(db, &sql);
    let code = PHP_ADMIN_LOC.replace("$URIS", &format!("'{}'", serde_json::to_string(uris).unwrap()));
    let expected = php_json(db, &code);
    for (u, exp) in uris.iter().zip(expected.as_array().unwrap()) {
        let ctx = ctx(&app, u);
        rf_rewrite::query::set_main_query(&ctx, Rc::new(SimpleQuery { is_404: true.into(), ..Default::default() }));
        let got = match rf_rewrite::canonical::wp_redirect_admin_locations(&ctx) {
            Ok(()) => Value::Null,
            Err(RfError::Halt(resp)) => json!(format!("{} {}", resp.status, header(&resp, "Location").unwrap_or(""))),
            Err(e) => panic!("{u}: {e}"),
        };
        assert_eq!(&got, exp, "{u}");
    }
}

#[test]
fn admin_locations_root() {
    admin_locations(
        "rf_test_rewrite_fc_adminloc",
        &[],
        &["/wp-admin", "/wp-admin/", "/dashboard", "/admin", "/admin/", "/login", "/login/", "/wp-login.php", "/login.php", "/x/login", "/wp-admin/x", "/"],
    );
}

#[test]
fn admin_locations_subdirectory() {
    admin_locations(
        "rf_test_rewrite_fc_adminloc_sub",
        &[set_option("home", "http://127.0.0.1:8081/blog"), set_option("siteurl", "http://127.0.0.1:8081/blog/wp")],
        &["/blog/wp-admin", "/blog/dashboard", "/blog/wp/dashboard", "/blog/wp/admin/", "/blog/login", "/blog/wp/login", "/wp-admin", "/blog/wp-login.php"],
    );
}
