//! The core block supports of wp-includes/block-supports/ as far as they need nothing
//! outside this crate.
//!
//! WordPress registers its supports when wp-settings.php loads (before plugins), in this
//! order: `align`, `custom-classname`, `generated-classname`, `colors`, `typography`,
//! `border`, `layout`, `position`, `spacing`, `dimensions`, `duotone`, `shadow`,
//! `background`, `block-style-variation`, `aria-label`, `anchor`, `custom-css`.
//! [`register_core_block_supports`] registers all of them in that order, so the support
//! attributes (`style`, `className`, `backgroundColor` ...) and the wrapper attributes from
//! [`crate::get_block_wrapper_attributes`] come out in WordPress' order.
//!
//! * Fully ported here: `align`, `custom-classname`, `generated-classname`, `aria-label`,
//!   `anchor` (both `register_attribute` and `apply`).
//! * `register_attribute` only (identical to PHP): `colors`, `typography`, `border`,
//!   `layout`, `position`, `spacing`, `dimensions`, `duotone`, `shadow`, `background`,
//!   `custom-css`. Their `apply` halves need the style engine / global settings; the
//!   crates porting them install them with [`crate::set_block_support_apply`], which keeps
//!   the registration order and the `register_attribute` half.

use crate::block_type::{block_has_support, BlockType};
use crate::supports::{BlockSupportConfig, BlockSupportsRegistry};
use rf_core::hooks::{apply_filters_str, has_filter};
use rf_core::php::truthy;
use rf_core::{Ctx, Value};
use serde_json::{json, Map};
use std::sync::Arc;

/// Core support names in WordPress' registration order (wp-settings.php include order).
pub const CORE_BLOCK_SUPPORTS: &[&str] = &[
    "align",
    "custom-classname",
    "generated-classname",
    "colors",
    "typography",
    "border",
    "layout",
    "position",
    "spacing",
    "dimensions",
    "duotone",
    "shadow",
    "background",
    "block-style-variation",
    "aria-label",
    "anchor",
    "custom-css",
];

fn add_attr(bt: &mut BlockType, name: &str, schema: Value) {
    if !bt.attributes.contains_key(name) {
        bt.attributes.insert(name.to_string(), schema);
    }
}

/// `$block_type->supports[ $key ] ?? false`.
fn support_or_false(bt: &BlockType, key: &str) -> Value {
    bt.supports.as_ref().and_then(|s| s.get(key)).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Bool(false))
}

/// `$array[ $key ] ?? false` on an arbitrary value.
fn key_or_false(v: &Value, key: &str) -> Value {
    v.get(key).filter(|x| !x.is_null()).cloned().unwrap_or(Value::Bool(false))
}

fn is_php_array(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

/// `wp_register_alignment_support( $block_type )`.
pub fn wp_register_alignment_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["align"], json!(false)) {
        add_attr(bt, "align", json!({"type": "string", "enum": ["left", "center", "right", "wide", "full", ""]}));
    }
}

/// `wp_apply_alignment_support( $block_type, $block_attributes )`.
pub fn wp_apply_alignment_support(_ctx: &Ctx, bt: &BlockType, block_attributes: &Map<String, Value>) -> Map<String, Value> {
    let mut attributes = Map::new();
    if block_has_support(Some(bt), &["align"], json!(false))
        && let Some(align) = block_attributes.get("align") {
            attributes.insert("class".into(), Value::String(format!("align{}", rf_core::php::to_php_string(align))));
        }
    attributes
}

/// `wp_register_custom_classname_support( $block_type )`.
pub fn wp_register_custom_classname_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["customClassName"], json!(true)) {
        add_attr(bt, "className", json!({"type": "string"}));
    }
}

/// `wp_apply_custom_classname_support( $block_type, $block_attributes )`.
pub fn wp_apply_custom_classname_support(_ctx: &Ctx, bt: &BlockType, block_attributes: &Map<String, Value>) -> Map<String, Value> {
    let mut attributes = Map::new();
    if block_has_support(Some(bt), &["customClassName"], json!(true))
        && let Some(c) = block_attributes.get("className") {
            attributes.insert("class".into(), c.clone());
        }
    attributes
}

/// `wp_get_block_default_classname( $block_name )` — `wp-block-{name}` with `core/`
/// (and the historical `core-`) prefix dropped, filtered by `block_default_classname`.
pub fn wp_get_block_default_classname(ctx: &Ctx, block_name: &str) -> String {
    let replaced = block_name.replace('/', "-");
    let classname = format!("wp-block-{}", replaced.strip_prefix("core-").unwrap_or(&replaced));
    if !has_filter(ctx, "block_default_classname") {
        return classname;
    }
    apply_filters_str(ctx, "block_default_classname", classname, &[json!(block_name)])
}

/// `wp_apply_generated_classname_support( $block_type )`.
pub fn wp_apply_generated_classname_support(ctx: &Ctx, bt: &BlockType, _block_attributes: &Map<String, Value>) -> Map<String, Value> {
    let mut attributes = Map::new();
    if block_has_support(Some(bt), &["className"], json!(true)) {
        let block_classname = wp_get_block_default_classname(ctx, &bt.name);
        if !crate::php_json::php_empty_str(&block_classname) {
            attributes.insert("class".into(), Value::String(block_classname));
        }
    }
    attributes
}

/// `wp_should_skip_block_supports_serialization( $block_type, $feature_set, $feature )`.
pub fn wp_should_skip_block_supports_serialization(block_type: Option<&BlockType>, feature_set: &str, feature: Option<&str>) -> bool {
    let Some(bt) = block_type else { return false };
    if crate::php_json::php_empty_str(feature_set) {
        return false;
    }
    // Borrowed `_wp_array_get( $block_type->supports, $path, false )` (no copy of the map).
    let skip = bt
        .supports
        .as_ref()
        .and_then(|s| s.get(feature_set))
        .filter(|v| !v.is_null())
        .and_then(|f| crate::php_json::wp_array_get_ref(f, &["__experimentalSkipSerialization"]));
    match skip {
        Some(Value::Array(a)) => feature.is_some_and(|f| a.iter().any(|v| v.as_str() == Some(f))),
        Some(Value::Object(m)) => feature.is_some_and(|f| m.values().any(|v| v.as_str() == Some(f))),
        Some(other) => truthy(other),
        None => false,
    }
}

/// `wp_register_aria_label_support( $block_type )`.
pub fn wp_register_aria_label_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["ariaLabel"], json!(false)) {
        add_attr(bt, "ariaLabel", json!({"type": "string"}));
    }
}

/// `wp_apply_aria_label_support( $block_type, $block_attributes )`.
pub fn wp_apply_aria_label_support(_ctx: &Ctx, bt: &BlockType, block_attributes: &Map<String, Value>) -> Map<String, Value> {
    let mut attributes = Map::new();
    if block_attributes.is_empty() {
        return attributes;
    }
    if !block_has_support(Some(bt), &["ariaLabel"], json!(false)) || wp_should_skip_block_supports_serialization(Some(bt), "ariaLabel", None) {
        return attributes;
    }
    if let Some(v) = block_attributes.get("ariaLabel") {
        attributes.insert("aria-label".into(), v.clone());
    }
    attributes
}

/// `wp_register_anchor_support( $block_type )`.
pub fn wp_register_anchor_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["anchor"], json!(false)) {
        add_attr(bt, "anchor", json!({"type": "string"}));
    }
}

/// `wp_apply_anchor_support( $block_type, $block_attributes )`.
pub fn wp_apply_anchor_support(_ctx: &Ctx, bt: &BlockType, block_attributes: &Map<String, Value>) -> Map<String, Value> {
    let mut attributes = Map::new();
    if block_attributes.is_empty() || !block_has_support(Some(bt), &["anchor"], json!(false)) {
        return attributes;
    }
    if let Some(Value::String(anchor)) = block_attributes.get("anchor")
        && !anchor.is_empty() {
            attributes.insert("id".into(), Value::String(anchor.clone()));
        }
    attributes
}

/// `wp_register_colors_support( $block_type )`.
pub fn wp_register_colors_support(bt: &mut BlockType) {
    let color_support = support_or_false(bt, "color");
    let is_true = color_support == Value::Bool(true);
    let isset_truthy = |k: &str| color_support.get(k).is_some_and(|v| !v.is_null() && truthy(v));
    let isset = |k: &str| color_support.get(k).is_some_and(|v| !v.is_null());
    let has_text = is_true || isset_truthy("text") || (is_php_array(&color_support) && !isset("text"));
    let has_background = is_true || isset_truthy("background") || (is_php_array(&color_support) && !isset("background"));
    let has_gradients = truthy(&key_or_false(&color_support, "gradients"));
    let has_link = truthy(&key_or_false(&color_support, "link"));
    let has_button = truthy(&key_or_false(&color_support, "button"));
    let has_heading = truthy(&key_or_false(&color_support, "heading"));
    let has_color_support = has_text || has_background || has_gradients || has_link || has_button || has_heading;
    if has_color_support {
        add_attr(bt, "style", json!({"type": "object"}));
    }
    if has_background {
        add_attr(bt, "backgroundColor", json!({"type": "string"}));
    }
    if has_text {
        add_attr(bt, "textColor", json!({"type": "string"}));
    }
    if has_gradients {
        add_attr(bt, "gradient", json!({"type": "string"}));
    }
}

/// `wp_register_typography_support( $block_type )`.
pub fn wp_register_typography_support(bt: &mut BlockType) {
    let typography = support_or_false(bt, "typography");
    if !truthy(&typography) {
        return;
    }
    let has = |k: &str| truthy(&key_or_false(&typography, k));
    let has_font_family = has("__experimentalFontFamily");
    let has_font_size = has("fontSize");
    let has_any = has_font_family
        || has_font_size
        || [
            "__experimentalFontStyle",
            "__experimentalFontWeight",
            "__experimentalLetterSpacing",
            "lineHeight",
            "textAlign",
            "textColumns",
            "__experimentalTextDecoration",
            "__experimentalTextTransform",
            "textIndent",
            "__experimentalWritingMode",
        ]
        .iter()
        .any(|k| has(k));
    if has_any {
        add_attr(bt, "style", json!({"type": "object"}));
    }
    if has_font_size {
        add_attr(bt, "fontSize", json!({"type": "string"}));
    }
    if has_font_family {
        add_attr(bt, "fontFamily", json!({"type": "string"}));
    }
}

/// `wp_has_border_feature_support( $block_type, $feature, $default_value )`.
pub fn wp_has_border_feature_support(block_type: Option<&BlockType>, feature: &str, default_value: Value) -> bool {
    if let Some(bt) = block_type {
        let v = bt.supports.as_ref().and_then(|s| s.get("__experimentalBorder")).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| default_value.clone());
        if v == Value::Bool(true) {
            return true;
        }
    }
    block_has_support(block_type, &["__experimentalBorder", feature], default_value)
}

/// `wp_register_border_support( $block_type )`.
pub fn wp_register_border_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["__experimentalBorder"], json!(false)) {
        add_attr(bt, "style", json!({"type": "object"}));
    }
    if wp_has_border_feature_support(Some(bt), "color", json!(false)) {
        add_attr(bt, "borderColor", json!({"type": "string"}));
    }
}

/// `wp_register_layout_support( $block_type )`.
pub fn wp_register_layout_support(bt: &mut BlockType) {
    if block_has_support(Some(bt), &["layout"], json!(false)) || block_has_support(Some(bt), &["__experimentalLayout"], json!(false)) {
        add_attr(bt, "layout", json!({"type": "object"}));
    }
}

/// `wp_register_position_support`, `wp_register_spacing_support` and
/// `WP_Duotone::register_duotone_support`: add `style` when the feature is supported.
fn register_style_if_supported(bt: &mut BlockType, feature: &[&str], default_value: Value) {
    if block_has_support(Some(bt), feature, default_value) {
        add_attr(bt, "style", json!({"type": "object"}));
    }
}

/// `wp_register_position_support( $block_type )`.
pub fn wp_register_position_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["position"], json!(false));
}

/// `wp_register_spacing_support( $block_type )`.
pub fn wp_register_spacing_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["spacing"], json!(false));
}

/// `wp_register_dimensions_support( $block_type )`.
pub fn wp_register_dimensions_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["dimensions"], json!(false));
}

/// `WP_Duotone::register_duotone_support( $block_type )`.
pub fn register_duotone_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["filter", "duotone"], Value::Null);
}

/// `wp_register_shadow_support( $block_type )`. Faithful to PHP, which only (re)sets
/// `style`/`shadow` when they already exist.
pub fn wp_register_shadow_support(bt: &mut BlockType) {
    if !block_has_support(Some(bt), &["shadow"], json!(false)) {
        return;
    }
    if bt.attributes.contains_key("style") {
        bt.attributes.insert("style".into(), json!({"type": "object"}));
    }
    if bt.attributes.contains_key("shadow") {
        bt.attributes.insert("shadow".into(), json!({"type": "string"}));
    }
}

/// `wp_register_background_support( $block_type )`.
pub fn wp_register_background_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["background"], json!(false));
}

/// `wp_register_custom_css_support( $block_type )` (`customCSS` defaults to supported).
pub fn wp_register_custom_css_support(bt: &mut BlockType) {
    register_style_if_supported(bt, &["customCSS"], json!(true));
}

/// Registers the core supports in WordPress' order (see the module docs).
pub fn register_core_block_supports(reg: &mut BlockSupportsRegistry) {
    type Reg = fn(&mut BlockType);
    type Apply = fn(&Ctx, &BlockType, &Map<String, Value>) -> Map<String, Value>;
    let table: [(&str, Option<Reg>, Option<Apply>); 17] = [
        ("align", Some(wp_register_alignment_support), Some(wp_apply_alignment_support)),
        ("custom-classname", Some(wp_register_custom_classname_support), Some(wp_apply_custom_classname_support)),
        ("generated-classname", None, Some(wp_apply_generated_classname_support)),
        ("colors", Some(wp_register_colors_support), None),
        ("typography", Some(wp_register_typography_support), None),
        ("border", Some(wp_register_border_support), None),
        ("layout", Some(wp_register_layout_support), None),
        ("position", Some(wp_register_position_support), None),
        ("spacing", Some(wp_register_spacing_support), None),
        ("dimensions", Some(wp_register_dimensions_support), None),
        ("duotone", Some(register_duotone_support), None),
        ("shadow", Some(wp_register_shadow_support), None),
        ("background", Some(wp_register_background_support), None),
        ("block-style-variation", None, None),
        ("aria-label", Some(wp_register_aria_label_support), Some(wp_apply_aria_label_support)),
        ("anchor", Some(wp_register_anchor_support), Some(wp_apply_anchor_support)),
        ("custom-css", Some(wp_register_custom_css_support), None),
    ];
    for (name, register_attribute, apply) in table {
        reg.register(
            name,
            BlockSupportConfig {
                name: name.to_string(),
                register_attribute: register_attribute.map(|f| Arc::new(f) as crate::supports::RegisterAttributeFn),
                apply: apply.map(|f| Arc::new(f) as crate::supports::ApplySupportFn),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_classname() {
        let ctx = Ctx::cli(rf_core::testing::offline_app());
        assert_eq!(wp_get_block_default_classname(&ctx, "core/paragraph"), "wp-block-paragraph");
        assert_eq!(wp_get_block_default_classname(&ctx, "core-embed/youtube"), "wp-block-embed-youtube");
        assert_eq!(wp_get_block_default_classname(&ctx, "my-plugin/x"), "wp-block-my-plugin-x");
    }

    #[test]
    fn skip_serialization() {
        let mut bt = BlockType::empty("a/b");
        bt.supports = json!({"ariaLabel": {"__experimentalSkipSerialization": true}, "color": {"__experimentalSkipSerialization": ["text"]}}).as_object().cloned();
        assert!(wp_should_skip_block_supports_serialization(Some(&bt), "ariaLabel", None));
        assert!(wp_should_skip_block_supports_serialization(Some(&bt), "color", Some("text")));
        assert!(!wp_should_skip_block_supports_serialization(Some(&bt), "color", Some("background")));
        assert!(!wp_should_skip_block_supports_serialization(Some(&bt), "spacing", None));
    }
}
