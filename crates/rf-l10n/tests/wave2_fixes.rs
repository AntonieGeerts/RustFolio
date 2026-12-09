//! Fixes requested by the wave-2 crates: the filter-free `translate_raw()`, strict
//! `date_create_immutable_from_format()` (compared with the `php` CLI; skipped when PHP is
//! unavailable) and request facts read from rf-core's `ReqEnv`.

use rf_core::{Ctx, Request, Value, json};
use rf_l10n::*;
use std::path::PathBuf;
use std::process::Command;

fn php_json(code: &str, input: &Value) -> Option<Value> {
    use std::io::Write;
    let mut child = Command::new("php")
        .arg("-r")
        .arg(code)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(serde_json::to_string(input).ok()?.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status.success().then(|| serde_json::from_slice(&out.stdout).ok()).flatten()
}

#[test]
fn translate_raw_skips_gettext_filters() {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/languages");
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    assert!(load_textdomain(&ctx, "rftest", &format!("{}/plugins/rftest-cs_CZ.mo", d.display()), Some("cs_CZ")));
    for tag in ["gettext", "gettext_rftest", "gettext_with_context", "gettext_with_context_rftest"] {
        rf_core::hooks::add_filter(&ctx, tag, "t", 10, |_, v, _| json!(format!("F({})", rf_core::php::to_php_string(&v))));
    }
    let raw = translate_raw(&ctx, "Hello", "", "rftest");
    assert!(!raw.starts_with("F("), "{raw}");
    assert_eq!(__(&ctx, "Hello", "rftest"), format!("F(F({raw}))"));
    let noun = translate_raw(&ctx, "Post", "noun", "rftest");
    assert_eq!(_x(&ctx, "Post", "noun", "rftest"), format!("F(F({noun}))"));
    assert_ne!(noun, translate_raw(&ctx, "Post", "verb", "rftest"));
    assert_eq!(translate_raw(&ctx, "Missing", "", "rftest"), "Missing");
    assert_eq!(translate_raw(&ctx, "Hello", "", "not-loaded"), "Hello");
    // Plurals: same lookup as _n() minus the ngettext filters.
    for n in [1, 2, 5] {
        assert_eq!(translate_plural_raw(&ctx, "%s file", "%s files", n, "", "rftest"), _n(&ctx, "%s file", "%s files", n, "rftest"));
    }
}

fn from_format_cases() -> Vec<(&'static str, &'static str)> {
    let mysql = [
        "2024-01-05 10:20:30", "2024-1-5 1:20:30", "2024-13-01 00:00:00", "2024-02-30 00:00:00",
        "2024-00-00 00:00:00", "2024-01-05 24:00:00", "2024-01-05 23:60:00", "2024-01-05 23:59:60",
        "2024-01-05 23:59:5", "2024-01-05 23:5:05", "2024-01-05 10:20:30x", "2024-01-05 10:20",
        " 2024-01-05 10:20:30", "24-01-05 10:20:30", "20245-01-05 10:20:30", "-2024-01-05 10:20:30",
        "+2024-01-05 10:20:30", "2024-01-05T10:20:30", "0000-00-00 00:00:00", "2024-01-05 10:20:30 ",
        "2024-001-05 10:20:30", "2024-01-05 99:20:30", "2024-01-05 1:2:3", "2024-01-32 10:20:30",
        "2024-1x-05 10:20:30", "2024--1-05 10:20:30", "2024-01-05  10:20:30", "999-01-05 10:20:30",
        "2024-01-05 -1:20:30", "2024-01-0510:20:30", "2024-01-05\t10:20:30", "2024-01-05\n10:20:30",
        "2024-01-05\u{a0}10:20:30", "", "2024-03-10 02:30:00", "2024-11-03 01:30:00", "1970-01-01 00:00:00",
        "1900-02-29 12:00:00", "2000-02-29 12:00:00", "9999-12-31 23:59:59",
    ];
    let mut v: Vec<(&str, &str)> = mysql.iter().map(|s| ("Y-m-d H:i:s", *s)).collect();
    v.extend([
        ("!Y-m-d", "2024-01-05"),
        ("Y-m-d|", "2024-01-05"),
        ("H|", "7"),
        ("Y-m-!d H", "2024-01-05 7"),
        ("Y-m-d ", "2024-01-05"),
        ("Y-m-d H", "2024-01-05"),
        ("!d/m/y", "05/01/71"),
        ("!d/m/y", "05/01/69"),
        ("Y-m-d\\TH|", "2024-01-05T07"),
        ("j.n.Y G|", "5.1.2024 7"),
        ("Y-m-d H:i:s|+", "2024-01-05 10:20:30"),
    ]);
    v
}

#[test]
fn date_create_from_format_matches_php() {
    let cases = from_format_cases();
    let zones = ["UTC", "America/New_York", "Europe/Berlin", "+05:30", "EST", "Australia/Lord_Howe"];
    let input: Vec<Value> = cases.iter().map(|(f, s)| json!([f, s])).collect();
    let code = format!(
        "$in = json_decode(stream_get_contents(STDIN)); $o = []; foreach ([{}] as $z) {{ $tz = new DateTimeZone($z); foreach ($in as [$f, $s]) {{ $d = date_create_immutable_from_format($f, $s, $tz); $o[] = $d ? $d->format('Y-m-d H:i:s.u T U') : false; }} }} echo json_encode($o);",
        zones.iter().map(|z| format!("'{z}'")).collect::<Vec<_>>().join(",")
    );
    let Some(expected) = php_json(&code, &json!(input)) else {
        eprintln!("php unavailable; skipping");
        return;
    };
    let mut k = 0;
    let mut failures = vec![];
    for z in zones {
        let tz = TimeZone::new(z).unwrap();
        for (f, s) in &cases {
            let got = timelib::date_create_from_format(f, s, &tz, (1_700_000_000, 123_456))
                .map(|d| json!(d.format("Y-m-d H:i:s.u T U")))
                .unwrap_or(json!(false));
            if got != expected[k] {
                failures.push(format!("{z} {f:?} {s:?}: got {got}, PHP {}", expected[k]));
            }
            k += 1;
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    // The strict MySQL helper.
    let ny = TimeZone::new("America/New_York").unwrap();
    assert_eq!(date_create_from_mysql("2024-01-05 10:20:30", &ny).unwrap().get_timestamp(), 1704468030);
    assert!(date_create_from_mysql("2024-01-05T10:20:30", &ny).is_none());
    assert!(date_create_from_mysql("2024-01-05 10:20", &ny).is_none());
}

#[test]
fn request_facts_come_from_req_env() {
    let app = rf_core::testing::offline_app();
    // Bootstrapped request: ReqEnv wins over the path.
    let ctx = Ctx::new(app.clone(), Request::get("/wp-admin/load-styles.php"));
    ctx.env_mut().pagenow = "load-styles.php".into();
    assert!(!is_admin(&ctx));
    assert_eq!(rf_l10n::state::pagenow(&ctx), "load-styles.php");
    let ctx = Ctx::new(app.clone(), Request::get("/"));
    {
        let mut e = ctx.env_mut();
        e.pagenow = "edit.php".into();
        e.is_admin = true;
        e.is_network_admin = true;
        e.installing = true;
    }
    assert!(is_admin(&ctx));
    assert!(rf_l10n::state::is_network_admin(&ctx));
    assert!(wp_installing(&ctx));
    assert_eq!(rf_l10n::state::pagenow(&ctx), "edit.php");
    // Explicit overrides (set_request_env) still win.
    set_request_env(&ctx, RequestEnv { is_admin: Some(false), pagenow: Some("x.php".into()), ..Default::default() });
    assert!(!is_admin(&ctx));
    assert_eq!(rf_l10n::state::pagenow(&ctx), "x.php");
    // Bare Ctx: derived from the path.
    let ctx = Ctx::new(app, Request::get("/wp-admin/edit.php"));
    assert!(is_admin(&ctx));
    assert_eq!(rf_l10n::state::pagenow(&ctx), "edit.php");
}

/// `get_file_data()` reads only the first 8 KiB (headers past it are not seen, like PHP)
/// and gives the same values on repeated calls (header regexes are cached per process).
#[test]
fn get_file_data_first_8k_and_cached_regexes() {
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    let dir = std::env::temp_dir().join(format!("rf_l10n_gfd_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("style.css");
    let mut body = String::from("/*\nTheme Name: Demo\r\n * Version: 1.2 */\n");
    body.push_str(&"x".repeat(9000));
    body.push_str("\nAuthor: Late\n");
    std::fs::write(&f, body).unwrap();
    let headers = [("Name", "Theme Name"), ("Version", "Version"), ("Author", "Author")];
    for _ in 0..3 {
        let d = get_file_data(&ctx, f.to_str().unwrap(), &headers, "");
        assert_eq!(d.get("Name").map(String::as_str), Some("Demo"));
        assert_eq!(d.get("Version").map(String::as_str), Some("1.2"));
        assert_eq!(d.get("Author").map(String::as_str), Some(""));
    }
    let missing = get_file_data(&ctx, dir.join("nope.css").to_str().unwrap(), &headers, "");
    assert!(missing.values().all(String::is_empty));
    let _ = std::fs::remove_dir_all(&dir);
}
