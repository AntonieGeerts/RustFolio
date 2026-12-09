//! wp-includes/block-supports/dimensions.php — `wp_apply_dimensions_support()` (min height,
//! min width, height, width) and the aspect ratio `render_block` filter
//! `wp_render_dimensions_support()`. `wp_register_dimensions_support()` lives in rf-blocks.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_blocks::core_supports::wp_register_dimensions_support;

/// `wp_apply_dimensions_support( $block_type, $block_attributes )`.
pub fn wp_apply_dimensions_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let bt = Some(block_type);
    let mut attributes = Map::new();
    if skip_serialization(bt, "dimensions", None) {
        return attributes;
    }
    let block_styles = block_attributes
        .get("style")
        .cloned()
        .unwrap_or(Value::Null);
    if !truthy(&block_styles) {
        return attributes;
    }
    let mut dimensions_block_styles = Map::new();
    for feature in ["minHeight", "minWidth", "height", "width"] {
        let has = has_support(bt, &["dimensions", feature], false);
        let skip = skip_serialization(bt, "dimensions", Some(feature));
        let v = if has && !skip {
            get_or_null(&block_styles, &["dimensions", feature])
        } else {
            Value::Null
        };
        dimensions_block_styles.insert(feature.into(), v);
    }
    let styles = get_styles(
        ctx,
        &json!({ "dimensions": Value::Object(dimensions_block_styles) }),
    );
    if let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}

/// `wp_is_explicit_aspect_ratio_value( $aspect_ratio )` — a non-empty value other than `auto`.
pub fn wp_is_explicit_aspect_ratio_value(aspect_ratio: &Value) -> bool {
    if !is_string_or_number(aspect_ratio) {
        return false;
    }
    let v = php_trim(&to_s(aspect_ratio)).to_lowercase();
    !v.is_empty() && v != "auto"
}

/// `wp_render_dimensions_support( $block_content, $block )` — aspect ratio styles/classes on
/// the wrapper (and `unset` of the conflicting min-height/height or aspect-ratio).
pub fn wp_render_dimensions_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let block_type = get_block_type(ctx, block_name(block));
    let bt = block_type.as_deref();
    let block_attributes = match aget(block, "attrs") {
        Some(a) if is_array(a) => a.clone(),
        _ => Value::Object(Map::new()),
    };
    if !has_support(bt, &["dimensions", "aspectRatio"], false)
        || skip_serialization(bt, "dimensions", Some("aspectRatio"))
    {
        return block_content.to_string();
    }
    let mut dimensions_block_styles = Map::new();
    let aspect_ratio = get_or_null(&block_attributes, &["style", "dimensions", "aspectRatio"]);
    dimensions_block_styles.insert("aspectRatio".into(), aspect_ratio.clone());
    if wp_is_explicit_aspect_ratio_value(&aspect_ratio) {
        dimensions_block_styles.insert("minHeight".into(), json!("unset"));
        dimensions_block_styles.insert("height".into(), json!("unset"));
    } else if isset(&block_attributes, &["style", "dimensions", "minHeight"])
        || isset(&block_attributes, &["minHeight"])
    {
        dimensions_block_styles.insert("aspectRatio".into(), json!("unset"));
    }
    let styles = get_styles(
        ctx,
        &json!({ "dimensions": Value::Object(dimensions_block_styles) }),
    );
    let Some(css) = styles.css.filter(|c| !c.is_empty() && c != "0") else {
        return block_content.to_string();
    };
    let classnames = styles.classnames.unwrap_or_default();
    on_first_tag(block_content, |tags| {
        let existing_style = tags.get_attribute("style");
        let mut updated_style = String::new();
        if let Some(existing) = existing_style.as_ref().filter(|a| a.truthy()) {
            let existing = existing.as_str().unwrap_or("1").to_string();
            updated_style = existing.clone();
            if !existing.ends_with(';') {
                updated_style.push(';');
            }
        }
        updated_style.push_str(&css);
        tags.set_attribute("style", updated_style);
        if !classnames.is_empty() && classnames != "0" {
            for class_name in classnames.split(' ') {
                if class_name.contains("aspect-ratio")
                    && !wp_is_explicit_aspect_ratio_value(&aspect_ratio)
                {
                    continue;
                }
                tags.add_class(class_name);
            }
        }
    })
}
