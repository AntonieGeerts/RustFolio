//! Routing, bootstrap and response assembly of the full application (no PHP needed).

mod common;

use common::*;
use rf_core::routes::Routes;
use rf_core::{Ctx, Request, Response, RfError, json};
use std::sync::Arc;

macro_rules! need {
    ($e:expr) => {
        match $e {
            Some(v) => v,
            None => return,
        }
    };
}

fn body(r: &Response) -> String {
    String::from_utf8_lossy(&r.body).into_owned()
}

fn count_headers(r: &Response, name: &str) -> usize {
    r.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).count()
}

fn test_app(db: &str, front: bool) -> Option<Arc<rf_core::App>> {
    app_with(db, |b| {
        let routes = b.registry::<Routes>();
        routes.script(
            "rf-test.php",
            Arc::new(|ctx: &Ctx| {
                ctx.echo("echoed;");
                ctx.header("X-Test", "1");
                ctx.set_cookie("rf_test", "a b", 0, "/", "", false, true);
                let env = ctx.env().clone();
                Ok(Response::html(format!(
                    "pagenow={} admin={} ajax={} init={} loaded={} user={}",
                    env.pagenow,
                    env.is_admin,
                    env.doing_ajax,
                    rf_core::hooks::did_action(ctx, "init"),
                    rf_core::hooks::did_action(ctx, "wp_loaded"),
                    rf_core::hooks::did_action(ctx, "set_current_user"),
                )))
            }),
        );
        routes.script(
            "wp-admin/admin-ajax.php",
            Arc::new(|ctx: &Ctx| {
                let env = ctx.env().clone();
                Ok(Response::json(&json!({"pagenow": env.pagenow, "admin": env.is_admin, "ajax": env.doing_ajax})))
            }),
        );
        routes.script(
            "rf-exit.php",
            Arc::new(|ctx: &Ctx| {
                ctx.set_cookie("rf_exit", "1", 0, "/", "", false, false);
                ctx.echo("partial");
                ctx.exit(None);
                ctx.check_exit()?;
                Ok(Response::html("not reached"))
            }),
        );
        routes.script(
            "rf-die.php",
            Arc::new(|ctx: &Ctx| Err(rf_auth::wp_die(ctx, "Nope.", "Denied", rf_auth::DieArgs::status(403)))),
        );
        routes.script("rf-fail.php", Arc::new(|_ctx: &Ctx| Err(RfError::other("boom"))));
        routes.script("rf-panic.php", Arc::new(|_ctx: &Ctx| panic!("handler panic")));
        if front {
            routes.front(Arc::new(|ctx: &Ctx| Ok(Response::html(format!("front:{}", ctx.req.path)))));
        }
        // A plugin-like `init` callback that redirects and exits for one URL.
        b.hooks.add_action("init", "rf_test_redirect", 10, |ctx, _| {
            if ctx.req.query("rf_redirect").is_some() {
                rf_auth::redirect::wp_redirect(ctx, "http://127.0.0.1:8081/elsewhere/", 302).unwrap();
                ctx.exit(None);
            }
        });
    })
}

#[test]
fn routes_scripts_placeholder_and_404() {
    let app = need!(test_app("rf_test_rustfolio_dispatch", false));
    let d = |p: &str| rustfolio::dispatch::dispatch(app.clone(), Request::get(p));

    // Registered script: echoed output first, then the handler body; headers and cookies merged.
    let r = d("/rf-test.php");
    assert_eq!(r.status, 200);
    assert_eq!(body(&r), "echoed;pagenow=rf-test.php admin=false ajax=false init=1 loaded=1 user=1");
    assert_eq!(r.header("x-test"), Some("1"));
    assert_eq!(count_headers(&r, "set-cookie"), 1);
    assert!(r.header("set-cookie").unwrap().starts_with("rf_test=a%20b; path=/; HttpOnly"));
    assert_eq!(r.header("content-type"), Some("text/html; charset=UTF-8"));

    // Admin flags from the entry script (admin-ajax.php: WP_ADMIN + DOING_AJAX).
    let r = d("/wp-admin/admin-ajax.php?action=x");
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(v, json!({"pagenow": "admin-ajax.php", "admin": true, "ajax": true}));

    // index.php → the front controller (wp() + template-loader; theme templates are wave 3:
    // placeholder with the site name). Requests on the home host (else redirect_canonical
    // sends them there).
    let on_home = |p: &str| {
        let mut req = Request::get(p);
        req.host = "127.0.0.1:8081".into();
        rustfolio::dispatch::dispatch(app.clone(), req)
    };
    let r = on_home("/");
    assert_eq!(r.status, 200);
    let name = {
        let ctx = Ctx::new(app.clone(), Request::get("/"));
        rf_core::options::get_option_str(&ctx, "blogname")
    };
    assert!(body(&r).contains(&name), "{}", body(&r));
    // Plain permalinks: the path is ignored (home query), like PHP.
    assert_eq!(on_home("/2024/01/hello-world/").status, 200);
    // WP::handle_404(): a missing post.
    assert_eq!(on_home("/?p=999999").status, 404);
    // Another host → redirect_canonical (host `localhost`, home port: what PHP answers too).
    let r = d("/?p=1");
    assert_eq!(r.status, 301);
    assert_eq!(r.header("location"), Some("http://localhost:8081/?p=1"));

    // Unknown .php (missing file) → the front controller (nginx `try_files … /index.php`):
    // with plain permalinks redirect_canonical() trailing-slashes the path (PHP behind
    // rf-difftest's try_files router answers the same).
    let r = on_home("/nope-missing.php");
    assert_eq!(r.status, 301);
    assert_eq!(r.header("location"), Some("http://127.0.0.1:8081/nope-missing.php/"));
    // PATH_INFO: wp-trackback.php/<id> runs wp-trackback.php (GET → redirect to the post).
    let r = on_home("/wp-trackback.php/1");
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("http://127.0.0.1:8081/?p=1"));
    assert_eq!(on_home("/wp-trackback.php").header("content-type"), Some("text/xml; charset=UTF-8"));

    // Percent-encoded script path.
    assert_eq!(d("/rf%2Dtest.php").status, 200);
}

#[test]
fn directory_redirects() {
    let app = need!(test_app("rf_test_rustfolio_dirs", false));
    let d = |p: &str| rustfolio::dispatch::dispatch(app.clone(), Request::get(p));
    let r = d("/wp-admin");
    assert_eq!(r.status, 301);
    assert_eq!(r.header("location"), Some("http://localhost/wp-admin/"));
    assert_eq!(r.header("x-redirect-by"), None);
    let r = d("/wp-admin?foo=1&bar");
    assert_eq!(r.header("location"), Some("http://localhost/wp-admin/?foo=1&bar"));
    assert_eq!(d("/wp-admin/network").header("location"), Some("http://localhost/wp-admin/network/"));
}

#[test]
fn exit_die_errors_and_panics() {
    let app = need!(test_app("rf_test_rustfolio_exit", false));
    let d = |p: &str| rustfolio::dispatch::dispatch(app.clone(), Request::get(p));

    // ctx.exit(None) in the handler: the output so far, with headers/cookies once.
    let r = d("/rf-exit.php");
    assert_eq!(r.status, 200);
    assert_eq!(body(&r), "partial");
    assert_eq!(count_headers(&r, "set-cookie"), 1, "{:?}", r.headers);

    // wp_redirect(); exit; on `init` (bootstrap stops, handler never runs).
    let r = d("/rf-test.php?rf_redirect=1");
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("http://127.0.0.1:8081/elsewhere/"));
    assert_eq!(r.header("x-redirect-by"), Some("WordPress"));
    assert!(!body(&r).contains("pagenow="));

    // wp_die() → its status and page.
    let r = d("/rf-die.php");
    assert_eq!(r.status, 403);
    assert!(body(&r).contains("Nope."));
    assert!(body(&r).contains("<title>Denied</title>"), "{}", body(&r));

    // Errors and panics → WordPress' critical error page.
    for p in ["/rf-fail.php", "/rf-panic.php"] {
        let r = d(p);
        assert_eq!(r.status, 500, "{p}");
        assert!(body(&r).contains("There has been a critical error on this website."));
    }
}

#[test]
fn front_controller_gets_index_and_missing_files() {
    let app = need!(test_app("rf_test_rustfolio_front", true));
    let d = |p: &str| rustfolio::dispatch::dispatch(app.clone(), Request::get(p));
    assert_eq!(body(&d("/")), "front:/");
    assert_eq!(body(&d("/index.php")), "front:/index.php");
    assert_eq!(body(&d("/hello-world/")), "front:/hello-world/");
    assert_eq!(body(&d("/wp-json/wp/v2/posts")), "front:/wp-json/wp/v2/posts");
    // A missing .php goes to the front controller too (nginx `try_files $uri $uri/
    // /index.php?$args`), whatever the permalink structure.
    assert_eq!(body(&d("/missing.php")), "front:/missing.php");
    // Registered scripts still win.
    assert!(body(&d("/rf-test.php")).starts_with("echoed;"));
}

#[test]
fn bootstrap_fires_wp_settings_actions_in_order() {
    let app = need!(app_with("rf_test_rustfolio_order", |b| {
        for tag in [
            "muplugins_loaded",
            "plugins_loaded",
            "sanitize_comment_cookies",
            "setup_theme",
            "after_setup_theme",
            "set_current_user",
            "init",
            "wp_loaded",
        ] {
            b.hooks.add_action(tag, "rf_test_order", 999, move |ctx, _| {
                ctx.st::<Vec<&'static str>>().borrow_mut().push(tag);
            });
        }
    }));
    let ctx = front_ctx(&app, "/");
    let order = ctx.st::<Vec<&'static str>>().borrow().clone();
    assert_eq!(
        order,
        [
            "muplugins_loaded",
            "plugins_loaded",
            "sanitize_comment_cookies",
            "setup_theme",
            "after_setup_theme",
            "set_current_user",
            "init",
            "wp_loaded"
        ]
    );
    // The crates see the same request facts.
    assert!(!ctx.is_admin());
    let ctx = ctx_for(&app, Request::get("/wp-admin/edit.php?post_type=page"), "wp-admin/edit.php");
    assert!(ctx.is_admin());
    assert_eq!(ctx.env().pagenow, "edit.php");
    assert!(rf_assets::env::is_admin(&ctx));
    // wp-admin/install.php loads wp-load.php itself: not is_admin(), but installing — the
    // crates' own path heuristics would say otherwise, the synced flags must win.
    let ctx = ctx_for(&app, Request::get("/wp-admin/install.php"), "wp-admin/install.php");
    assert!(!ctx.is_admin() && ctx.installing());
    assert!(!rf_assets::env::is_admin(&ctx));
}

/// `/rustfolio-status.php` (with `RUSTFOLIO_DEBUG_ROUTES=1`) only answers loopback clients
/// and administrators.
#[test]
fn status_route_is_gated() {
    let Some(app) = app_with("rf_test_rs_status_gate", rustfolio::dispatch::register_debug_routes) else { return };
    let req = |ip: &str| {
        let mut r = Request::get("/rustfolio-status.php");
        r.host = "127.0.0.1:8081".into();
        r.remote_addr = ip.into();
        r
    };
    let r = rustfolio::dispatch::dispatch(app.clone(), req("203.0.113.5"));
    assert_eq!(r.status, 403, "{}", body(&r));
    assert!(body(&r).contains("rustfolio_forbidden"));
    for ip in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        let r = rustfolio::dispatch::dispatch(app.clone(), req(ip));
        assert_eq!(r.status, 200, "{ip}");
        assert!(body(&r).contains("\"pagenow\""));
    }
    // An administrator from anywhere.
    let mut r = req("203.0.113.5");
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    let exp = ctx.time() + 3600;
    let c = rf_auth::constants::cookie_constants(&ctx);
    let v = rf_auth::cookies::wp_generate_auth_cookie(&ctx, 1, exp, "logged_in", "").unwrap();
    r.cookies.insert(c.logged_in_cookie.clone(), v);
    let resp = rustfolio::dispatch::dispatch(app.clone(), r);
    assert_eq!(resp.status, 200, "{}", body(&resp));
}
