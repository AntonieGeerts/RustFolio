//! Differential tests against outputs captured from the reference PHP WordPress 7.1.5
//! (`tests/fixtures/dates.json`, produced with `wp-php` by setting `timezone_string` /
//! `gmt_offset` with `update_option()` and restoring them afterwards).

use rf_core::{Ctx, Value, json};
use rf_l10n::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/dates.json")).expect("valid fixture")
}

fn ctx_with(tz: &str, off: &str) -> Ctx {
    let ctx = Ctx::cli(rf_core::testing::offline_app());
    let tz = tz.to_string();
    let off = off.to_string();
    rf_core::hooks::add_filter(&ctx, "pre_option_timezone_string", "test", 10, move |_, _, _| json!(tz.clone()));
    rf_core::hooks::add_filter(&ctx, "pre_option_gmt_offset", "test", 10, move |_, _, _| json!(off.clone()));
    rf_core::hooks::add_filter(&ctx, "pre_option_start_of_week", "test", 10, |_, _, _| json!("1"));
    ctx
}

fn s(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

fn opt(v: &Value) -> Option<String> {
    match v {
        Value::Bool(false) => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

#[test]
fn wp_date_and_friends_match_php() {
    let fx = fixture();
    let mut failures = Vec::new();
    let mut checked = 0;
    for c in fx["configs"].as_array().unwrap() {
        let tz = s(&c["timezone_string"]);
        let off = s(&c["gmt_offset"]);
        let ctx = ctx_with(&tz, &off);
        let label = format!("[tz={tz:?} off={off:?}]");
        assert_eq!(wp_timezone_string(&ctx), s(&c["wp_timezone_string"]), "{label}");
        for row in c["wp_date"].as_array().unwrap() {
            let (f, ts, want) = (s(&row[0]), row[1].as_i64().unwrap(), s(&row[2]));
            let got = wp_date(&ctx, &f, Some(ts), None);
            checked += 1;
            if got != want {
                failures.push(format!("{label} wp_date({f:?}, {ts}) = {got:?}, want {want:?}"));
            }
        }
        for row in c["date_i18n"].as_array().unwrap() {
            let (f, ts, gmt, want) = (s(&row[0]), row[1].as_i64().unwrap(), row[2].as_bool().unwrap(), s(&row[3]));
            let got = date_i18n(&ctx, &f, Some(ts), gmt);
            checked += 1;
            if got != want {
                failures.push(format!("{label} date_i18n({f:?}, {ts}, {gmt}) = {got:?}, want {want:?}"));
            }
        }
        for row in c["mysql2date"].as_array().unwrap() {
            let (f, m, tr, want) = (s(&row[0]), s(&row[1]), row[2].as_bool().unwrap(), opt(&row[3]));
            let got = mysql2date(&ctx, &f, &m, tr);
            checked += 1;
            if got != want {
                failures.push(format!("{label} mysql2date({f:?}, {m:?}, {tr}) = {got:?}, want {want:?}"));
            }
        }
        for row in c["gmt"].as_array().unwrap() {
            let m = s(&row[0]);
            if m.is_empty() {
                // "" means "now": time dependent, covered by the datetime unit tests.
                continue;
            }
            let got = [
                Some(get_gmt_from_date(&ctx, &m, "Y-m-d H:i:s")),
                Some(get_date_from_gmt(&ctx, &m, "Y-m-d H:i:s")),
                Some(get_gmt_from_date(&ctx, &m, "c")),
                iso8601_to_datetime(&ctx, &m, "gmt"),
                iso8601_to_datetime(&ctx, &m, "user"),
                mysql_to_rfc3339(&ctx, &m),
            ];
            for (i, g) in got.iter().enumerate() {
                checked += 1;
                let want = opt(&row[i + 1]);
                if *g != want {
                    failures.push(format!("{label} gmt-fn #{i} ({m:?}) = {g:?}, want {want:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} of {checked} mismatches:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn numbers_and_durations_match_php() {
    let fx = fixture();
    let ctx = ctx_with("", "0");
    let mut failures = Vec::new();
    for row in fx["human_time_diff"].as_array().unwrap() {
        let d = row[0].as_i64().unwrap();
        let a = human_time_diff(&ctx, 1_000_000_000, Some(1_000_000_000 + d));
        let b = human_time_diff(&ctx, 1_000_000_000 + d, Some(1_000_000_000));
        if a != s(&row[1]) || b != s(&row[2]) {
            failures.push(format!("human_time_diff({d}) = {a:?}/{b:?}, want {:?}/{:?}", row[1], row[2]));
        }
    }
    for row in fx["size_format"].as_array().unwrap() {
        let (b, dec) = (row[0].as_f64().unwrap(), row[1].as_u64().unwrap() as u32);
        let got = size_format(&ctx, b, dec);
        if got != opt(&row[2]) {
            failures.push(format!("size_format({b}, {dec}) = {got:?}, want {:?}", row[2]));
        }
    }
    for row in fx["number_format_i18n"].as_array().unwrap() {
        let (n, dec) = (row[0].as_f64().unwrap(), row[1].as_u64().unwrap() as u32);
        let got = number_format_i18n(&ctx, n, dec);
        if got != s(&row[2]) {
            failures.push(format!("number_format_i18n({n}, {dec}) = {got:?}, want {:?}", row[2]));
        }
    }
    for row in fx["durations"].as_array().unwrap() {
        let got = human_readable_duration(&ctx, &s(&row[0]));
        if got != opt(&row[1]) {
            failures.push(format!("human_readable_duration({:?}) = {got:?}, want {:?}", row[0], row[1]));
        }
    }
    for row in fx["checkdate"].as_array().unwrap() {
        let a = row[0].as_array().unwrap();
        let got = wp_checkdate(&ctx, &s(&a[0]), &s(&a[1]), &s(&a[2]), "x");
        if got != row[1].as_bool().unwrap() {
            failures.push(format!("wp_checkdate({a:?}) = {got}"));
        }
    }
    for row in fx["iso_offset"].as_array().unwrap() {
        let got = iso8601_timezone_to_offset(&s(&row[0]));
        if got != row[1].as_f64().unwrap() {
            failures.push(format!("iso8601_timezone_to_offset({:?}) = {got}, want {}", row[0], row[1]));
        }
    }
    for row in fx["weeks"].as_array().unwrap() {
        let got = get_weekstartend(&ctx, &s(&row[0]), Some(row[1].as_i64().unwrap()));
        let want = (row[2]["start"].as_i64().unwrap(), row[2]["end"].as_i64().unwrap());
        if (got.start, got.end) != want {
            failures.push(format!("get_weekstartend({:?}, {}) = {got:?}, want {want:?}", row[0], row[1]));
        }
    }
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn number_format_and_round_match_php_on_random_values() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/number_format.json")).unwrap();
    let mut failures = Vec::new();
    for c in &cases {
        // Floats are stored as "%.17g" strings: serde_json's float parser is not exact.
        let v: f64 = c[0].as_str().unwrap().parse().unwrap();
        let dec = c[1].as_u64().unwrap() as u32;
        let nf = number_format(v, dec, ".", ",");
        if nf != s(&c[2]) {
            failures.push(format!("number_format({v:?}, {dec}) = {nf}, want {}", c[2]));
        }
        let r = php_round(v, dec as i32);
        if r != c[3].as_str().unwrap().parse::<f64>().unwrap() {
            failures.push(format!("round({v:?}, {dec}) = {r:?}, want {}", c[3]));
        }
    }
    assert!(failures.is_empty(), "{} of {} mismatches:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
