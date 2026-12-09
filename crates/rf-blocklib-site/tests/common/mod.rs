//! Shared helpers: boot the full RustFolio app (with this crate) on a scratch copy of
//! `wp_ref` and run the reference PHP WordPress (`wp-php`) against the *same* copy
//! (`RF_WP_DB`).

#![allow(dead_code)]

use rf_core::{App, Ctx, Request};
use std::process::Command;
use std::sync::Arc;

pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_EVAL).join("wp-load.php").exists() && Command::new("php").arg("-v").output().map(|o| o.status.success()).unwrap_or(false)
}

pub const PHP_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/render.php");
pub const PHP_PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
pub const HOST: &str = "127.0.0.1:8081";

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

/// The full app (every crate + glue + this crate) on a fresh copy `db` of `wp_ref`.
/// `setup_sql` runs on the copy before boot. `None` (test skipped) when MySQL is down.
pub fn app(db: &str, setup_sql: &[&str]) -> Option<Arc<App>> {
    app_seeded(db, setup_sql, "")
}

/// [`app`] plus a PHP seed (run as admin through the reference WordPress on the copy).
pub fn app_seeded(db: &str, setup_sql: &[&str], php_seed: &str) -> Option<Arc<App>> {
    app_seeded_out(db, setup_sql, php_seed).map(|(a, _)| a)
}

/// [`app_seeded`], also returning the seed's output (e.g. created IDs).
pub fn app_seeded_out(db: &str, setup_sql: &[&str], php_seed: &str) -> Option<(Arc<App>, String)> {
    app_seeded_with(db, setup_sql, php_seed, |_, _| {})
}

/// [`app_seeded_out`] with an extra registration step after this crate's `register` (gets
/// the seed output, e.g. to fill integration slots).
pub fn app_seeded_with(db: &str, setup_sql: &[&str], php_seed: &str, extra: impl FnOnce(&mut rf_core::AppBuilder, &str)) -> Option<(Arc<App>, String)> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) or php not available");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    if let Some(dbh) = &b.db {
        for q in setup_sql {
            dbh.query(q, ()).unwrap_or_else(|e| panic!("setup sql {q}: {e}"));
        }
    }
    let out = if php_seed.is_empty() { String::new() } else { php_eval(db, 1, php_seed) };
    rustfolio::boot::register_all_with(&mut b, |b| {
        rf_blocklib_site::register(b);
        extra(b, &out);
    });
    Some((b.build(), out))
}

/// A front-end request context after the per-request bootstrap (`wp-settings.php`).
pub fn front_ctx(app: &Arc<App>, path: &str, user: u64) -> Ctx {
    let mut req = Request::get(path);
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    req.headers.insert("user-agent".into(), "Mozilla/5.0 (X11; Linux x86_64) RustFolioTest".into());
    let ctx = Ctx::new(app.clone(), req);
    rustfolio::bootstrap::bootstrap(&ctx, "index.php").expect("bootstrap");
    if user > 0 {
        ctx.wp_set_current_user(user);
    }
    ctx
}

/// [`front_ctx`] + `wp()` + `the_post()` when the main query has posts.
pub fn front_ctx_wp(app: &Arc<App>, uri: &str, user: u64) -> Ctx {
    let ctx = front_ctx(app, uri, user);
    rustfolio::front::wp(&ctx).expect("wp()");
    if rf_query::conditionals::have_posts(&ctx) {
        rf_query::conditionals::the_post(&ctx);
    }
    ctx
}

/// Render `cases` with PHP as the request `uri` (as `user`; `wp()` + `the_post()` when
/// `run_wp`), after `prelude` (PHP code).
pub fn php_render(db: &str, uri: &str, user: u64, run_wp: bool, prelude: &str, cases: &[String]) -> Vec<String> {
    let v = run_php(db, &serde_json::json!({"mode": "render", "uri": uri, "user": user, "wp": run_wp, "prelude": prelude, "cases": cases}));
    v["cases"].as_array().expect("cases").iter().map(|c| c.as_str().unwrap_or("").to_string()).collect()
}

/// The Rust side of [`php_render`]: one request context, `prelude` first.
pub fn rust_render(app: &Arc<App>, uri: &str, user: u64, run_wp: bool, prelude: impl FnOnce(&Ctx), cases: &[String]) -> Vec<String> {
    let ctx = if run_wp { front_ctx_wp(app, uri, user) } else { front_ctx(app, uri, user) };
    prelude(&ctx);
    rust_render_all(&ctx, cases)
}

/// Render the cases on both sides as request `uri` and compare (after [`normalize`]).
#[track_caller]
pub fn compare_request(name: &str, app: &Arc<App>, db: &str, uri: &str, user: u64, run_wp: bool, cases: &[String]) {
    let rust: Vec<String> = rust_render(app, uri, user, run_wp, |_| {}, cases).iter().map(|s| normalize(s)).collect();
    let php: Vec<String> = php_render(db, uri, user, run_wp, "", cases).iter().map(|s| normalize(s)).collect();
    compare_batch(name, &rust, &php, cases);
}

/// [`compare_request`] with a prelude on each side (equivalent filters registered in Rust
/// and in PHP before rendering).
#[track_caller]
#[allow(clippy::too_many_arguments)]
pub fn compare_request_with(name: &str, app: &Arc<App>, db: &str, uri: &str, user: u64, run_wp: bool, rust_prelude: impl FnOnce(&Ctx), php_prelude: &str, cases: &[String]) {
    let rust: Vec<String> = rust_render(app, uri, user, run_wp, rust_prelude, cases).iter().map(|s| normalize(s)).collect();
    let php: Vec<String> = php_render(db, uri, user, run_wp, php_prelude, cases).iter().map(|s| normalize(s)).collect();
    compare_batch(name, &rust, &php, cases);
}

/// Normalization of time/session-dependent values: nonces (`_wpnonce=`, 10 hex chars)
/// only. Everything else is compared verbatim.
pub fn normalize(s: &str) -> String {
    let re = regex::Regex::new(r"_wpnonce=[0-9a-f]{10}").unwrap();
    re.replace_all(s, "_wpnonce=NONCE").into_owned()
}

/// Run PHP inside the reference WordPress on database `db` (as `user`, 0 = logged out).
pub fn php(db: &str, user: u64, code: &str) -> String {
    php_eval(db, user, code)
}

/// PHP single-quoted string literal.
pub fn php_str(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Render every markup through `do_blocks()` in one PHP process (request `/`, no `wp()`),
/// in order, sharing static state like `wp_unique_id()`, after `prelude` (PHP code).
pub fn php_render_all(db: &str, user: u64, prelude: &str, cases: &[String]) -> Vec<String> {
    php_render(db, "/", user, false, prelude, cases)
}

/// Render every markup through rf-blocks' `do_blocks()` in one request context.
pub fn rust_render_all(ctx: &Ctx, cases: &[String]) -> Vec<String> {
    cases.iter().map(|c| rf_blocks::do_blocks(ctx, c)).collect()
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

/// Compare a batch of block markups rendered by Rust and PHP; reports all mismatches.
#[track_caller]
pub fn compare_batch(name: &str, rust: &[String], php: &[String], cases: &[String]) {
    assert_eq!(rust.len(), php.len(), "{name}: case count");
    if std::env::var("RF_DUMP").is_ok() {
        for (i, (r, c)) in rust.iter().zip(cases).enumerate() {
            eprintln!("#{i} {c}\n  => {r}");
        }
    }
    let mut failures = Vec::new();
    for (i, ((r, p), c)) in rust.iter().zip(php).zip(cases).enumerate() {
        if r != p {
            failures.push(format!("#{i} {c}\n  rust: {r:?}\n  php:  {p:?}"));
        }
    }
    if !failures.is_empty() {
        panic!("{name}: {} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
    }
}
