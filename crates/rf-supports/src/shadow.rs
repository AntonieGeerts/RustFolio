//! wp-includes/block-supports/shadow.php — `wp_apply_shadow_support()`.
//! `wp_register_shadow_support()` lives in rf-blocks.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::wp_register_shadow_support;

/// `wp_apply_shadow_support( $block_type, $block_attributes )`.
pub fn wp_apply_shadow_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let bt = Some(block_type);
    let mut attributes = Map::new();
    if !has_support(bt, &["shadow"], false) || skip_serialization(bt, "shadow", None) {
        return attributes;
    }
    let attrs = Value::Object(block_attributes.clone());
    let custom_shadow = get_or_null(&attrs, &["style", "shadow"]);
    let styles = get_styles(ctx, &json!({ "shadow": custom_shadow }));
    if let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}
