//! wp-includes/block-supports/position.php — `wp_render_position_support()` (sticky / fixed
//! positioning with a generated `wp-container-N` class and block-supports CSS).
//! `wp_register_position_support()` lives in rf-blocks.

use crate::util::*;
use rf_core::{Ctx, Value, json};
use rf_themejson::GlobalContext;

pub use rf_blocks::core_supports::wp_register_position_support;

/// `wp_render_position_support( $block_content, $block )`.
pub fn wp_render_position_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let block_type = get_block_type(ctx, block_name(block));
    let has_position_support = has_support(block_type.as_deref(), &["position"], false);
    if !has_position_support || empty_opt(get(block, &["attrs", "style", "position"])) {
        return block_content.to_string();
    }
    let global_settings = rf_themejson::wp_get_global_settings_rc(ctx, &GlobalContext::default());
    let theme_has_sticky_support =
        get(&global_settings, &["position", "sticky"]) == Some(&Value::Bool(true));
    let theme_has_fixed_support =
        get(&global_settings, &["position", "fixed"]) == Some(&Value::Bool(true));
    let mut allowed_position_types: Vec<&str> = Vec::new();
    if theme_has_sticky_support {
        allowed_position_types.push("sticky");
    }
    if theme_has_fixed_support {
        allowed_position_types.push("fixed");
    }

    let style_attribute = get_or_null(block, &["attrs", "style"]);
    let class_name = wp_unique_id(ctx, "wp-container-");
    let selector = format!(".{class_name}");
    let mut position_styles: Vec<Rule> = Vec::new();
    let position_type = get(&style_attribute, &["position", "type"])
        .cloned()
        .unwrap_or(json!(""));
    let mut wrapper_classes: Vec<String> = Vec::new();

    if let Value::String(position_type) = &position_type
        && allowed_position_types.contains(&position_type.as_str())
    {
        wrapper_classes.push(class_name.clone());
        wrapper_classes.push(format!("is-position-{position_type}"));
        for side in ["top", "right", "bottom", "left"] {
            let Some(side_value) = get(&style_attribute, &["position", side]) else {
                continue;
            };
            let mut side_value = side_value.clone();
            // For fixed or sticky top positions, ensure the value includes an offset for the
            // logged in admin bar.
            if side == "top" && (position_type == "fixed" || position_type == "sticky") {
                // Ensure 0 values can be used in `calc()` calculations.
                if side_value == json!("0") || side_value == json!(0) {
                    side_value = json!("0px");
                }
                side_value = Value::String(format!(
                    "calc({} + var(--wp-admin--admin-bar--position-offset, 0px))",
                    to_s(&side_value)
                ));
            }
            position_styles.push(Rule::new(selector.clone(), vec![(side, side_value)]));
        }
        position_styles.push(Rule::new(
            selector.clone(),
            vec![
                ("position", Value::String(position_type.clone())),
                ("z-index", json!("10")),
            ],
        ));
    }

    if !position_styles.is_empty() {
        // Add to the style engine store to enqueue and render position styles.
        stylesheet_from_css_rules(ctx, &position_styles, Some("block-supports"), Some(false));
        // Inject class name to block container markup.
        let mut content = rf_html::TagProcessor::new(block_content);
        content.next_tag(());
        for class in &wrapper_classes {
            content.add_class(class);
        }
        return content.get_updated_html();
    }
    block_content.to_string()
}
