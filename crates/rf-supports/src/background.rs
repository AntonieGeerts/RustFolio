//! wp-includes/block-supports/background.php — `wp_render_background_support()`
//! (background image, size, position, repeat, attachment and gradient on the wrapper).
//! `wp_register_background_support()` lives in rf-blocks.

use crate::util::*;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::wp_register_background_support;

/// `wp_render_background_support( $block_content, $block )`.
pub fn wp_render_background_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let block_type = get_block_type(ctx, block_name(block));
    let bt = block_type.as_deref();
    let block_attributes = match aget(block, "attrs") {
        Some(a) if is_array(a) => a.clone(),
        _ => Value::Object(Map::new()),
    };
    let has_background_image_support = has_support(bt, &["background", "backgroundImage"], false);
    let has_background_gradient_support = has_support(bt, &["background", "gradient"], false);
    if (!has_background_image_support && !has_background_gradient_support)
        || !isset(&block_attributes, &["style", "background"])
    {
        return block_content.to_string();
    }
    let skip_background_image = !has_background_image_support
        || skip_serialization(bt, "background", Some("backgroundImage"));
    let skip_background_gradient =
        !has_background_gradient_support || skip_serialization(bt, "background", Some("gradient"));
    if skip_background_image && skip_background_gradient {
        return block_content.to_string();
    }
    let bg = |k: &str| get_or_null(&block_attributes, &["style", "background", k]);
    let mut background_styles = Map::new();
    if !skip_background_image {
        for k in [
            "backgroundImage",
            "backgroundSize",
            "backgroundPosition",
            "backgroundRepeat",
            "backgroundAttachment",
        ] {
            background_styles.insert(k.into(), bg(k));
        }
        if !empty(&background_styles["backgroundImage"]) {
            if background_styles["backgroundSize"].is_null() {
                background_styles.insert("backgroundSize".into(), json!("cover"));
            }
            // If the background size is set to `contain` and no position is set, set the
            // position to `center`.
            if background_styles["backgroundSize"] == json!("contain")
                && !truthy(&background_styles["backgroundPosition"])
            {
                background_styles.insert("backgroundPosition".into(), json!("50% 50%"));
            }
        }
    }
    if !skip_background_gradient {
        background_styles.insert("gradient".into(), bg("gradient"));
    }
    let styles = get_styles(
        ctx,
        &json!({ "background": Value::Object(background_styles) }),
    );
    let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") else {
        return block_content.to_string();
    };
    on_first_tag(block_content, |tags| {
        let updated_style = match tags.get_attribute("style") {
            Some(rf_html::AttributeValue::Str(existing)) if !existing.is_empty() => {
                let separator = if existing.ends_with(';') { "" } else { ";" };
                format!("{existing}{separator}{css}")
            }
            _ => css.clone(),
        };
        tags.set_attribute("style", updated_style);
        tags.add_class("has-background");
    })
}
