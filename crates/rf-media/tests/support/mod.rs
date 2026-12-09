//! Shared harness for the rf-media differential tests.
//!
//! * Rust runs on a scratch clone of `wp_ref` (`rf_core::testing::test_builder`) with the
//!   wave-1 crates and rf-media registered.
//! * PHP runs through `/var/www/wprust/reference/wp-php` with `RF_WP_DB=<its own clone>`.
//!   Uploads go to per-test temp directories (`upload_path`); both sides share the same
//!   `upload_url_path`, so URLs compare equal. Neither `wp_ref` nor `wp_eval` is written.
#![allow(dead_code)]

use rf_core::http::Request;
use rf_core::{App, AppBuilder, Ctx, Value};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub const WP_PHP: &str = "/var/www/wprust/reference/wp-php";
pub const UPLOAD_URL: &str = "http://127.0.0.1:8081/wp-content/uploads";

pub fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), Duration::from_millis(300)).is_ok()
}

pub fn php_available() -> bool {
    std::path::Path::new(WP_PHP).exists() && Command::new("php").arg("-v").stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn available() -> bool {
    let ok = db_available() && php_available();
    if !ok {
        eprintln!("skipping: MySQL :3307 or reference PHP unavailable");
    }
    ok
}

/// Run SQL on a scratch database.
pub fn sql(db: &str, q: &str) {
    let cfg = rf_core::testing::test_config(db);
    let conn = rf_core::db::Db::connect(&cfg).expect("db");
    conn.query(q, ()).expect("sql");
}

/// Clone `wp_ref` into `db` (dropping it first) and point uploads at `upload_dir`.
pub fn clone_db(db: &str, upload_dir: &str) -> AppBuilder {
    let b = rf_core::testing::test_builder(db);
    sql(db, &format!("UPDATE wp_options SET option_value='{upload_dir}' WHERE option_name='upload_path'"));
    sql(db, &format!("UPDATE wp_options SET option_value='{UPLOAD_URL}' WHERE option_name='upload_url_path'"));
    b
}

/// Run PHP in the reference install against `db` as user 1.
pub fn php(db: &str, code: &str) -> String {
    let out = Command::new(WP_PHP)
        .arg(code)
        .env("RF_WP_DB", db)
        .env("WP_USER", "1")
        .stderr(Stdio::inherit())
        .output()
        .expect("wp-php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn php_json(db: &str, code: &str) -> Value {
    let out = php(db, code);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("PHP output is not JSON ({e}): {out}"))
}

/// The Rust app: wave-1 crates + rf-media.
pub fn build_app(b: AppBuilder, extra: impl FnOnce(&mut AppBuilder)) -> Arc<App> {
    let mut b = b;
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_html::register(&mut b);
    rf_models::register(&mut b);
    rf_auth::register(&mut b);
    rf_assets::register(&mut b);
    rf_blocks::register(&mut b);
    rf_media::register(&mut b);
    {
        let p = rf_assets::env::providers_mut(&mut b);
        p.create_nonce = Some(Arc::new(rf_auth::wp_create_nonce));
        p.locale = Some(Arc::new(rf_l10n::get_locale));
        p.user_locale = Some(Arc::new(|ctx| rf_l10n::get_user_locale(ctx, 0)));
        p.determine_locale = Some(Arc::new(rf_l10n::determine_locale));
    }
    // The reference site runs Twenty Twenty-Five (a block theme): _add_default_theme_supports().
    b.registry::<rf_media::MediaBridges>().current_theme_supports = Some(Arc::new(|_, feature, args| match feature {
        "html5" => args.first().is_none_or(|a| {
            ["comment-form", "comment-list", "search-form", "gallery", "caption", "style", "script"]
                .contains(&rf_core::php::to_php_string(a).as_str())
        }),
        "post-thumbnails" | "responsive-embeds" | "editor-styles" | "automatic-feed-links" => true,
        _ => false,
    }));
    extra(&mut b);
    b.build()
}

/// A request context (`GET /`, logged in as user 1 unless `user` is 0).
pub fn ctx(app: &Arc<App>, path: &str, user: u64) -> Ctx {
    let mut req = Request::get(path);
    req.host = "127.0.0.1:8081".into();
    req.headers.insert("host".into(), "127.0.0.1:8081".into());
    let ctx = Ctx::new(app.clone(), req);
    if user > 0 {
        ctx.set_current_user_id(user);
    }
    ctx
}

/// A unique temp directory.
pub fn temp_dir(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("rf-media-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// A test JPEG (gradient), optionally with an EXIF Orientation tag.
pub fn make_jpeg(w: u32, h: u32, orientation: Option<u16>) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, 128]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img).unwrap();
    if let Some(o) = orientation {
        // APP1 Exif: II*\0, IFD0 at 8 with one entry (0x0112 SHORT 1 = o).
        let mut tiff = vec![b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0];
        tiff.extend_from_slice(&o.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let len = (app1.len() + 2) as u16;
        let mut seg = vec![0xFF, 0xE1];
        seg.extend_from_slice(&len.to_be_bytes());
        seg.extend_from_slice(&app1);
        out.splice(2..2, seg);
    }
    out
}

pub fn make_png(w: u32, h: u32, alpha: bool) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    if alpha {
        let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 50, ((x + y) % 256) as u8]));
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    } else {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 50]));
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    }
    out.into_inner()
}

pub fn make_webp(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255]));
    img.write_to(&mut out, image::ImageFormat::WebP).unwrap();
    out.into_inner()
}

/// Remove keys whose values legitimately differ (encoder output sizes).
pub fn strip_filesizes(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.shift_remove("filesize");
            m.shift_remove("filesizeInBytes");
            m.shift_remove("filesizeHumanReadable");
            for (_, x) in m.iter_mut() {
                strip_filesizes(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_filesizes),
        _ => {}
    }
}
