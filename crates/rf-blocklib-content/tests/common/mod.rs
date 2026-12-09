//! Differential test harness: boot the full RustFolio app (every crate + glue + this crate)
//! on a scratch copy of `wp_ref`, seed it through the reference PHP WordPress (same copy,
//! `RF_WP_DB`), then render block markup on both sides as the same front-end request
//! (`tests/php/render.php`) and compare byte-for-byte.

#![allow(dead_code)]

use rf_core::{App, Ctx, Request, Value};
use serde_json::json;
use std::process::{Command, Stdio};
use std::sync::Arc;

pub const PHP_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/render.php");
pub const PHP_PREPEND: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend.php");
pub const WP_EVAL: &str = "/var/www/wprust/reference/wp-eval";
pub const HOST: &str = "127.0.0.1:8081";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_EVAL).join("wp-load.php").exists()
        && Command::new("php")
            .arg("-v")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

fn run_php(db: &str, input: &Value) -> Value {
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
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().expect("php");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        eprintln!("php stderr: {err}");
    }
    let start = stdout
        .rfind("\n@@JSON@@")
        .unwrap_or_else(|| panic!("php runner failed: {stdout}\n{err}"));
    serde_json::from_str(&stdout[start + 9..]).expect("runner json")
}

/// Run PHP `code` in the reference WordPress on `db` (as admin); returns its output.
pub fn php_eval(db: &str, code: &str) -> String {
    let v = run_php(db, &json!({"mode": "eval", "code": code, "user": 1}));
    v["out"].as_str().unwrap_or("").to_string()
}

/// The full app on a fresh copy `db` of `wp_ref`, seeded with PHP `seed` (run as admin
/// against the copy before boot). `None` (skip) without MySQL / PHP.
pub fn app(db: &str, seed: &str) -> Option<Arc<App>> {
    if !db_available() || !php_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) or php / reference WordPress not available");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    if !seed.is_empty() {
        let out = php_eval(db, seed);
        if !out.trim().is_empty() {
            eprintln!("seed output: {out}");
        }
    }
    rustfolio::boot::register_all_with(&mut b, rf_blocklib_content::register);
    Some(b.build())
}

/// One front-end request rendering `cases` (in order, sharing per-request state).
pub struct Rendered {
    pub cases: Vec<String>,
    /// `block_core_image_print_lightbox_overlay()` output when the lightbox was used.
    pub footer: String,
    /// `wp_interactivity_state( 'core/tabs' )`.
    pub tabs_state: Value,
}

/// Render on the PHP side: request `uri` as `user` (0 = logged out), `wp()`, `the_post()`,
/// `prelude` (PHP), then `do_blocks()` per case.
pub fn php_render(db: &str, uri: &str, user: u64, prelude: &str, cases: &[String]) -> Rendered {
    php_render_with(db, uri, user, &[], prelude, cases)
}

/// [`php_render`] with request cookies (`$_COOKIE`).
pub fn php_render_with(
    db: &str,
    uri: &str,
    user: u64,
    cookies: &[(&str, &str)],
    prelude: &str,
    cases: &[String],
) -> Rendered {
    let cookies: serde_json::Map<String, Value> = cookies
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    let v = run_php(
        db,
        &json!({"mode": "render", "uri": uri, "user": user, "cookies": cookies, "prelude": prelude, "cases": cases}),
    );
    Rendered {
        cases: v["cases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap_or("").to_string())
            .collect(),
        footer: v["footer"].as_str().unwrap_or("").to_string(),
        tabs_state: v["tabs_state"].clone(),
    }
}

/// A front-end request context (bootstrap, current user, `wp()`, `the_post()`).
pub fn front_ctx(app: &Arc<App>, uri: &str, user: u64) -> Ctx {
    front_ctx_with(app, uri, user, &[])
}

/// [`front_ctx`] with request cookies.
pub fn front_ctx_with(app: &Arc<App>, uri: &str, user: u64, cookies: &[(&str, &str)]) -> Ctx {
    let mut req = Request::get(uri);
    for (k, v) in cookies {
        req.cookies.insert(k.to_string(), v.to_string());
    }
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    req.headers.insert(
        "user-agent".into(),
        "Mozilla/5.0 (X11; Linux x86_64) RustFolioTest".into(),
    );
    let ctx = Ctx::new(app.clone(), req);
    rustfolio::bootstrap::bootstrap(&ctx, "index.php").expect("bootstrap");
    if user > 0 {
        ctx.wp_set_current_user(user);
    }
    rustfolio::front::wp(&ctx).expect("wp()");
    if rf_query::conditionals::have_posts(&ctx) {
        rf_query::conditionals::the_post(&ctx);
    }
    ctx
}

/// Render on the Rust side (see [`php_render`]); `prelude` runs on the context first.
pub fn rust_render(
    app: &Arc<App>,
    uri: &str,
    user: u64,
    prelude: impl FnOnce(&Ctx),
    cases: &[String],
) -> Rendered {
    rust_render_with(app, uri, user, &[], prelude, cases)
}

/// [`rust_render`] with request cookies.
pub fn rust_render_with(
    app: &Arc<App>,
    uri: &str,
    user: u64,
    cookies: &[(&str, &str)],
    prelude: impl FnOnce(&Ctx),
    cases: &[String],
) -> Rendered {
    let ctx = front_ctx_with(app, uri, user, cookies);
    prelude(&ctx);
    let out: Vec<String> = cases
        .iter()
        .map(|c| rf_blocks::do_blocks(&ctx, c))
        .collect();
    let footer = if rf_core::hooks::has_action_id(
        &ctx,
        "wp_footer",
        "block_core_image_print_lightbox_overlay",
    )
    .is_some()
    {
        ctx.ob_start();
        rf_blocklib_content::media::block_core_image_print_lightbox_overlay(&ctx);
        ctx.ob_get_clean().unwrap_or_default()
    } else {
        String::new()
    };
    let tabs_state = rf_html::interactivity::wp_interactivity_state(&ctx, Some("core/tabs"), None);
    Rendered {
        cases: out,
        footer,
        tabs_state,
    }
}

/// Replace per-run values: `uniqid()` ids (lightbox `imageId`, gallery `galleryId`).
pub fn normalize(s: &str) -> String {
    let re = regex::Regex::new(r"\b[0-9a-f]{13}\b").unwrap();
    re.replace_all(s, "UNIQID").into_owned()
}

/// The first difference of two strings with some context.
pub fn first_diff(r: &str, p: &str) -> String {
    let rb = r.as_bytes();
    let pb = p.as_bytes();
    let mut i = 0;
    while i < rb.len() && i < pb.len() && rb[i] == pb[i] {
        i += 1;
    }
    let start = i.saturating_sub(300);
    let cut = |s: &str| -> String {
        let b = s.as_bytes();
        String::from_utf8_lossy(&b[start.min(b.len())..(i + 300).min(b.len())]).into_owned()
    };
    format!(
        "  at byte {i} (lengths rust {} / php {})\n  rust: {:?}\n  php:  {:?}",
        rb.len(),
        pb.len(),
        cut(r),
        cut(p)
    )
}

/// Compare a batch of renderings; reports every mismatch.
#[track_caller]
pub fn compare(name: &str, rust: &Rendered, php: &Rendered, cases: &[String]) {
    assert_eq!(rust.cases.len(), php.cases.len(), "{name}: case count");
    let dump = std::env::var("RF_DUMP").is_ok();
    let mut failures = Vec::new();
    for (i, ((r, p), c)) in rust.cases.iter().zip(&php.cases).zip(cases).enumerate() {
        let (r, p) = (normalize(r), normalize(p));
        if dump {
            eprintln!("#{i} {c}\n  => {r}");
        }
        if r != p {
            failures.push(format!(
                "#{i} {}\n{}",
                c.chars().take(80).collect::<String>(),
                first_diff(&r, &p)
            ));
        }
    }
    if normalize(&rust.footer) != normalize(&php.footer) {
        failures.push(format!(
            "footer\n  rust: {:?}\n  php:  {:?}",
            rust.footer, php.footer
        ));
    }
    if !failures.is_empty() {
        panic!(
            "{name}: {} differences:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// `php_render` + `rust_render` + `compare`.
#[track_caller]
pub fn check(
    name: &str,
    app: &Arc<App>,
    db: &str,
    uri: &str,
    user: u64,
    cases: &[String],
) -> (Rendered, Rendered) {
    check_with(name, app, db, uri, user, &[], cases)
}

/// [`check`] with request cookies.
#[track_caller]
pub fn check_with(
    name: &str,
    app: &Arc<App>,
    db: &str,
    uri: &str,
    user: u64,
    cookies: &[(&str, &str)],
    cases: &[String],
) -> (Rendered, Rendered) {
    let php = php_render_with(db, uri, user, cookies, "", cases);
    let rust = rust_render_with(app, uri, user, cookies, |_| {}, cases);
    compare(name, &rust, &php, cases);
    (rust, php)
}
