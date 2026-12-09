//! wp-includes/block-supports/custom-css.php: per-block custom CSS (`attrs.style.css`,
//! `customCSS` support).
//!
//! `render_block_data` scopes the CSS to a `wp-custom-css-<hash>` class and adds it to the
//! `wp-block-custom-css` inline style; `render_block` adds `has-custom-css` and the class to
//! the wrapper. For users without `edit_css`, `wp_strip_custom_css_from_blocks()` removes
//! `style.css` from saved block attributes.

use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::{BlockParser, BlockToken};
use rf_core::{Ctx, Value};

pub use rf_blocks::core_supports::wp_register_custom_css_support;

static HTML_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"</?(?-u:\w)").expect("valid regex"));

/// `wp_render_custom_css_support_styles( $parsed_block )` — `render_block_data`.
pub fn wp_render_custom_css_support_styles(ctx: &Ctx, parsed_block: Value) -> Value {
    let custom_css = match get(&parsed_block, &["attrs", "style", "css"]) {
        Some(Value::String(s)) if !php_trim(s).is_empty() => s.clone(),
        _ => return parsed_block,
    };
    let name = get(&parsed_block, &["blockName"])
        .and_then(Value::as_str)
        .map(str::to_string);
    let block_type = get_block_type(ctx, name.as_deref());
    if !has_support(block_type.as_deref(), &["customCSS"], true) {
        return parsed_block;
    }
    // Validate CSS doesn't contain HTML markup (same validation as global styles REST API).
    // PCRE `\w` without /u is ASCII.
    if HTML_TAG_RE.is_match(&custom_css) {
        return parsed_block;
    }

    // Generate a unique class name for this block instance.
    let class_name = wp_unique_id_from_values(&parsed_block, "wp-custom-css-");
    let updated_class_name = match get(&parsed_block, &["attrs", "className"]) {
        Some(Value::String(existing)) => format!("{existing} {class_name}"),
        _ => class_name.clone(),
    };
    let mut parsed_block = parsed_block;
    array_set(
        &mut parsed_block,
        &["attrs", "className"],
        Value::String(updated_class_name),
    );

    // Process the custom CSS using the same method as global styles.
    let selector = format!(".{class_name}");
    let processed_css =
        rf_themejson::theme_json::css::process_blocks_custom_css(&custom_css, &selector);
    if !processed_css.is_empty() && processed_css != "0" {
        let handle = "wp-block-custom-css";
        if !rf_assets::styles::wp_style_is(ctx, handle, "registered") {
            rf_assets::styles::wp_register_style(
                ctx,
                handle,
                "",
                &["wp-block-library", "global-styles"],
                Value::Bool(false),
                "all",
            );
        }
        let after_styles: Vec<Value> = {
            let styles = rf_assets::styles::wp_styles(ctx);
            let s = styles.borrow();
            match s.get_data(handle, "after") {
                Some(Value::Array(a)) => a.clone(),
                Some(Value::Object(m)) => m.values().cloned().collect(),
                _ => Vec::new(),
            }
        };
        if !after_styles
            .iter()
            .any(|v| v.as_str() == Some(processed_css.as_str()))
        {
            rf_assets::styles::wp_add_inline_style(ctx, handle, &processed_css);
        }
    }
    parsed_block
}

/// `wp_enqueue_block_custom_css()` — `wp_enqueue_scripts` (priority 1).
pub fn wp_enqueue_block_custom_css(ctx: &Ctx) {
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-block-custom-css");
}

/// `wp_render_custom_css_class_name( $block_content, $block )` — `render_block`.
pub fn wp_render_custom_css_class_name(block_content: &str, block: &Value) -> String {
    let class_name_prefix = "wp-custom-css-";
    let Some(Value::String(class_name_attr)) = get(block, &["attrs", "className"]) else {
        return block_content.to_string();
    };
    if !class_name_attr.contains(class_name_prefix) {
        return block_content.to_string();
    }
    // Parse out the 'wp-custom-css-*' class name added by
    // wp_render_custom_css_support_styles() (strtok with " \t\f\r\n").
    let matched = class_name_attr
        .split([' ', '\t', '\x0C', '\r', '\n'])
        .filter(|t| !t.is_empty())
        .find(|t| t.starts_with(class_name_prefix))
        .map(str::to_string);
    let Some(matched) = matched else {
        return block_content.to_string();
    };
    on_first_tag(block_content, |tags| {
        tags.add_class("has-custom-css");
        tags.add_class(&matched);
    })
}

/// `wp_strip_custom_css_from_blocks( $content )` — removes `style.css` from the block
/// attributes of slashed post content (`content_save_pre` / `content_filtered_save_pre`).
pub fn wp_strip_custom_css_from_blocks(content: &str) -> String {
    if !rf_blocks::serialize::has_blocks(content) {
        return content.to_string();
    }
    let unslashed = rf_formatting::phpfn::stripslashes(content);
    let end = unslashed.len();
    let mut parser = BlockParser::new(&unslashed);
    parser.offset = 0;
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    while parser.offset < end {
        let (mut attrs, start_offset, token_length) = match parser.next_token() {
            BlockToken::NoMoreTokens => break,
            BlockToken::BlockCloser(_, s, l) => {
                parser.offset = s + l;
                continue;
            }
            BlockToken::BlockOpener(_, a, s, l) | BlockToken::VoidBlock(_, a, s, l) => (a, s, l),
        };
        parser.offset = start_offset + token_length;
        if !isset(&attrs, &["style", "css"]) {
            continue;
        }
        // Remove css and clean up empty style.
        if let Some(Value::Object(style)) = attrs.get_mut("style") {
            style.shift_remove("css");
        }
        if empty_opt(get(&attrs, &["style"]))
            && let Value::Object(m) = &mut attrs
        {
            m.shift_remove("style");
        }
        // Locate the JSON portion within the token.
        let token_string = &unslashed.as_bytes()[start_offset..start_offset + token_length];
        let json_rel_start = token_string
            .iter()
            .position(|&b| b == b'{')
            .unwrap_or(token_string.len());
        let json_rel_end = token_string.iter().rposition(|&b| b == b'}').unwrap_or(0);
        let json_start = start_offset + json_rel_start;
        let json_length = (json_rel_end + 1).saturating_sub(json_rel_start);
        // Re-encode attributes. If attrs is now empty, remove JSON and trailing space.
        if empty(&attrs) {
            replacements.push((json_start, json_length + 1, String::new()));
        } else {
            replacements.push((
                json_start,
                json_length,
                rf_blocks::serialize::serialize_block_attributes(&attrs),
            ));
        }
    }
    if replacements.is_empty() {
        return content.to_string();
    }
    // Build the result by splicing replacements into the original string.
    let bytes = unslashed.as_bytes();
    let mut result: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut was_at = 0usize;
    for (offset, length, new_json) in replacements {
        if offset > was_at {
            result.extend_from_slice(&bytes[was_at.min(end)..offset.min(end)]);
        }
        result.extend_from_slice(new_json.as_bytes());
        was_at = offset + length;
    }
    if was_at < end {
        result.extend_from_slice(&bytes[was_at..]);
    }
    rf_formatting::phpfn::addslashes(&String::from_utf8_lossy(&result))
}

/// `wp_custom_css_kses_init_filters()`.
pub fn wp_custom_css_kses_init_filters(ctx: &Ctx) {
    for tag in ["content_save_pre", "content_filtered_save_pre"] {
        rf_core::hooks::add_filter(
            ctx,
            tag,
            "wp_strip_custom_css_from_blocks",
            8,
            |_ctx, v, _| match &v {
                Value::String(s) => Value::String(wp_strip_custom_css_from_blocks(s)),
                _ => v,
            },
        );
    }
}

/// `wp_custom_css_remove_filters()`.
pub fn wp_custom_css_remove_filters(ctx: &Ctx) {
    for tag in ["content_save_pre", "content_filtered_save_pre"] {
        rf_core::hooks::remove_filter(ctx, tag, "wp_strip_custom_css_from_blocks", Some(8));
    }
}

/// `wp_custom_css_kses_init()` — `init` (priority 20) and `set_current_user`.
pub fn wp_custom_css_kses_init(ctx: &Ctx) {
    wp_custom_css_remove_filters(ctx);
    if !rf_models::capabilities::current_user_can(ctx, "edit_css", &[]) {
        wp_custom_css_kses_init_filters(ctx);
    }
}

/// `wp_custom_css_force_filtered_html_on_import_filter( $arg )` —
/// `force_filtered_html_on_import` (priority 999).
pub fn wp_custom_css_force_filtered_html_on_import_filter(ctx: &Ctx, arg: Value) -> Value {
    if truthy(&arg) {
        wp_custom_css_kses_init_filters(ctx);
    }
    arg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_name_render() {
        let b = rf_core::json!({"attrs": {"className": "foo wp-custom-css-abc12345"}});
        assert_eq!(
            wp_render_custom_css_class_name("<p>x</p>", &b),
            "<p class=\"has-custom-css wp-custom-css-abc12345\">x</p>"
        );
    }

    #[test]
    fn strip_css() {
        let c = r#"<!-- wp:group {"style":{"css":"color:red"}} --><div></div><!-- /wp:group --><!-- wp:p {"style":{"css":"x","color":{"text":"red"}}} /-->"#;
        assert_eq!(
            wp_strip_custom_css_from_blocks(c),
            r#"<!-- wp:group --><div></div><!-- /wp:group --><!-- wp:p {\"style\":{\"color\":{\"text\":\"red\"}}} /-->"#
        );
    }
}
