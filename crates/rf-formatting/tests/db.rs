//! Tests that need the reference database (a fresh copy of `wp_ref`). They are skipped
//! when the dev MySQL server is not reachable.

use rf_core::{Ctx, json};
use rf_formatting::sanitize::{SettingsErrors, sanitize_option};

fn db_up() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().expect("addr"),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

#[test]
fn sanitize_option_with_database() {
    if !db_up() {
        eprintln!("skipping: dev MySQL not reachable");
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_formatting_sanitize_option");
    rf_formatting::register(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);

    // Invalid values fall back to the stored option and record a settings error.
    let stored_siteurl = rf_core::options::get_option(&ctx, "siteurl");
    assert_eq!(
        sanitize_option(&ctx, "siteurl", &json!("not a url")),
        stored_siteurl
    );
    let stored_email = rf_core::options::get_option(&ctx, "admin_email");
    assert_eq!(
        sanitize_option(&ctx, "admin_email", &json!("nope")),
        stored_email
    );
    assert_eq!(
        sanitize_option(&ctx, "timezone_string", &json!("Mars/Olympus")),
        rf_core::options::get_option(&ctx, "timezone_string")
    );
    let errors = ctx.st::<SettingsErrors>().borrow().0.clone();
    let codes: Vec<&str> = errors.iter().map(|e| e.code.as_str()).collect();
    assert_eq!(
        codes,
        vec![
            "invalid_siteurl",
            "invalid_admin_email",
            "invalid_timezone_string"
        ]
    );
    assert_eq!(
        errors[0].message,
        "The WordPress address you entered did not appear to be a valid URL. Please enter a valid URL."
    );
    assert_eq!(
        errors[1].message,
        "The email address entered did not appear to be a valid email address. Please enter a valid email address."
    );
    assert!(errors.iter().all(|e| e.kind == "error"));

    // Valid values pass through.
    assert_eq!(
        sanitize_option(&ctx, "siteurl", &json!("http://example.com/a b")),
        json!("http://example.com/a%20b")
    );
    assert_eq!(
        sanitize_option(&ctx, "timezone_string", &json!("Europe/Amsterdam")),
        json!("Europe/Amsterdam")
    );

    // default_role checks the roles stored in `wp_user_roles`.
    assert_eq!(
        sanitize_option(&ctx, "default_role", &json!("editor")),
        json!("editor")
    );
    assert_eq!(
        sanitize_option(&ctx, "default_role", &json!("pirate")),
        json!("subscriber")
    );

    // permalink_structure without a structure tag is an error.
    let stored = rf_core::options::get_option(&ctx, "permalink_structure");
    assert_eq!(
        sanitize_option(&ctx, "permalink_structure", &json!("/static/")),
        stored
    );
    let last = ctx
        .st::<SettingsErrors>()
        .borrow()
        .0
        .last()
        .cloned()
        .expect("error");
    assert_eq!(
        last.message,
        "A structure tag is required when using custom permalinks. <a href=\"https://wordpress.org/documentation/article/customize-permalinks/#choosing-your-permalink-structure\">Learn more</a>"
    );

    // WPLANG: unknown locales fall back to the stored option, '' is allowed.
    assert_eq!(sanitize_option(&ctx, "WPLANG", &json!("")), json!(""));
    assert_eq!(
        sanitize_option(&ctx, "WPLANG", &json!("xx_YY")),
        rf_core::options::get_option(&ctx, "WPLANG")
    );

    // The sanitize_option_{$option} filter runs last.
    ctx.hooks
        .borrow_mut()
        .add_filter("sanitize_option_blogname", "t", 10, |_, v, args| {
            json!(format!(
                "{}|{}|{}",
                rf_core::php::to_php_string(&v),
                rf_core::php::to_php_string(&args[0]),
                rf_core::php::to_php_string(&args[1])
            ))
        });
    assert_eq!(
        sanitize_option(&ctx, "blogname", &json!("a&b")),
        json!("a&amp;b|blogname|a&b")
    );
}

#[test]
fn options_drive_smilies_and_balance_tags() {
    if !db_up() {
        eprintln!("skipping: dev MySQL not reachable");
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_formatting_options_flags");
    rf_formatting::register(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);
    // wp_ref: use_smilies = 1, use_balanceTags = 0.
    assert!(rf_formatting::smilies::convert_smilies(&ctx, "hi :)").contains('\u{1f642}'));
    assert_eq!(
        rf_formatting::text::balanceTags(&ctx, "<b>x", false),
        "<b>x"
    );
    assert_eq!(
        rf_formatting::text::balanceTags(&ctx, "<b>x", true),
        "<b>x</b>"
    );
    rf_core::options::update_option(&ctx, "use_smilies", json!("0"), None).expect("update");
    let ctx = Ctx::cli(ctx.app.clone());
    assert_eq!(
        rf_formatting::smilies::convert_smilies(&ctx, "hi :)"),
        "hi :)"
    );
}
