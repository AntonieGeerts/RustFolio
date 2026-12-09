//! wp-includes/block-supports/spacing.php — `wp_apply_spacing_support()` (padding and
//! margin, custom or `var:preset|spacing|*`). `wp_register_spacing_support()` lives in
//! rf-blocks.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::wp_register_spacing_support;

/// `wp_apply_spacing_support( $block_type, $block_attributes )`.
pub fn wp_apply_spacing_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let bt = Some(block_type);
    let mut attributes = Map::new();
    if skip_serialization(bt, "spacing", None) {
        return attributes;
    }
    let has_padding_support = has_support(bt, &["spacing", "padding"], false);
    let has_margin_support = has_support(bt, &["spacing", "margin"], false);
    let block_styles = block_attributes
        .get("style")
        .cloned()
        .unwrap_or(Value::Null);
    if !truthy(&block_styles) {
        return attributes;
    }
    let skip_padding = skip_serialization(bt, "spacing", Some("padding"));
    let skip_margin = skip_serialization(bt, "spacing", Some("margin"));
    let mut padding = Value::Null;
    let mut margin = Value::Null;
    if has_padding_support && !skip_padding {
        padding = get_or_null(&block_styles, &["spacing", "padding"]);
    }
    if has_margin_support && !skip_margin {
        margin = get_or_null(&block_styles, &["spacing", "margin"]);
    }
    let styles = get_styles(
        ctx,
        &json!({ "spacing": { "padding": padding, "margin": margin } }),
    );
    if let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}
