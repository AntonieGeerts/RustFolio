//! Shared helpers: boot the full RustFolio app (with rf-widgets) on a scratch copy of
//! `wp_ref` and run the reference PHP WordPress against the *same* copy (`RF_WP_DB`).
//!
//! A case is a pair (PHP snippet, Rust closure); both sides run all cases of a batch in
//! one request, in order (static state such as `wp_nav_menu()`'s used ids is shared like
//! in PHP), and their echoed output is compared byte for byte.

#![allow(dead_code)]

use rf_core::{App, Ctx, Request};
use std::process::Command;
use std::sync::Arc;

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const PHP_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/run.php");
pub const PHP_PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
pub const HOST: &str = "127.0.0.1:8081";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_EVAL).join("wp-load.php").exists() && Command::new("php").arg("-v").output().map(|o| o.status.success()).unwrap_or(false)
}

fn run_php(db: &str, input: &serde_json::Value) -> serde_json::Value {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("php")
        .arg("-d")
        .arg(format!("auto_prepend_file={PHP_PREPEND}"))
        .arg("-d")
        .arg("display_errors=stderr")
        .arg(PHP_RUNNER)
        .env("RF_WP_DB", db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn php");
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().expect("php");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        eprintln!("php stderr: {err}");
    }
    let start = stdout.rfind("\n@@JSON@@").unwrap_or_else(|| panic!("php runner failed: {stdout}\n{err}"));
    serde_json::from_str(&stdout[start + 9..]).expect("runner json")
}

/// Run PHP `code` in the reference WordPress on the test copy `db` (as `user`).
pub fn php_eval(db: &str, user: u64, code: &str) -> String {
    let v = run_php(db, &serde_json::json!({"mode": "eval", "code": code, "user": user}));
    v["out"].as_str().unwrap_or("").to_string()
}

/// The full app (every crate + glue + rf-widgets) on a fresh copy `db` of `wp_ref`, after
/// running `php_seed` (as admin, persisted in the copy). `None` (skip) without MySQL/PHP.
pub fn app_seeded(db: &str, php_seed: &str) -> Option<(Arc<App>, String)> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) or php not available");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    let out = if php_seed.is_empty() { String::new() } else { php_eval(db, 1, php_seed) };
    rustfolio::boot::register_all_with(&mut b, rf_widgets::register);
    Some((b.build(), out))
}

/// A front-end request context after the per-request bootstrap (`wp-settings.php`).
pub fn front_ctx(app: &Arc<App>, path: &str, user: u64) -> Ctx {
    request_ctx(app, path, user, "index.php")
}

/// A request context for `script` (`index.php`, `wp-admin/widgets.php` …) after the
/// per-request bootstrap.
pub fn request_ctx(app: &Arc<App>, path: &str, user: u64, script: &str) -> Ctx {
    let mut req = Request::get(path);
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    req.headers.insert("user-agent".into(), "Mozilla/5.0 (X11; Linux x86_64) RustFolioTest".into());
    let ctx = Ctx::new(app.clone(), req);
    rustfolio::bootstrap::bootstrap(&ctx, script).expect("bootstrap");
    if user > 0 {
        ctx.wp_set_current_user(user);
    }
    ctx
}

/// One differential case: PHP code (echoes) and the Rust equivalent (echoes via `ctx`).
pub type Case = (String, Box<dyn Fn(&Ctx)>);

pub fn case(php: &str, rust: impl Fn(&Ctx) + 'static) -> Case {
    (php.to_string(), Box::new(rust))
}

#[allow(clippy::too_many_arguments)]
/// Run `cases` on both sides as request `uri` (as `user`; `wp()` + `the_post()` when
/// `run_wp`) after the preludes, and compare outputs (after [`normalize`]).
#[track_caller]
pub fn compare(name: &str, app: &Arc<App>, db: &str, uri: &str, user: u64, run_wp: bool, php_prelude: &str, rust_prelude: impl FnOnce(&Ctx), cases: &[Case]) {
    compare_in(name, app, db, uri, user, run_wp, false, php_prelude, rust_prelude, cases)
}

/// [`compare`] as an `is_admin()` request (`/wp-admin/widgets.php`; `uri` is ignored).
#[allow(clippy::too_many_arguments)]
#[track_caller]
pub fn compare_admin(name: &str, app: &Arc<App>, db: &str, user: u64, php_prelude: &str, rust_prelude: impl FnOnce(&Ctx), cases: &[Case]) {
    compare_in(name, app, db, "/wp-admin/widgets.php", user, false, true, php_prelude, rust_prelude, cases)
}

#[allow(clippy::too_many_arguments)]
#[track_caller]
fn compare_in(name: &str, app: &Arc<App>, db: &str, uri: &str, user: u64, run_wp: bool, admin: bool, php_prelude: &str, rust_prelude: impl FnOnce(&Ctx), cases: &[Case]) {
    let codes: Vec<String> = cases.iter().map(|(c, _)| c.clone()).collect();
    let v = run_php(db, &serde_json::json!({"mode": "cases", "uri": uri, "user": user, "wp": run_wp, "admin": admin, "prelude": php_prelude, "cases": codes}));
    let php: Vec<String> = v["cases"].as_array().expect("cases").iter().map(|c| normalize(c.as_str().unwrap_or(""))).collect();
    let ctx = request_ctx(app, uri, user, if admin { "wp-admin/widgets.php" } else { "index.php" });
    if run_wp {
        rustfolio::front::wp(&ctx).expect("wp()");
        if rf_query::conditionals::have_posts(&ctx) {
            rf_query::conditionals::the_post(&ctx);
        }
    }
    rust_prelude(&ctx);
    let rust: Vec<String> = cases.iter().map(|(_, f)| normalize(&ctx.capture(|| f(&ctx)))).collect();
    let mut failures = Vec::new();
    for (i, ((r, p), c)) in rust.iter().zip(&php).zip(&codes).enumerate() {
        if std::env::var("RF_DUMP").is_ok() {
            eprintln!("#{i} {c}\n  => {r}");
        }
        if r != p {
            failures.push(format!("#{i} {c}\n  rust: {r:?}\n  php:  {p:?}"));
        }
    }
    if !failures.is_empty() {
        panic!("{name}: {} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
    }
}

/// Normalization of time/session-dependent values: nonces (`_wpnonce=` / `value="…"` of
/// nonce fields, 10 hex chars) only. Everything else is compared verbatim.
pub fn normalize(s: &str) -> String {
    let re = regex::Regex::new(r"_wpnonce=[0-9a-f]{10}").unwrap();
    re.replace_all(s, "_wpnonce=NONCE").into_owned()
}
