//! Pure helpers vs fixtures produced by the reference PHP WordPress (`wp-php`).

use rf_blocklib_content::{media, text};
use serde_json::json;

#[test]
fn gallery_column_gap_value() {
    // [input, PHP block_core_gallery_get_column_gap_value( input, '0.5em' )]
    let fixtures = [
        ("var:preset|spacing|30", "var(--wp--preset--spacing--30)"),
        ("10px", "10px"),
        ("", "0.5em"),
        ("0", "0px"),
        ("calc(1em + var:preset|spacing|20)", "0.5em"),
        ("var(--x)", "0.5em"),
        ("var:preset|spacing|40", "var(--wp--preset--spacing--40)"),
        ("1em; color:red", "1em; color:red"),
        ("a{b}", "0.5em"),
    ];
    for (input, expected) in fixtures {
        assert_eq!(
            media::block_core_gallery_get_column_gap_value(&json!(input), "0.5em"),
            expected,
            "{input}"
        );
    }
    assert_eq!(
        media::block_core_gallery_get_column_gap_value(
            &json!({"top": "1px", "left": "var:preset|spacing|40"}),
            "0.5em"
        ),
        "var(--wp--preset--spacing--40)"
    );
    assert_eq!(
        media::block_core_gallery_get_column_gap_value(&json!({"top": "1px"}), "0.5em"),
        "0.5em"
    );
}

#[test]
fn paragraph_add_class() {
    assert_eq!(
        text::block_core_paragraph_add_class("<p>x</p><p>y</p>"),
        r#"<p class="wp-block-paragraph">x</p><p>y</p>"#
    );
    assert_eq!(text::block_core_paragraph_add_class("0"), "0");
    assert_eq!(
        text::block_core_paragraph_add_class(r#"<div><p class="a">z</p></div>"#),
        r#"<div><p class="a wp-block-paragraph">z</p></div>"#
    );
}

#[test]
fn details_fetchpriority() {
    let html = r#"<details><img src="a"><p><IMG src=b></p></details>"#;
    assert_eq!(
        text::block_core_details_set_img_fetchpriority_low(html, &json!({"attrs": {}})),
        r#"<details><img fetchpriority="low" src="a"><p><IMG fetchpriority="low" src=b></p></details>"#
    );
    assert_eq!(
        text::block_core_details_set_img_fetchpriority_low(
            html,
            &json!({"attrs": {"showContent": true}})
        ),
        html
    );
}
