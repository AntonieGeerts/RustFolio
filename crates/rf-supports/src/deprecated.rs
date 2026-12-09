//! The block-supports functions of wp-includes/deprecated.php (thin wrappers kept for
//! backwards compatibility). Each logs the `_deprecated_function()` notice at debug level.
//!
//! Not ported: the `wp_tinycolor_*()` colour helpers (deprecated 6.3.0, unused by core) and
//! `wp_global_styles_render_svg_filters()` (an `in_admin_header` echo that needs the admin
//! screen; [`wp_get_global_styles_svg_filters`] is re-exported from rf-themejson).

use crate::duotone;
use crate::util::*;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Value};

pub use rf_themejson::global_styles::wp_get_global_styles_svg_filters;

fn deprecated(function: &str, version: &str, replacement: Option<&str>) {
    match replacement {
        Some(r) => tracing::debug!(
            "_deprecated_function: {function}() is deprecated since version {version}! Use {r} instead."
        ),
        None => tracing::debug!(
            "_deprecated_function: {function}() is deprecated since version {version} with no alternative available."
        ),
    }
}

/// `$block_type->supports[ $feature ]['__experimentalSkipSerialization']` truthiness when the
/// support is an array (the shared body of the `wp_skip_*_serialization()` functions).
fn skip_flag(block_type: &BlockType, feature: &str) -> bool {
    let support = supports_get(block_type, &[feature]);
    is_array(&support) && get(&support, &["__experimentalSkipSerialization"]).is_some_and(truthy)
}

/// `wp_skip_border_serialization( $block_type )` (deprecated 6.0.0).
pub fn wp_skip_border_serialization(block_type: &BlockType) -> bool {
    deprecated(
        "wp_skip_border_serialization",
        "6.0.0",
        Some("wp_should_skip_block_supports_serialization()"),
    );
    skip_flag(block_type, "__experimentalBorder")
}

/// `wp_skip_dimensions_serialization( $block_type )` (deprecated 6.0.0).
pub fn wp_skip_dimensions_serialization(block_type: &BlockType) -> bool {
    deprecated(
        "wp_skip_dimensions_serialization",
        "6.0.0",
        Some("wp_should_skip_block_supports_serialization()"),
    );
    skip_flag(block_type, "__experimentalDimensions")
}

/// `wp_skip_spacing_serialization( $block_type )` (deprecated 6.0.0).
pub fn wp_skip_spacing_serialization(block_type: &BlockType) -> bool {
    deprecated(
        "wp_skip_spacing_serialization",
        "6.0.0",
        Some("wp_should_skip_block_supports_serialization()"),
    );
    skip_flag(block_type, "spacing")
}

/// `wp_typography_get_css_variable_inline_style( $attributes, $feature, $css_property )`
/// (deprecated 6.1.0) — `None` is PHP's bare `return;`.
pub fn wp_typography_get_css_variable_inline_style(
    attributes: &Value,
    feature: &str,
    css_property: &str,
) -> Option<String> {
    deprecated(
        "wp_typography_get_css_variable_inline_style",
        "6.1.0",
        Some("wp_style_engine_get_styles()"),
    );
    // Retrieve current attribute value or skip if not found.
    let style_value = get(attributes, &["style", "typography", feature]).filter(|v| truthy(v))?;
    let style_value = to_s(style_value);
    // If we don't have a preset CSS variable, we'll assume it's a regular CSS value.
    if !style_value.contains(&format!("var:preset|{css_property}|")) {
        return Some(format!("{css_property}:{style_value};"));
    }
    // We have a preset CSS variable as the style.
    let index_to_splice = style_value.rfind('|').map(|i| i + 1).unwrap_or(0);
    let slug = &style_value[index_to_splice..];
    Some(format!(
        "{css_property}:var(--wp--preset--{css_property}--{slug});"
    ))
}

/// `wp_render_duotone_filter_preset( $preset )` (deprecated 5.9.1).
pub fn wp_render_duotone_filter_preset(preset: &Value) -> String {
    deprecated(
        "wp_render_duotone_filter_preset",
        "5.9.1",
        Some("wp_get_duotone_filter_property()"),
    );
    wp_get_duotone_filter_property(preset)
}

/// `wp_get_duotone_filter_id( $preset )` (deprecated 6.3.0).
pub fn wp_get_duotone_filter_id(preset: &Value) -> String {
    deprecated("wp_get_duotone_filter_id", "6.3.0", None);
    duotone::get_filter_id_from_preset(preset)
}

/// `wp_get_duotone_filter_property( $preset )` (deprecated 6.3.0).
pub fn wp_get_duotone_filter_property(preset: &Value) -> String {
    deprecated("wp_get_duotone_filter_property", "6.3.0", None);
    duotone::get_filter_css_property_value_from_preset(preset)
}

/// `wp_get_duotone_filter_svg( $preset )` (deprecated 6.3.0).
pub fn wp_get_duotone_filter_svg(ctx: &Ctx, preset: &Value) -> String {
    deprecated(
        "wp_get_duotone_filter_svg",
        "6.3.0",
        Some("WP_Duotone::get_filter_svg_from_preset()"),
    );
    duotone::get_filter_svg_from_preset(ctx, preset)
}

/// `wp_render_duotone_support( $block_content, $block )` (deprecated 6.3.0).
pub fn wp_render_duotone_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    deprecated(
        "wp_render_duotone_support",
        "6.3.0",
        Some("WP_Duotone::render_duotone_support()"),
    );
    duotone::render_duotone_support(ctx, block_content, block)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::json;

    #[test]
    fn typography_css_variable_inline_style() {
        let attrs = json!({"style": {"typography": {
            "textDecoration": "var:preset|text-decoration|underline",
            "textTransform": "uppercase",
            "fontStyle": ""
        }}});
        assert_eq!(
            wp_typography_get_css_variable_inline_style(
                &attrs,
                "textDecoration",
                "text-decoration"
            )
            .as_deref(),
            Some("text-decoration:var(--wp--preset--text-decoration--underline);")
        );
        assert_eq!(
            wp_typography_get_css_variable_inline_style(&attrs, "textTransform", "text-transform")
                .as_deref(),
            Some("text-transform:uppercase;")
        );
        assert_eq!(
            wp_typography_get_css_variable_inline_style(&attrs, "fontStyle", "font-style"),
            None
        );
    }

    #[test]
    fn duotone_filter_property() {
        assert_eq!(
            wp_get_duotone_filter_property(
                &json!({"slug": "blue-red", "colors": ["#000", "#f00"]})
            ),
            "url(#wp-duotone-blue-red)"
        );
        assert_eq!(
            wp_render_duotone_filter_preset(&json!({"slug": "x", "colors": "unset"})),
            "unset"
        );
        assert_eq!(
            wp_get_duotone_filter_id(&json!({"slug": "x"})),
            "wp-duotone-x"
        );
    }
}
