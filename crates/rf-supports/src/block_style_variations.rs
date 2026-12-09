//! wp-includes/block-supports/block-style-variations.php: per-instance styles for block style
//! variations defined in theme.json (`styles.blocks.<block>.variations.<name>`).
//!
//! `render_block_data` builds a theme.json for the variation scoped to a unique
//! `is-style-<variation>--<n>` class, prints its stylesheet as the
//! `block-style-variation-styles` inline style and adds the class to `attrs.className`;
//! `render_block` copies the class onto the block wrapper.

use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Map, Value, json};
use rf_themejson::GetStylesheetOptions;
use rf_themejson::theme_json::ThemeJson;

pub use rf_themejson::resolver::wp_register_block_style_variations_from_theme_json_partials;

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

static VARIATION_TAIL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\S+)(?-u:\b)").expect("valid regex"));

/// `wp_get_block_style_variation_name_from_class( $class_string )` — the variation names in
/// `is-style-*` classes (excluding `is-style-default`); `None` for a non-string.
///
/// Ports `preg_match_all( '/\bis-style-(?!default)(\S+)\b/', ... )` (ASCII word boundaries).
pub fn wp_get_block_style_variation_name_from_class(class_string: &Value) -> Option<Vec<String>> {
    let Value::String(s) = class_string else {
        return None;
    };
    let bytes = s.as_bytes();
    let prefix = b"is-style-";
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + prefix.len() <= bytes.len() {
        let at_boundary = pos == 0 || !is_word_byte(bytes[pos - 1]);
        if at_boundary
            && bytes[pos..].starts_with(prefix)
            && !bytes[pos + prefix.len()..].starts_with(b"default")
        {
            let start = pos + prefix.len();
            if let Some(c) = VARIATION_TAIL_RE.captures_at(s, start)
                && let Some(m) = c.get(1)
                && m.start() == start
            {
                out.push(m.as_str().to_string());
                pos = m.end().max(pos + 1);
                continue;
            }
        }
        pos += 1;
        while pos < bytes.len() && !s.is_char_boundary(pos) {
            pos += 1;
        }
    }
    Some(out)
}

/// `wp_resolve_block_style_variation_ref_values( &$variation_data, $theme_json )` — replaces
/// `{ "ref": "styles.x.y" }` values with the referenced theme.json values (dropping
/// unresolvable refs).
pub fn wp_resolve_block_style_variation_ref_values(variation_data: &mut Value, theme_json: &Value) {
    let resolve = |value: &mut Value| -> Option<bool> {
        // Some(true) = keep (possibly replaced), Some(false) = remove, None = recurse.
        let Value::Object(m) = value else {
            return Some(true);
        };
        if !m.contains_key("ref") {
            return None;
        }
        let r = m.get("ref").cloned().unwrap_or(Value::Null);
        let Value::String(r) = r else {
            return Some(false);
        };
        if empty(&Value::String(r.clone())) {
            return Some(false);
        }
        let path: Vec<&str> = r.split('.').collect();
        match get(theme_json, &path) {
            Some(v) => {
                *value = v.clone();
                Some(true)
            }
            None => Some(false),
        }
    };
    match variation_data {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                let Some(v) = map.get_mut(&k) else { continue };
                if !is_array(v) {
                    continue;
                }
                match resolve(v) {
                    Some(true) => {}
                    Some(false) => {
                        map.shift_remove(&k);
                    }
                    None => wp_resolve_block_style_variation_ref_values(v, theme_json),
                }
            }
        }
        Value::Array(list) => {
            let mut out = Map::new();
            let mut changed = false;
            for (i, v) in list.iter_mut().enumerate() {
                if is_array(v) {
                    match resolve(v) {
                        Some(true) => {}
                        Some(false) => {
                            changed = true;
                            continue;
                        }
                        None => wp_resolve_block_style_variation_ref_values(v, theme_json),
                    }
                }
                out.insert(i.to_string(), v.clone());
            }
            if changed {
                // PHP keeps the remaining numeric keys.
                *variation_data = Value::Object(out);
            }
        }
        _ => {}
    }
}

/// `wp_render_block_style_variation_support_styles( $parsed_block )` — `render_block_data`:
/// generates the variation instance styles and appends the instance class to
/// `attrs.className`.
pub fn wp_render_block_style_variation_support_styles(ctx: &Ctx, parsed_block: Value) -> Value {
    let classes = get_or_null(&parsed_block, &["attrs", "className"]);
    let Some(variations) =
        wp_get_block_style_variation_name_from_class(&classes).filter(|v| !v.is_empty())
    else {
        return parsed_block;
    };
    let block_name = get(&parsed_block, &["blockName"])
        .map(to_s)
        .unwrap_or_default();

    let tree = rf_themejson::resolver::get_merged_data(ctx, "custom");
    let theme_json = tree.get_raw_data();

    // Only the first block style variation with data is supported.
    let mut variation_data = Value::Null;
    let mut variation = String::new();
    for v in &variations {
        variation = v.clone();
        variation_data = get(
            theme_json,
            &["styles", "blocks", &block_name, "variations", v],
        )
        .cloned()
        .unwrap_or(json!([]));
        if !empty(&variation_data) {
            break;
        }
    }
    if empty(&variation_data) {
        return parsed_block;
    }

    // Recursively resolve any ref values with the appropriate value within the theme_json
    // data.
    wp_resolve_block_style_variation_ref_values(&mut variation_data, theme_json);

    let variation_instance = wp_unique_id(ctx, &format!("{variation}--"));
    let class_name = format!("is-style-{variation_instance}");
    let updated_class_name = format!("{} {class_name}", to_s(&classes));

    // Even though block style variations are effectively theme.json partials, they can't be
    // processed completely as though they are. Extract the elements and nested block data.
    let elements_data = get(&variation_data, &["elements"])
        .cloned()
        .unwrap_or(json!([]));
    let mut blocks_data = get(&variation_data, &["blocks"])
        .cloned()
        .unwrap_or(json!([]));
    if let Value::Object(m) = &mut variation_data {
        m.shift_remove("elements");
        m.shift_remove("blocks");
    }
    array_set(
        &mut blocks_data,
        &[&block_name, "variations", &variation_instance],
        variation_data,
    );

    let mut config = json!({
        "version": rf_themejson::theme_json::consts::LATEST_SCHEMA,
        "settings": { "spacing": { "blockGap": true } },
        "styles": { "elements": elements_data, "blocks": blocks_data },
    });
    // Ensure variation state styles know about any custom viewport breakpoints.
    if let Some(viewport) = get(theme_json, &["settings", "viewport"]) {
        array_set(&mut config, &["settings", "viewport"], viewport.clone());
    }

    // Turn off filter that excludes block nodes. They are needed here for the variation's
    // inner block types.
    if !ctx.is_admin() {
        rf_core::hooks::remove_filter(
            ctx,
            "wp_theme_json_get_style_nodes",
            "wp_filter_out_block_nodes",
            Some(10),
        );
    }

    // Temporarily prevent variation instance from being sanitized while processing
    // theme.json.
    let styles_registry = rf_themejson::blocks::block_styles_registry(ctx);
    styles_registry
        .borrow_mut()
        .register(&[block_name.as_str()], &json!({"name": variation_instance}));

    let variation_theme_json = ThemeJson::new(ctx, &config, "blocks");
    let variation_styles = variation_theme_json.get_stylesheet(
        ctx,
        &["styles"],
        Some(&["custom"]),
        &GetStylesheetOptions {
            include_block_style_variations: true,
            skip_root_layout_styles: true,
            scope: Some(format!(".{class_name}")),
            ..Default::default()
        },
    );

    // Clean up temporary block style now instance styles have been processed.
    styles_registry
        .borrow_mut()
        .unregister(&block_name, &variation_instance);

    // Restore filter that excludes block nodes.
    if !ctx.is_admin() {
        rf_themejson::global_styles::add_filter_out_block_nodes(ctx);
    }

    if variation_styles.is_empty() {
        return parsed_block;
    }

    rf_assets::styles::wp_register_style(
        ctx,
        "block-style-variation-styles",
        "",
        &["wp-block-library", "global-styles"],
        Value::Bool(false),
        "all",
    );
    rf_assets::styles::wp_add_inline_style(ctx, "block-style-variation-styles", &variation_styles);

    // Add variation instance class name to block's className string so it can be enforced
    // in the block markup via render_block filter.
    let mut parsed_block = parsed_block;
    array_set(
        &mut parsed_block,
        &["attrs", "className"],
        Value::String(updated_class_name),
    );
    parsed_block
}

static INSTANCE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?-u:\b)is-style-(\S+?--\d+)(?-u:\b)").expect("valid regex"));

/// `wp_render_block_style_variation_class_name( $block_content, $block )` — `render_block`:
/// adds the `is-style-<variation>--<n>` instance class to the wrapper.
pub fn wp_render_block_style_variation_class_name(block_content: &str, block: &Value) -> String {
    if block_content.is_empty()
        || block_content == "0"
        || empty_opt(get(block, &["attrs", "className"]))
    {
        return block_content.to_string();
    }
    let Some(Value::String(block_class_name)) = get(block, &["attrs", "className"]) else {
        return block_content.to_string();
    };
    // Matches a class prefixed by `is-style`, followed by the variation slug, then `--`,
    // and finally an instance number.
    let Some(m) = INSTANCE_RE.find(block_class_name) else {
        return block_content.to_string();
    };
    let class = m.as_str().to_string();
    on_first_tag(block_content, |tags| {
        // Ensure the variation instance class name is set on the block's wrapper so
        // generated styles apply.
        tags.add_class(&class);
    })
}

/// `wp_enqueue_block_style_variation_styles()` — `wp_enqueue_scripts` (priority 1).
pub fn wp_enqueue_block_style_variation_styles(ctx: &Ctx) {
    rf_assets::styles::wp_enqueue_style_handle(ctx, "block-style-variation-styles");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_class() {
        let f = |s: &str| wp_get_block_style_variation_name_from_class(&json!(s)).unwrap();
        assert_eq!(f("is-style-default is-style-red"), vec!["red"]);
        assert_eq!(f("foo is-style-section-1 bar"), vec!["section-1"]);
        assert_eq!(f("is-style-default-is-style-blue"), vec!["blue"]);
        assert_eq!(f("is-style-x-- y"), vec!["x"]);
        assert_eq!(f("xis-style-red"), Vec::<String>::new());
        assert!(wp_get_block_style_variation_name_from_class(&Value::Null).is_none());
    }

    #[test]
    fn ref_values() {
        let tj = json!({"styles": {"color": {"text": "red"}}});
        let mut d = json!({"color": {"text": {"ref": "styles.color.text"}, "background": {"ref": "styles.nope"}}, "x": {"ref": ""}});
        wp_resolve_block_style_variation_ref_values(&mut d, &tj);
        assert_eq!(d, json!({"color": {"text": "red"}}));
    }
}
