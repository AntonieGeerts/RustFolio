//! Tests against a real (copied) WordPress database: options and user meta drive the
//! locale and time zone exactly like in PHP.

use rf_core::{Ctx, json};
use rf_l10n::*;

fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

#[test]
fn options_and_user_locale_from_database() {
    if !db_available() {
        eprintln!("skipping: dev MySQL not available");
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_l10n_db");
    rf_l10n::register(&mut b);
    let app = b.build();

    let ctx = Ctx::cli(app.clone());
    // Pristine install: en_US, UTC+0, "F j, Y".
    assert_eq!(get_locale(&ctx), "en_US");
    assert_eq!(wp_timezone_string(&ctx), "+00:00");
    assert_eq!(wp_date(&ctx, "F j, Y g:i a T", Some(1_700_000_000), None), "November 14, 2023 10:13 pm GMT+0000");
    assert_eq!(mysql2date(&ctx, "F j, Y", "2023-11-14 22:13:20", true).as_deref(), Some("November 14, 2023"));
    let week = get_weekstartend(&ctx, "2023-11-14 22:13:20", None);
    assert_eq!((week.start, week.end), (1_699_833_600, 1_700_438_399));

    rf_core::options::update_option(&ctx, "timezone_string", json!("Europe/Paris"), None).unwrap();
    assert_eq!(wp_timezone_string(&ctx), "Europe/Paris");
    assert_eq!(wp_date(&ctx, "Y-m-d H:i:s T", Some(1_700_000_000), None), "2023-11-14 23:13:20 CET");
    assert_eq!(get_gmt_from_date(&ctx, "2023-07-01 12:00:00", "Y-m-d H:i:s"), "2023-07-01 10:00:00");
    assert_eq!(get_date_from_gmt(&ctx, "2023-07-01 10:00:00", "Y-m-d H:i:s"), "2023-07-01 12:00:00");
    let ts: i64 = current_time(&ctx, "timestamp", false).parse().unwrap();
    // `pre_option_gmt_offset` -> wp_timezone_override_offset(): Paris' current offset (PHP
    // gives `current_time( 'timestamp' ) - time()` = 3600 in winter, 7200 in summer).
    let off = wp_timezone_override_offset(&ctx).unwrap();
    assert!(off == 1.0 || off == 2.0, "{off}");
    assert_eq!(rf_core::options::get_option(&ctx, "gmt_offset"), json!(off));
    assert_eq!(ts, ctx.time() + (off * 3600.0) as i64);

    // User locale from user meta, used in the admin.
    // wp_insert_user() already stored an empty `locale` row for the admin; get_user_meta(single)
    // returns the first row, so update it (a second INSERT would be shadowed, as in PHP).
    ctx.db().query(&format!("UPDATE {} SET meta_value = 'pl_PL' WHERE user_id = 1 AND meta_key = 'locale'", ctx.db().usermeta()), ()).unwrap();
    let ctx = Ctx::cli(app.clone());
    ctx.set_current_user_id(1);
    assert_eq!(get_user_locale(&ctx, 0), "pl_PL");
    assert_eq!(get_user_locale(&ctx, 99), "en_US");
    assert_eq!(determine_locale(&ctx), "en_US");
    set_request_env(&ctx, RequestEnv { is_admin: Some(true), ..Default::default() });
    assert_eq!(determine_locale(&ctx), "pl_PL");

    // WPLANG option.
    rf_core::options::update_option(&ctx, "WPLANG", json!("de_DE"), None).unwrap();
    let ctx = Ctx::cli(app);
    assert_eq!(get_locale(&ctx), "de_DE");
    // No de_DE language pack installed: strings stay English.
    assert_eq!(__(&ctx, "January", "default"), "January");
}
