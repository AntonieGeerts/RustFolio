//! wp-includes/block-supports/colors.php — `wp_apply_colors_support()` (preset and custom
//! text/background colors and gradients). `wp_register_colors_support()` lives in rf-blocks.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::wp_register_colors_support;

/// `wp_apply_colors_support( $block_type, $block_attributes )`.
pub fn wp_apply_colors_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let bt = Some(block_type);
    let color_support = supports_get(block_type, &["color"]);
    let color_support = if color_support.is_null() {
        Value::Bool(false)
    } else {
        color_support
    };
    if is_array(&color_support) && skip_serialization(bt, "color", None) {
        return Map::new();
    }
    let is_true = color_support == Value::Bool(true);
    let isset_truthy = |k: &str| get(&color_support, &[k]).is_some_and(truthy);
    let has_text = is_true
        || isset_truthy("text")
        || (is_array(&color_support) && !isset(&color_support, &["text"]));
    let has_background = is_true
        || isset_truthy("background")
        || (is_array(&color_support) && !isset(&color_support, &["background"]));
    let has_gradients = get(&color_support, &["gradients"]).is_some_and(truthy);
    let attrs = Value::Object(block_attributes.clone());
    let mut color_block_styles = Map::new();

    let pick = |attr: &str, kind: &str, custom_path: &[&str]| -> Value {
        let preset = block_attributes
            .get(attr)
            .map(|v| format!("var:preset|{kind}|{}", to_s(v)));
        match preset {
            Some(p) if !p.is_empty() && p != "0" => Value::String(p),
            _ => get_or_null(&attrs, custom_path),
        }
    };

    // Text colors.
    if has_text && !skip_serialization(bt, "color", Some("text")) {
        color_block_styles.insert(
            "text".into(),
            pick("textColor", "color", &["style", "color", "text"]),
        );
    }
    // Background colors.
    if has_background && !skip_serialization(bt, "color", Some("background")) {
        color_block_styles.insert(
            "background".into(),
            pick(
                "backgroundColor",
                "color",
                &["style", "color", "background"],
            ),
        );
    }
    // Gradients: background.php owns the CSS when background.gradient is supported and set.
    let has_background_gradient_support = has_support(bt, &["background", "gradient"], false);
    let has_background_gradient_value =
        !empty_opt(get(&attrs, &["style", "background", "gradient"]));
    if has_gradients
        && !skip_serialization(bt, "color", Some("gradients"))
        && !(has_background_gradient_support && has_background_gradient_value)
    {
        color_block_styles.insert(
            "gradient".into(),
            pick("gradient", "gradient", &["style", "color", "gradient"]),
        );
    }

    let mut attributes = Map::new();
    let styles =
        get_styles_with_classnames(ctx, &json!({ "color": Value::Object(color_block_styles) }));
    if let Some(c) = styles.classnames.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("class".into(), Value::String(c));
    }
    if let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}
