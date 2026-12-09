//! wp-includes/block-supports/elements.php — per-block element styles (link, heading,
//! button colors set in `style.elements`): a unique `wp-elements-N` class added in
//! `render_block_data` with the element CSS stored in the `block-supports` store, then
//! applied to the wrapper in `render_block`.

use crate::util::*;
use rf_core::{Ctx, Value};

/// `wp_get_elements_class_name()` — `wp-elements-N` (`wp_unique_prefixed_id()`).
pub fn wp_get_elements_class_name(ctx: &Ctx) -> String {
    wp_unique_prefixed_id(ctx, "wp-elements-")
}

/// Skip flags of [`wp_should_add_elements_class_name`] (`$options`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ElementsSkipOptions {
    /// `$options['button']['skip']`
    pub button: bool,
    /// `$options['link']['skip']`
    pub link: bool,
    /// `$options['heading']['skip']`
    pub heading: bool,
}

/// `wp_should_add_elements_class_name( $block, $options )` — whether any element color is
/// set for a non-skipped element type.
pub fn wp_should_add_elements_class_name(block: &Value, options: &ElementsSkipOptions) -> bool {
    let Some(elements_style_attributes) = get(block, &["attrs", "style", "elements"]) else {
        return false;
    };
    let mut heading_paths: Vec<Vec<&str>> = vec![
        vec!["heading", "color", "text"],
        vec!["heading", "color", "background"],
        vec!["heading", "color", "gradient"],
    ];
    for h in ["h1", "h2", "h3", "h4", "h5", "h6"] {
        for c in ["text", "background", "gradient"] {
            heading_paths.push(vec![h, "color", c]);
        }
    }
    let config: [(bool, Vec<Vec<&str>>); 3] = [
        (
            options.button,
            vec![
                vec!["button", "color", "text"],
                vec!["button", "color", "background"],
                vec!["button", "color", "gradient"],
            ],
        ),
        (
            options.link,
            vec![
                vec!["link", "color", "text"],
                vec!["link", ":hover", "color", "text"],
            ],
        ),
        (options.heading, heading_paths),
    ];
    for (skip, paths) in config {
        if skip {
            continue;
        }
        for path in paths {
            if get(elements_style_attributes, &path).is_some() {
                return true;
            }
        }
    }
    false
}

/// `wp_render_elements_support_styles( $parsed_block )` — a `render_block_data` filter:
/// adds the `wp-elements-N` class name to the block attributes and stores the element CSS.
pub fn wp_render_elements_support_styles(ctx: &Ctx, parsed_block: Value) -> Value {
    let Some(block_type) = get_block_type(ctx, block_name(&parsed_block)) else {
        return parsed_block;
    };
    let bt = Some(&*block_type);
    let element_block_styles = get_or_null(&parsed_block, &["attrs", "style", "elements"]);
    if !truthy(&element_block_styles) {
        return parsed_block;
    }
    let skip_link = skip_serialization(bt, "color", Some("link"));
    let skip_heading = skip_serialization(bt, "color", Some("heading"));
    let skip_button = skip_serialization(bt, "color", Some("button"));
    if skip_link && skip_heading && skip_button {
        return parsed_block;
    }
    let options = ElementsSkipOptions {
        button: skip_button,
        link: skip_link,
        heading: skip_heading,
    };
    if !wp_should_add_elements_class_name(&parsed_block, &options) {
        return parsed_block;
    }

    let class_name = wp_get_elements_class_name(ctx);
    let updated_class_name = match get(&parsed_block, &["attrs", "className"]) {
        Some(c) => format!("{} {class_name}", to_s(c)),
        None => class_name.clone(),
    };
    let mut parsed_block = parsed_block;
    array_set(
        &mut parsed_block,
        &["attrs", "className"],
        Value::String(updated_class_name),
    );

    // Generate element styles based on selector and store in style engine for enqueuing.
    struct ElementType<'a> {
        name: &'a str,
        selector: String,
        hover_selector: Option<String>,
        skip: bool,
        elements: &'a [&'a str],
    }
    let c = &class_name;
    let element_types = [
        ElementType {
            name: "button",
            selector: format!(".{c} .wp-element-button, .{c} .wp-block-button__link"),
            hover_selector: None,
            skip: skip_button,
            elements: &[],
        },
        ElementType {
            name: "link",
            selector: format!(".{c} a:where(:not(.wp-element-button))"),
            hover_selector: Some(format!(".{c} a:where(:not(.wp-element-button)):hover")),
            skip: skip_link,
            elements: &[],
        },
        ElementType {
            name: "heading",
            selector: format!(".{c} h1, .{c} h2, .{c} h3, .{c} h4, .{c} h5, .{c} h6"),
            hover_selector: None,
            skip: skip_heading,
            elements: &["h1", "h2", "h3", "h4", "h5", "h6"],
        },
    ];
    for element_config in &element_types {
        if element_config.skip {
            continue;
        }
        let element_style_object = get_or_null(&element_block_styles, &[element_config.name]);
        // Process primary element type styles.
        if truthy(&element_style_object) {
            get_styles_for_selector(
                ctx,
                &element_style_object,
                &element_config.selector,
                "block-supports",
            );
            if let (Some(hover), Some(hover_selector)) = (
                get(&element_style_object, &[":hover"]),
                &element_config.hover_selector,
            ) {
                get_styles_for_selector(ctx, hover, hover_selector, "block-supports");
            }
        }
        // Process related elements e.g. h1-h6 for headings.
        for element in element_config.elements {
            let element_style_object = get_or_null(&element_block_styles, &[element]);
            if truthy(&element_style_object) {
                get_styles_for_selector(
                    ctx,
                    &element_style_object,
                    &format!(".{c} {element}"),
                    "block-supports",
                );
            }
        }
    }
    parsed_block
}

/// `wp_render_elements_class_name( $block_content, $block )` — adds the `wp-elements-*`
/// class from the block's `className` attribute to the wrapper.
pub fn wp_render_elements_class_name(block_content: &str, block: &Value) -> String {
    let Some(Value::String(class_name_attr)) = get(block, &["attrs", "className"]) else {
        return block_content.to_string();
    };
    if !class_name_attr.contains("wp-elements-") {
        return block_content.to_string();
    }
    let Some(matched_class_name) = find_prefixed_class(class_name_attr, "wp-elements-") else {
        return block_content.to_string();
    };
    on_first_tag(block_content, |tags| {
        tags.add_class(&matched_class_name);
    })
}

/// `wp_render_elements_support( $block_content, $block )` — deprecated in 6.6.0 in favor of
/// [`wp_render_elements_class_name`].
pub fn wp_render_elements_support(block_content: &str, block: &Value) -> String {
    tracing::debug!(
        "_deprecated_function: wp_render_elements_support() is deprecated since 6.6.0; use wp_render_elements_class_name() instead."
    );
    wp_render_elements_class_name(block_content, block)
}
