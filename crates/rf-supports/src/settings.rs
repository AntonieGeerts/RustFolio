//! wp-includes/block-supports/settings.php — per-block theme.json settings
//! (`attrs.settings`, `__experimentalSettings` support): preset CSS variables and classes
//! scoped to a `wp-settings-<md5>` class, printed with `wp_enqueue_block_support_styles()`.

use crate::util::*;
use rf_core::{Ctx, Value, json};
use rf_themejson::GetStylesheetOptions;
use rf_themejson::theme_json::ThemeJson;
use rf_themejson::theme_json::consts::LATEST_SCHEMA;

/// `_wp_get_presets_class_name( $block )` — `wp-settings-` + md5 of the PHP-serialized block.
pub fn _wp_get_presets_class_name(block: &Value) -> String {
    format!("wp-settings-{}", md5(&rf_core::php::serialize(block)))
}

/// `_wp_add_block_level_presets_class( $block_content, $block )` — a `render_block` filter
/// adding the presets class to the wrapper of blocks with `attrs.settings`.
pub fn _wp_add_block_level_presets_class(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    if rf_blocks::php_json::php_empty_str(block_content) {
        return block_content.to_string();
    }
    // Return early if the block doesn't have support for settings.
    let block_type = get_block_type(ctx, block_name(block));
    if !has_support(block_type.as_deref(), &["__experimentalSettings"], false) {
        return block_content.to_string();
    }
    // Return early if no settings are found on the block attributes.
    if empty_opt(get(block, &["attrs", "settings"])) {
        return block_content.to_string();
    }
    // Like the layout hook this assumes the hook only applies to blocks with a single
    // wrapper.
    let class = _wp_get_presets_class_name(block);
    on_first_tag(block_content, |tags| {
        tags.add_class(&class);
    })
}

/// `_wp_add_block_level_preset_styles( $pre_render, $block )` — a `pre_render_block` filter
/// that generates and enqueues the block-level preset styles. Always returns `null`.
pub fn _wp_add_block_level_preset_styles(ctx: &Ctx, block: &Value) -> Value {
    // Return early if the block has no support for descendent block styles.
    let block_type = get_block_type(ctx, block_name(block));
    if !has_support(block_type.as_deref(), &["__experimentalSettings"], false) {
        return Value::Null;
    }
    // Return early if no settings are found on the block attributes.
    let Some(block_settings) = get(block, &["attrs", "settings"]).filter(|s| !empty(s)) else {
        return Value::Null;
    };
    let class_name = format!(".{}", _wp_get_presets_class_name(block));

    // The root selector for preset variables needs to target every possible block selector
    // in order for the general setting to override any block specific setting of a parent
    // block or the site root.
    let mut variables_root_selector = String::from("*,[class*=\"wp-block\"]");
    for bt in rf_blocks::get_all_block_types(ctx) {
        // Only append selectors for blocks using custom selectors (not `wp-block-<name>`).
        let has_custom_selector = matches!(
            supports_get(&bt, &["__experimentalSelector"]),
            Value::String(_)
        ) || matches!(bt.selectors.get("root"), Some(Value::String(_)));
        if has_custom_selector {
            variables_root_selector.push(',');
            variables_root_selector
                .push_str(&wp_get_block_css_selector(&bt, "root", false).unwrap_or_default());
        }
    }
    let variables_root_selector = ThemeJson::scope_selector(&class_name, &variables_root_selector);

    // Remove any potentially unsafe styles.
    let theme_json_shape = ThemeJson::remove_insecure_properties(
        ctx,
        &json!({"version": LATEST_SCHEMA, "settings": block_settings}),
        "theme",
    );
    let theme_json_object = ThemeJson::new(ctx, &theme_json_shape, "theme");

    let mut styles = String::new();
    // Include preset css variables declaration on the stylesheet.
    styles.push_str(&theme_json_object.get_stylesheet(
        ctx,
        &["variables"],
        None,
        &GetStylesheetOptions {
            root_selector: Some(variables_root_selector),
            scope: Some(class_name.clone()),
            ..Default::default()
        },
    ));
    // Include preset css classes on the stylesheet.
    styles.push_str(&theme_json_object.get_stylesheet(
        ctx,
        &["presets"],
        None,
        &GetStylesheetOptions {
            root_selector: Some(format!("{class_name},{class_name} *")),
            scope: Some(class_name.clone()),
            ..Default::default()
        },
    ));

    if !styles.is_empty() && styles != "0" {
        rf_assets::loader::wp_enqueue_block_support_styles(ctx, &styles, 10);
    }
    Value::Null
}
