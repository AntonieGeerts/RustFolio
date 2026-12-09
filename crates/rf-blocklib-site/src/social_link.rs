//! `core/social-link` (wp-includes/blocks/social-link.php).

use crate::social_services::SERVICES;
use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value};

/// `block_core_social_link_services()` — all services (`slug => {name, icon}`), filtered by
/// `block_core_social_link_get_services`.
pub fn block_core_social_link_services(ctx: &Ctx) -> Map<String, Value> {
    let mut data = Map::new();
    for (slug, name, icon) in SERVICES {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(tx(ctx, name, "social link block variation name")));
        m.insert("icon".into(), Value::String((*icon).to_string()));
        data.insert((*slug).to_string(), Value::Object(m));
    }
    if !has_filter(ctx, "block_core_social_link_get_services") {
        return data;
    }
    as_map(&apply_filters(ctx, "block_core_social_link_get_services", Value::Object(data), &[]))
}

fn service_field(ctx: &Ctx, service: &str, field: &str) -> String {
    if !has_filter(ctx, "block_core_social_link_get_services") {
        // Fast path: the unfiltered table.
        let row = SERVICES.iter().find(|(s, _, _)| *s == service).or_else(|| SERVICES.iter().find(|(s, _, _)| *s == "share"));
        return match row {
            Some((_, name, icon)) => {
                if field == "icon" {
                    (*icon).to_string()
                } else {
                    tx(ctx, name, "social link block variation name")
                }
            }
            None => String::new(),
        };
    }
    let services = block_core_social_link_services(ctx);
    if let Some(v) = services.get(service).and_then(|s| s.get(field)).filter(|v| !v.is_null()) {
        return to_php_string(v);
    }
    services.get("share").and_then(|s| s.get(field)).map(to_php_string).unwrap_or_default()
}

/// `block_core_social_link_get_icon( $service )`.
pub fn block_core_social_link_get_icon(ctx: &Ctx, service: &str) -> String {
    service_field(ctx, service, "icon")
}

/// `block_core_social_link_get_name( $service )`.
pub fn block_core_social_link_get_name(ctx: &Ctx, service: &str) -> String {
    service_field(ctx, service, "name")
}

/// `block_core_social_link_get_color_styles( $context )`.
pub fn block_core_social_link_get_color_styles(context: &Map<String, Value>) -> String {
    let mut styles = String::new();
    if let Some(v) = context.get("iconColorValue") {
        styles.push_str(&format!("color:{};", to_php_string(v)));
    }
    if let Some(v) = context.get("iconBackgroundColorValue") {
        styles.push_str(&format!("background-color:{};", to_php_string(v)));
    }
    styles
}

/// `block_core_social_link_get_color_classes( $context )`.
pub fn block_core_social_link_get_color_classes(context: &Map<String, Value>) -> String {
    let mut classes = Vec::new();
    if let Some(v) = context.get("iconColor") {
        classes.push(format!("has-{}-color", to_php_string(v)));
    }
    if let Some(v) = context.get("iconBackgroundColor") {
        classes.push(format!("has-{}-background-color", to_php_string(v)));
    }
    format!(" {}", classes.join(" "))
}

/// `render_block_core_social_link( $attributes, $content, $block )`.
pub fn render_block_core_social_link(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    let open_in_new_tab = block.context.get("openInNewTab").filter(|v| !v.is_null()).is_some_and(rf_core::php::truthy);

    let mut text = if !empty(&attributes, "label") { php_trim(&s(&attributes, "label")).to_string() } else { String::new() };

    let service = attributes.get("service").filter(|v| !v.is_null()).map(to_php_string).unwrap_or_else(|| "Icon".into());
    let url_v = attributes.get("url").filter(|v| !v.is_null()).cloned().unwrap_or(Value::Bool(false));
    if !rf_core::php::truthy(&Value::String(text.clone())) {
        text = block_core_social_link_get_name(ctx, &service);
    }
    let rel = attributes.get("rel").filter(|v| !v.is_null()).map(to_php_string).unwrap_or_default();
    let show_labels = block.context.get("showLabels").is_some_and(rf_core::php::truthy);

    // Don't render a link if there is no URL set.
    if !rf_core::php::truthy(&url_v) {
        return String::new();
    }
    let mut url = to_php_string(&url_v);

    if rf_formatting::sanitize::is_email(ctx, &url).is_some() {
        url = format!("mailto:{}", rf_formatting::text::antispambot(&url, 0));
    }

    if !url_has_scheme(&url) && !url.starts_with("//") && !url.starts_with('#') {
        url = format!("https://{url}");
    }

    let icon = block_core_social_link_get_icon(ctx, &service);
    let wrapper_attributes = wrapper(
        ctx,
        &[
            ("class", &format!("wp-social-link wp-social-link-{service}{}", block_core_social_link_get_color_classes(&block.context))),
            ("style", &block_core_social_link_get_color_styles(&block.context)),
        ],
    );

    let mut link = format!("<li {wrapper_attributes}>");
    link.push_str(&format!("<a href=\"{}\" class=\"wp-block-social-link-anchor\">", esc_url(ctx, &url)));
    link.push_str(&icon);
    link.push_str(&format!(
        "<span class=\"wp-block-social-link-label{}\">{}</span>",
        if show_labels { "" } else { " screen-reader-text" },
        esc_html(ctx, &text)
    ));
    link.push_str("</a></li>");

    let mut processor = rf_html::TagProcessor::new(link);
    processor.next_tag("a");
    if open_in_new_tab {
        processor.set_attribute_ctx(ctx, "rel", php_trim(&format!("{rel} noopener nofollow")).to_string());
        processor.set_attribute_ctx(ctx, "target", "_blank");
    } else if !rel.is_empty() {
        processor.set_attribute_ctx(ctx, "rel", php_trim(&rel).to_string());
    }
    processor.get_updated_html()
}
