//! wp-includes/block-supports/border.php — `wp_apply_border_support()` (radius, style,
//! width, preset/custom color, per-side borders). `wp_register_border_support()` and
//! `wp_has_border_feature_support()` live in rf-blocks.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::{wp_has_border_feature_support, wp_register_border_support};

fn has_feature(bt: &BlockType, feature: &str) -> bool {
    wp_has_border_feature_support(Some(bt), feature, Value::Bool(false))
}

/// `$value .= 'px'` when `is_numeric( $value )`.
fn px_if_numeric(v: &Value) -> Value {
    let numeric = match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    };
    if numeric {
        Value::String(format!("{}px", to_s(v)))
    } else {
        v.clone()
    }
}

/// `wp_apply_border_support( $block_type, $block_attributes )`.
pub fn wp_apply_border_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let bt = Some(block_type);
    if skip_serialization(bt, "border", None) {
        return Map::new();
    }
    let attrs = Value::Object(block_attributes.clone());
    let mut border_block_styles = Map::new();
    let has_border_color_support = has_feature(block_type, "color");
    let has_border_width_support = has_feature(block_type, "width");
    let skip = |f: &str| skip_serialization(bt, "__experimentalBorder", Some(f));

    // Border radius.
    if has_feature(block_type, "radius")
        && let Some(radius) = get(&attrs, &["style", "border", "radius"])
        && !skip("radius")
    {
        border_block_styles.insert("radius".into(), px_if_numeric(radius));
    }
    // Border style.
    if has_feature(block_type, "style")
        && let Some(style) = get(&attrs, &["style", "border", "style"])
        && !skip("style")
    {
        border_block_styles.insert("style".into(), style.clone());
    }
    // Border width.
    if has_border_width_support
        && let Some(width) = get(&attrs, &["style", "border", "width"])
        && !skip("width")
    {
        border_block_styles.insert("width".into(), px_if_numeric(width));
    }
    // Border color.
    if has_border_color_support && !skip("color") {
        let preset = block_attributes
            .get("borderColor")
            .map(|v| format!("var:preset|color|{}", to_s(v)));
        let value = match preset {
            Some(p) if !p.is_empty() && p != "0" => Value::String(p),
            _ => get_or_null(&attrs, &["style", "border", "color"]),
        };
        border_block_styles.insert("color".into(), value);
    }
    // Generates styles for individual border sides.
    if has_border_color_support || has_border_width_support {
        for side in ["top", "right", "bottom", "left"] {
            let border = get_or_null(&attrs, &["style", "border", side]);
            let pick = |k: &str| match get(&border, &[k]) {
                Some(v) if !skip(k) => v.clone(),
                _ => Value::Null,
            };
            border_block_styles.insert(
                side.into(),
                json!({"width": pick("width"), "color": pick("color"), "style": pick("style")}),
            );
        }
    }

    let mut attributes = Map::new();
    let styles = get_styles(
        ctx,
        &json!({ "border": Value::Object(border_block_styles) }),
    );
    if let Some(c) = styles.classnames.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("class".into(), Value::String(c));
    }
    if let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}
