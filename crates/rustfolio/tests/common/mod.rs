//! Shared helpers: boot the full RustFolio app on a scratch copy of `wp_ref` and run the
//! reference PHP WordPress (`wp-php`) against the *same* copy (`RF_WP_DB`).

#![allow(dead_code)]

use rf_core::{App, AppBuilder, Ctx, Request};
use std::process::Command;
use std::sync::Arc;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300))
        .is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_PHP).exists()
        && Command::new("php").arg("-v").output().map(|o| o.status.success()).unwrap_or(false)
}

/// The full app (every crate + glue, like the server) on a fresh copy `db` of `wp_ref`.
/// `None` (test skipped) when the dev database is not running.
pub fn app_with(db: &str, extra: impl FnOnce(&mut AppBuilder)) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    rustfolio::boot::register_all(&mut b);
    extra(&mut b);
    Some(b.build())
}

pub fn app(db: &str) -> Option<Arc<App>> {
    app_with(db, |_| {})
}

/// A front-end request context after the per-request bootstrap (`wp-settings.php`).
pub fn front_ctx(app: &Arc<App>, path: &str) -> Ctx {
    ctx_for(app, Request::get(path), "index.php")
}

pub fn ctx_for(app: &Arc<App>, req: Request, script: &str) -> Ctx {
    let ctx = Ctx::new(app.clone(), req);
    rustfolio::bootstrap::bootstrap(&ctx, script).expect("bootstrap");
    ctx
}

/// Run PHP inside the reference WordPress on database `db` (as `user`, 0 = logged out).
/// `None` when PHP or the reference install is unavailable.
pub fn php(db: &str, user: u64, code: &str) -> Option<String> {
    if !php_available() {
        eprintln!("SKIP: php / wp-php not available");
        return None;
    }
    let mut cmd = Command::new(WP_PHP);
    cmd.arg(code).env("RF_WP_DB", db);
    if user > 0 {
        cmd.env("WP_USER", user.to_string());
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        panic!("wp-php failed: {}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        eprintln!("wp-php stderr: {err}");
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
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
