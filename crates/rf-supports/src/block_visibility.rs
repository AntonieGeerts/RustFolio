//! wp-includes/block-supports/block-visibility.php: hiding blocks
//! (`metadata.blockVisibility`) entirely or per viewport (`wp-block-hidden-<viewport>`
//! classes with `display:none !important` media-query rules in the `block-supports`
//! context).

use crate::util::*;
use rf_core::{Ctx, Value, json};
use rf_themejson::GlobalContext;

/// `wp_render_block_visibility_support( $block_content, $block )` — `render_block`.
pub fn wp_render_block_visibility_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let name = get(block, &["blockName"]).and_then(Value::as_str);
    let Some(block_type) = get_block_type(ctx, name) else {
        return block_content.to_string();
    };
    let block_visibility = get(block, &["attrs", "metadata", "blockVisibility"]);

    // Hide the block whenever the value is boolean false, regardless of the block's current
    // visibility support.
    if block_visibility == Some(&Value::Bool(false)) {
        return String::new();
    }
    if !has_support(Some(&block_type), &["visibility"], true) {
        return block_content.to_string();
    }
    let Some(block_visibility) = block_visibility.filter(|v| is_array(v) && !empty(v)) else {
        return block_content.to_string();
    };
    let Some(viewport_config) =
        get(block_visibility, &["viewport"]).filter(|v| is_array(v) && !empty(v))
    else {
        return block_content.to_string();
    };

    let viewport_settings =
        rf_themejson::wp_get_global_settings(ctx, &["viewport"], &GlobalContext::default());
    let media_queries = rf_themejson::theme_json::selectors::get_viewport_media_queries(
        Some(&viewport_settings),
        true,
    );
    // Viewport states are prefixed with '@'; block visibility config keys are not.
    let viewport_media_queries: indexmap::IndexMap<String, String> = media_queries
        .into_iter()
        .map(|(k, v)| (k.trim_start_matches('@').to_string(), v))
        .collect();

    // Collect which viewport the block is hidden on (only known viewport sizes).
    let mut hidden_on: Vec<String> = Vec::new();
    for (size, is_visible) in entries(viewport_config) {
        if *is_visible == Value::Bool(false) && viewport_media_queries.contains_key(&size) {
            hidden_on.push(size);
        }
    }
    if hidden_on.is_empty() {
        return block_content.to_string();
    }
    // Maintain consistent order of viewport sizes for class name generation.
    hidden_on.sort_by(|a, b| php_compare_strings(a, b));

    let mut css_rules = Vec::new();
    let mut class_names = Vec::new();
    for size in &hidden_on {
        let visibility_class = format!("wp-block-hidden-{size}");
        css_rules.push(
            Rule::new(
                format!(".{visibility_class}"),
                vec![("display", json!("none !important"))],
            )
            .with_rules_group(viewport_media_queries.get(size).cloned()),
        );
        class_names.push(visibility_class);
    }
    stylesheet_from_css_rules(ctx, &css_rules, Some("block-supports"), Some(false));

    if block_content.is_empty() {
        return block_content.to_string();
    }
    let mut processor = rf_html::TagProcessor::new(block_content);
    if !processor.next_tag(()) {
        return block_content.to_string();
    }
    processor.add_class(&class_names.join(" "));
    // Hidden images must not be fetched with high priority.
    loop {
        if processor.get_tag().as_deref() == Some("IMG") {
            processor.set_attribute("fetchpriority", "auto");
        }
        if !processor.next_tag(()) {
            break;
        }
    }
    processor.get_updated_html()
}

/// PHP 8 `$a <=> $b` for two strings (`sort()` with `SORT_REGULAR`): numeric strings compare
/// numerically, anything else byte-wise.
fn php_compare_strings(a: &str, b: &str) -> std::cmp::Ordering {
    if rf_core::php::is_numeric(a) && rf_core::php::is_numeric(b) {
        let (x, y) = (rf_core::php::floatval(a), rf_core::php::floatval(b));
        return x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
    }
    a.as_bytes().cmp(b.as_bytes())
}
