//! Unit tests of the pure helpers, with expected values captured from the PHP oracle
//! (`wp-php`, WordPress 7.1.5).

use crate::navigation::*;
use rf_core::{Map, Value, json};

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn layout_custom_property_declarations() {
    let fixtures = [
        (Value::Null, ["flex-start", "row", "wrap", "flex-start", "center"]),
        (json!("x"), ["flex-start", "row", "wrap", "flex-start", "center"]),
        (json!([]), ["flex-start", "row", "wrap", "flex-start", "center"]),
        (json!({"justifyContent": "center"}), ["center", "row", "wrap", "center", "center"]),
        (json!({"justifyContent": "right", "orientation": "vertical"}), ["flex-end", "column", "wrap", "flex-end", "flex-end"]),
        (json!({"justifyContent": "left", "orientation": "vertical", "flexWrap": "nowrap"}), ["flex-start", "column", "nowrap", "initial", "flex-start"]),
        (json!({"justifyContent": 5}), ["flex-start", "row", "wrap", "flex-start", "center"]),
        (json!({"justifyContent": "space-between", "orientation": "vertical"}), ["space-between", "column", "wrap", "space-between", "flex-start"]),
        (json!({"justifyContent": "bogus"}), ["flex-start", "row", "wrap", "flex-start", "center"]),
    ];
    for (layout, expected) in fixtures {
        let got = block_core_navigation_get_layout_custom_property_declarations(&layout);
        let keys: Vec<&str> = got.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "--navigation-layout-justification-setting",
                "--navigation-layout-direction",
                "--navigation-layout-wrap",
                "--navigation-layout-justify",
                "--navigation-layout-align"
            ]
        );
        let values: Vec<&str> = got.values().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(values, expected, "{layout}");
    }
}

#[test]
fn submenu_visibility() {
    let fixtures = [
        (json!({}), "hover"),
        (json!({"openSubmenusOnClick": true}), "click"),
        (json!({"openSubmenusOnClick": false, "submenuVisibility": "click"}), "hover"),
        (json!({"openSubmenusOnClick": null, "submenuVisibility": "always"}), "always"),
        (json!({"openSubmenusOnClick": 0}), "hover"),
        (json!({"openSubmenusOnClick": "0"}), "hover"),
    ];
    for (attrs, expected) in fixtures {
        assert_eq!(block_core_navigation_get_submenu_visibility(&map(attrs.clone())), expected, "{attrs}");
        assert_eq!(crate::navigation_link::block_core_navigation_submenu_get_submenu_visibility(&map(attrs.clone())), expected);
        assert_eq!(crate::page_list::block_core_page_list_get_submenu_visibility(&map(attrs)), expected);
    }
}

#[test]
fn typographic_presets_backcompatibility() {
    let pb = json!({"blockName": "core/navigation", "attrs": {"style": {"typography": {
        "fontStyle": "var:preset|font-style|italic", "fontWeight": 700,
        "textDecoration": "var:preset|text-decoration|strikethrough", "textTransform": ""
    }}}});
    let expected = json!({"blockName": "core/navigation", "attrs": {"style": {"typography": {
        "fontStyle": "italic", "fontWeight": 700, "textDecoration": "line-through", "textTransform": ""
    }}}});
    assert_eq!(block_core_navigation_typographic_presets_backcompatibility(pb), expected);
    let other = json!({"blockName": "core/group", "attrs": {"style": {"typography": {"fontStyle": "var:preset|font-style|italic"}}}});
    assert_eq!(block_core_navigation_typographic_presets_backcompatibility(other.clone()), other);
}

#[test]
fn css_colors_and_font_sizes() {
    let c = block_core_navigation_build_css_colors(&map(json!({
        "textColor": "a", "customTextColor": "#1", "customBackgroundColor": "#2",
        "overlayTextColor": null, "customOverlayBackgroundColor": "#3"
    })));
    assert_eq!(c.css_classes, ["has-text-color", "has-a-color", "has-background"]);
    assert_eq!(c.inline_styles, "background-color: #2;");
    assert_eq!(c.overlay_css_classes, ["has-text-color", "has--color", "has-background"]);
    assert_eq!(c.overlay_inline_styles, "background-color: #3;");
    let (classes, inline) = block_core_navigation_build_css_font_sizes(&map(json!({"customFontSize": 17})));
    assert!(classes.is_empty());
    assert_eq!(inline, "font-size: 17px;");
}

#[test]
fn filter_out_empty_blocks_and_tree_search() {
    let blocks = rf_blocks::parse_blocks("\n\n<!-- wp:group --><div><!-- wp:navigation /--></div><!-- /wp:group -->\n\n<!-- wp:page-list /-->");
    let filtered = block_core_navigation_filter_out_empty_blocks(blocks);
    let names: Vec<_> = filtered.iter().map(|b| b.block_name.clone().unwrap_or_default()).collect();
    assert_eq!(names, ["core/group", "core/page-list"]);
    assert!(block_core_navigation_block_tree_has_block_type(&filtered, "core/navigation", &[]));
    assert!(!block_core_navigation_block_tree_has_block_type(&filtered, "core/navigation", &["core/group"]));
}
