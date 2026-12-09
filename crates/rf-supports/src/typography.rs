//! wp-includes/block-supports/typography.php — the `apply` half of the typography support,
//! `wp_typography_get_preset_inline_style_value()` and the fluid typography `render_block`
//! filter `wp_render_typography_support()` (hooked in default-filters.php).
//!
//! The fluid typography maths (`wp_get_typography_value_and_unit()`,
//! `wp_get_computed_fluid_typography_value()`, `wp_get_typography_font_size_value()`) live in
//! rf-themejson and are re-exported here.

use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};

pub use rf_themejson::typography::{
    FluidTypographyArgs, ValueAndUnit, ValueAndUnitOptions, wp_get_computed_fluid_typography_value,
    wp_get_typography_font_size_value, wp_get_typography_value_and_unit,
};

pub use rf_blocks::core_supports::wp_register_typography_support;

/// The `typography` support features: (support key, attribute key / skip feature name).
const FEATURES: &[(&str, &str)] = &[
    ("__experimentalFontFamily", "fontFamily"),
    ("fontSize", "fontSize"),
    ("__experimentalFontStyle", "fontStyle"),
    ("__experimentalFontWeight", "fontWeight"),
    ("__experimentalLetterSpacing", "letterSpacing"),
    ("lineHeight", "lineHeight"),
    ("textAlign", "textAlign"),
    ("textColumns", "textColumns"),
    ("__experimentalTextDecoration", "textDecoration"),
    ("__experimentalTextTransform", "textTransform"),
    ("textIndent", "textIndent"),
    ("__experimentalWritingMode", "writingMode"),
];

/// `wp_apply_typography_support( $block_type, $block_attributes )`.
pub fn wp_apply_typography_support(
    ctx: &Ctx,
    block_type: &BlockType,
    block_attributes: &Map<String, Value>,
) -> Map<String, Value> {
    let mut attributes = Map::new();
    let typography_supports = supports_get(block_type, &["typography"]);
    if !truthy(&typography_supports) {
        return attributes;
    }
    let bt = Some(block_type);
    if skip_serialization(bt, "typography", None) {
        return attributes;
    }
    let has = |support_key: &str| get(&typography_supports, &[support_key]).is_some_and(truthy);
    let skip = |feature: &str| skip_serialization(bt, "typography", Some(feature));
    let attrs = Value::Object(block_attributes.clone());
    let style_typography = |k: &str| get(&attrs, &["style", "typography", k]);

    let mut styles = Map::new();
    for (support_key, feature) in FEATURES {
        if !has(support_key) || skip(feature) {
            continue;
        }
        match *feature {
            "fontSize" => {
                let preset = block_attributes
                    .get("fontSize")
                    .map(|v| format!("var:preset|font-size|{}", to_s(v)));
                let value = match preset {
                    Some(p) if !p.is_empty() => Value::String(p),
                    _ => wp_get_typography_font_size_value(
                        ctx,
                        &json!({"size": get_or_null(&attrs, &["style", "typography", "fontSize"])}),
                        &json!([]),
                    ),
                };
                styles.insert("fontSize".into(), value);
            }
            "fontFamily" => {
                let preset = block_attributes
                    .get("fontFamily")
                    .map(|v| format!("var:preset|font-family|{}", to_s(v)));
                let custom = style_typography("fontFamily")
                    .map(|v| wp_typography_get_preset_inline_style_value(v, "font-family"))
                    .unwrap_or(Value::Null);
                let value = match preset {
                    Some(p) if !p.is_empty() => Value::String(p),
                    _ => custom,
                };
                styles.insert("fontFamily".into(), value);
            }
            "fontStyle" | "fontWeight" | "textDecoration" | "textTransform" | "letterSpacing" => {
                if let Some(v) = style_typography(feature) {
                    let css_property = wp_to_kebab_case(feature);
                    styles.insert(
                        (*feature).into(),
                        wp_typography_get_preset_inline_style_value(v, &css_property),
                    );
                }
            }
            "lineHeight" | "textAlign" => {
                styles.insert(
                    (*feature).into(),
                    get_or_null(&attrs, &["style", "typography", feature]),
                );
            }
            "textColumns" | "writingMode" | "textIndent" => {
                if let Some(v) = style_typography(feature) {
                    styles.insert((*feature).into(), v.clone());
                }
            }
            _ => {}
        }
    }
    // PHP builds the array in a fixed order, independent of the FEATURES table.
    let order = [
        "fontSize",
        "fontFamily",
        "fontStyle",
        "fontWeight",
        "lineHeight",
        "textAlign",
        "textColumns",
        "textDecoration",
        "textTransform",
        "letterSpacing",
        "writingMode",
        "textIndent",
    ];
    let mut typography_block_styles = Map::new();
    for k in order {
        if let Some(v) = styles.remove(k) {
            typography_block_styles.insert(k.into(), v);
        }
    }

    let out = get_styles_with_classnames(
        ctx,
        &json!({ "typography": Value::Object(typography_block_styles) }),
    );
    let mut classnames: Vec<String> = Vec::new();
    if let Some(c) = out
        .classnames
        .as_ref()
        .filter(|c| !c.is_empty() && c.as_str() != "0")
    {
        classnames.push(c.clone());
    }
    if has("textAlign")
        && !skip("textAlign")
        && let Some(align) = style_typography("textAlign")
    {
        classnames.push(format!("has-text-align-{}", to_s(align)));
    }
    if !classnames.is_empty() {
        attributes.insert("class".into(), Value::String(classnames.join(" ")));
    }
    if let Some(css) = out.css.filter(|c| !c.is_empty() && c != "0") {
        attributes.insert("style".into(), Value::String(css));
    }
    attributes
}

/// `wp_typography_get_preset_inline_style_value( $style_value, $css_property )` —
/// `var:preset|font-family|body` → `var(--wp--preset--font-family--body);`.
pub fn wp_typography_get_preset_inline_style_value(
    style_value: &Value,
    css_property: &str,
) -> Value {
    let needle = format!("var:preset|{css_property}|");
    if empty(style_value) || !to_s(style_value).contains(&needle) {
        return style_value.clone();
    }
    let s = to_s(style_value);
    let index_to_splice = s.rfind('|').map(|i| i + 1).unwrap_or(0);
    let slug = wp_to_kebab_case(&s[index_to_splice..]);
    Value::String(format!("var(--wp--preset--{css_property}--{slug});"))
}

/// `wp_render_typography_support( $block_content, $block )` — fit-text directives and the
/// fluid font size of custom font sizes.
pub fn wp_render_typography_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    if get(block, &["attrs", "fitText"]).is_some_and(|v| !empty(v)) && !ctx.is_admin() {
        rf_assets::script_modules::wp_enqueue_script_module_id(
            ctx,
            "@wordpress/block-editor/utils/fit-text-frontend",
        );
        let mut content = block_content.to_string();
        if !rf_blocks::php_json::php_empty_str(block_content) {
            let mut p = rf_html::TagProcessor::new(block_content);
            if p.next_tag(()) {
                if !p
                    .get_attribute("data-wp-interactive")
                    .is_some_and(|a| a.truthy())
                {
                    p.set_attribute("data-wp-interactive", true);
                }
                p.set_attribute(
                    "data-wp-context---core-fit-text",
                    "core/fit-text::{\"fontSize\":\"\"}",
                );
                p.set_attribute(
                    "data-wp-init---core-fit-text",
                    "core/fit-text::callbacks.init",
                );
                p.set_attribute(
                    "data-wp-style--font-size",
                    "core/fit-text::context.fontSize",
                );
                content = p.get_updated_html();
            }
        }
        // fitText supersedes any other typography features.
        return content;
    }
    let Some(custom_font_size) = get(block, &["attrs", "style", "typography", "fontSize"]) else {
        return block_content.to_string();
    };
    let fluid_font_size =
        wp_get_typography_font_size_value(ctx, &json!({"size": custom_font_size}), &json!([]));
    // Checks that $fluid_font_size does not match $custom_font_size, which means it's been
    // mutated by the fluid font size functions.
    if !empty(&fluid_font_size)
        && !rf_blocks::php_json::php_identical(&fluid_font_size, custom_font_size)
    {
        let custom = to_s(custom_font_size);
        let pattern = format!(r"font-size\s*:\s*{}\s*;?", regex::escape(&custom));
        if let Some(re) = cached_regex(&pattern) {
            let replacement = format!("font-size:{};", esc_attr(ctx, &to_s(&fluid_font_size)));
            return re
                .replacen(block_content, 1, regex::NoExpand(&replacement))
                .into_owned();
        }
    }
    block_content.to_string()
}
