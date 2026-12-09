//! `date_create()` / `DateTimeZone` parity with the reference PHP 8.3 (captured with
//! `wp-php` into `tests/fixtures/date_create.json`): ~2000 inputs (absolute, relative,
//! ISO week, RFC 2822, SOAP, CLF, DST gaps and overlaps, zone suffixes) in nine zones.

use rf_core::Value;
use rf_l10n::{DateTime, TimeZone, strtotime};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/date_create.json")).expect("valid fixture")
}

/// Drops the microseconds when PHP took them from the wall clock ("now"), which the
/// capture cannot reproduce: only inputs with an explicit fraction are compared fully.
fn comparable(input: &str, formatted: &str) -> String {
    let has_fraction = input.as_bytes().windows(3).any(|w| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit());
    // "+1.5 hours" is "+1" (a UTC offset) and "5 hours": its microseconds are "now"'s.
    if has_fraction && input != "+1.5 hours" {
        return formatted.to_string();
    }
    match formatted.split_once('|') {
        Some((dt, rest)) => format!("{}|{rest}", &dt[..dt.len().min(19)]),
        None => formatted.to_string(),
    }
}

#[test]
fn date_create_matches_php() {
    let fx = fixture();
    let mut failures = Vec::new();
    let rows = fx["date_create"].as_array().unwrap();
    for row in rows {
        let input = row[0].as_str().unwrap();
        let tz_name = row[1].as_str().unwrap();
        let now = row[2].as_i64().unwrap();
        let tz = TimeZone::new(tz_name).expect("fixture zone");
        let got = DateTime::create(input, &tz, (now, 0)).map(|d| d.format("Y-m-d H:i:s.u|e|T|P|U"));
        let want = row[3].as_str();
        let ok = match (&got, want) {
            (Some(g), Some(w)) => comparable(input, g) == comparable(input, w),
            (None, None) => true,
            _ => false,
        };
        if !ok {
            failures.push(format!("date_create({input:?}, {tz_name}) = {got:?}, want {want:?}"));
        }
    }
    assert!(failures.is_empty(), "{} of {} mismatches:\n{}", failures.len(), rows.len(), failures.join("\n"));
}

#[test]
fn timezone_constructor_matches_php() {
    let fx = fixture();
    for row in fx["timezone_names"].as_array().unwrap() {
        let name = row[0].as_str().unwrap();
        if name == "Factory" {
            // Not in chrono-tz (PHP: offset 0, abbreviation "-00").
            continue;
        }
        let got = TimeZone::new(name).map(|z| z.get_name());
        assert_eq!(got.as_deref(), row[1].as_str(), "new DateTimeZone({name:?})");
    }
    for row in fx["abbreviations"].as_array().unwrap() {
        let abbr = row[0].as_str().unwrap();
        let (offset, dst) = (row[1].as_i64().unwrap(), row[2].as_bool().unwrap());
        let z = TimeZone::new(abbr).unwrap_or_else(|| panic!("abbreviation {abbr}"));
        let info = z.info_at(1_672_574_400);
        assert_eq!((info.offset as i64, info.dst), (offset, dst), "{abbr}");
        let d = DateTime::create(&format!("2023-01-01 12:00:00 {}", abbr.to_uppercase()), &TimeZone::utc(), (0, 0));
        assert_eq!(d.map(|d| d.format("Z I T e")).as_deref(), row[3].as_str(), "date_create with {abbr}");
    }
}

#[test]
fn strtotime_basics() {
    // PHP (UTC default zone, as WordPress sets it): strtotime($s, 1700000000).
    let now = 1_700_000_000;
    assert_eq!(strtotime("", now), None);
    assert_eq!(strtotime("now", now), Some(now));
    assert_eq!(strtotime("+1 day", now), Some(now + 86_400));
    assert_eq!(strtotime("2023-11-14 22:13:20", now), Some(1_700_000_000));
    assert_eq!(strtotime("first day of next month midnight", now), Some(1_701_388_800));
    assert_eq!(strtotime("last monday", now), Some(1_699_833_600));
    assert_eq!(strtotime("not a date", now), None);
}

#[test]
fn format_matches_php_across_zones_and_centuries() {
    // Every format character, negative and five-digit years, offset/abbreviation zones,
    // Europe/Dublin's (negative-DST) `I` flag and DST rules beyond 2099.
    let fx = fixture();
    let mut failures = Vec::new();
    for row in fx["formats"].as_array().unwrap() {
        let (f, ts, tz) = (row[0].as_str().unwrap(), row[1].as_i64().unwrap(), row[2].as_str().unwrap());
        let got = DateTime::from_timestamp(ts, TimeZone::new(tz).unwrap()).format(f);
        if got != row[3].as_str().unwrap() {
            failures.push(format!("format({f:?}, {ts}, {tz}) = {got:?}, want {:?}", row[3]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `wp_timezone_override_offset()`, values captured from the reference PHP in December
/// (Lord Howe on DST, St. John's on standard time).
#[test]
fn timezone_override_offset_matches_php() {
    let cases: &[(&str, Option<f64>)] = &[
        ("Asia/Kolkata", Some(5.5)),
        ("Asia/Kathmandu", Some(5.75)),
        ("America/St_Johns", Some(-3.5)),
        ("Australia/Lord_Howe", Some(11.0)),
        ("Europe/Amsterdam", Some(1.0)),
        ("UTC", Some(0.0)),
        ("Invalid/Zone", None),
        ("", None),
    ];
    for (zone, want) in cases {
        let mut ctx = rf_core::Ctx::cli(rf_core::testing::offline_app());
        ctx.request_time = 1_702_000_000; // 2023-12-08 01:46:40 UTC
        ctx.request_time_float = 1_702_000_000.0;
        let z = zone.to_string();
        rf_core::hooks::add_filter(&ctx, "pre_option_timezone_string", "test", 10, move |_, _, _| rf_core::json!(z.clone()));
        assert_eq!(rf_l10n::wp_timezone_override_offset(&ctx), *want, "{zone}");
    }
}
