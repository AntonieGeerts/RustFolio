//! `core/navigation-link` and `core/navigation-submenu`
//! (wp-includes/blocks/navigation-link.php, navigation-submenu.php and
//! navigation-link/shared/*.php), plus the navigation-link variations filter.

use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_query::conditionals as q;
use std::sync::Arc;

/// `block_core_shared_navigation_render_submenu_icon()`.
pub fn block_core_shared_navigation_render_submenu_icon() -> &'static str {
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"12\" height=\"12\" viewBox=\"0 0 12 12\" fill=\"none\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M1.50002 4L6.00002 8L10.5 4\" stroke-width=\"1.5\"></path></svg>"
}

/// `block_core_shared_navigation_item_should_render( $attributes, $block )`.
pub fn block_core_shared_navigation_item_should_render(ctx: &Ctx, attributes: &Map<String, Value>, block: &Block) -> bool {
    let navigation_link_has_id = attributes.get("id").is_some_and(|v| match v {
        Value::Number(_) => true,
        Value::String(s) => rf_core::php::is_numeric(s),
        _ => false,
    });
    let mut is_post_type = s(attributes, "kind") == "post-type" && isset(attributes, "kind");
    is_post_type = is_post_type || (isset(attributes, "type") && matches!(s(attributes, "type").as_str(), "post" | "page") && attributes["type"].is_string());

    // Don't render the block's subtree if it is a draft or if the ID does not exist.
    if is_post_type && navigation_link_has_id {
        let post = get_post_php(ctx, &attributes["id"]);
        let allowed = apply_filters(
            ctx,
            "render_block_core_navigation_link_allowed_post_status",
            json!(["publish"]),
            &[Value::Object(attributes.clone()), block.to_value()],
        );
        let allowed: Vec<String> = match &allowed {
            Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            Value::Object(m) => m.values().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            Value::String(s) => vec![s.clone()],
            _ => Vec::new(),
        };
        match post {
            Some(p) if allowed.contains(&p.post_status) => {}
            _ => return false,
        }
    }
    true
}

/// `$is_active` of the link / submenu renderers.
fn is_active_item(ctx: &Ctx, attributes: &Map<String, Value>) -> bool {
    let kind = if empty(attributes, "kind") { "post_type".to_string() } else { s(attributes, "kind").replace('-', "_") };
    let mut is_active = !empty(attributes, "id") && q::get_queried_object_id(ctx) == intval(&attributes["id"]) && {
        let qo = q::get_queried_object(ctx).map(|o| o.to_value()).unwrap_or(Value::Null);
        qo.get(&kind).is_some_and(|v| !rf_blocks::php_json::php_empty(v))
    };

    if q::is_post_type_archive(ctx, &Value::String(String::new())) && !empty(attributes, "url") {
        let name = match q::get_queried_object(ctx) {
            Some(rf_query::QueriedObject::PostType(n)) => n,
            _ => String::new(),
        };
        let queried_archive_link = rf_rewrite::links::get_post_type_archive_link(ctx, &name);
        if attributes.get("url").and_then(Value::as_str).is_some_and(|u| Some(u) == queried_archive_link.as_deref()) {
            is_active = true;
        }
    }
    is_active
}

/// `block_core_navigation_link_maybe_urldecode( $url )`.
pub fn block_core_navigation_link_maybe_urldecode(ctx: &Ctx, url: &str) -> String {
    let mut is_url_encoded = false;
    let query = url_query(url).unwrap_or_default();
    let query_params = apply_filters(ctx, "wp_parse_str", rf_core::http::parse_str(&query), &[]);
    if let Value::Object(params) = &query_params {
        for query_param in params.values() {
            let Value::String(p) = query_param else { continue };
            if rf_blocks::php_json::php_empty_str(p) {
                continue;
            }
            if rf_core::util::rawurldecode(p) != *p {
                is_url_encoded = true;
                break;
            }
        }
    }
    if is_url_encoded {
        return rf_core::util::rawurldecode(url);
    }
    url.to_string()
}

/// Renders the inner blocks of a link/submenu (`$inner_block->render()` for each).
fn render_inner(ctx: &Ctx, block: &Block) -> String {
    let mut list = block.inner_blocks.clone();
    let mut html = String::new();
    for i in 0..list.len() {
        if let Some(b) = list.get(ctx, i) {
            html.push_str(&b.render(ctx));
        }
    }
    html
}

/// `render_block_core_navigation_link( $attributes, $content, $block )`.
pub fn render_block_core_navigation_link(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    // Check if this navigation item should render based on post status.
    if !block_core_shared_navigation_item_should_render(ctx, &attributes, block) {
        return String::new();
    }
    // Don't render the block's subtree if it has no label.
    if empty(&attributes, "label") {
        return String::new();
    }

    // Render inner blocks first to check if any menu items will actually display.
    let inner_blocks_html = render_inner(ctx, block);
    let has_submenu = !rf_blocks::php_json::php_empty_str(php_trim(&inner_blocks_html));

    let css_classes = "";
    let is_active = is_active_item(ctx, &attributes);

    let wrapper_attributes = wrapper(
        ctx,
        &[(
            "class",
            &format!(
                "{css_classes} wp-block-navigation-item{}{}",
                if has_submenu { " has-child" } else { "" },
                if is_active { " current-menu-item" } else { "" }
            ),
        )],
    );
    let mut html = format!("<li {wrapper_attributes}><a class=\"wp-block-navigation-item__content\" ");

    // Start appending HTML attributes to anchor tag.
    if isset(&attributes, "url") {
        html.push_str(&format!(" href=\"{}\"", esc_url(ctx, &block_core_navigation_link_maybe_urldecode(ctx, &s(&attributes, "url")))));
    }
    if is_active {
        html.push_str(" aria-current=\"page\"");
    }
    if is_true(&attributes, "opensInNewTab") {
        html.push_str(" target=\"_blank\"  ");
    }
    if isset(&attributes, "rel") {
        html.push_str(&format!(" rel=\"{}\"", esc_attr(ctx, &s(&attributes, "rel"))));
    } else if truthy(&attributes, "nofollow") {
        html.push_str(" rel=\"nofollow\"");
    }
    if isset(&attributes, "title") {
        html.push_str(&format!(" title=\"{}\"", esc_attr(ctx, &s(&attributes, "title"))));
    }
    // End appending HTML attributes to anchor tag.

    // Start anchor tag content.
    html.push_str("><span class=\"wp-block-navigation-item__label\">");
    if isset(&attributes, "label") {
        html.push_str(&kses_post(ctx, &s(&attributes, "label")));
    }
    html.push_str("</span>");

    // Add description if available.
    if !empty(&attributes, "description") {
        html.push_str("<span class=\"wp-block-navigation-item__description\">");
        html.push_str(&kses_post(ctx, &s(&attributes, "description")));
        html.push_str("</span>");
    }
    html.push_str("</a>");
    // End anchor tag content.

    if truthy(&block.context, "showSubmenuIcon") && has_submenu {
        // The submenu icon can be hidden by a CSS rule on the Navigation Block.
        html.push_str("<span class=\"wp-block-navigation__submenu-icon\">");
        html.push_str(block_core_shared_navigation_render_submenu_icon());
        html.push_str("</span>");
    }

    if has_submenu {
        html.push_str(&format!("<ul class=\"wp-block-navigation__submenu-container\">{inner_blocks_html}</ul>"));
    }
    html.push_str("</li>");
    html
}

/// `block_core_navigation_submenu_get_submenu_visibility( $context )`.
pub fn block_core_navigation_submenu_get_submenu_visibility(context: &Map<String, Value>) -> String {
    crate::navigation::block_core_navigation_get_submenu_visibility(context)
}

/// `render_block_core_navigation_submenu( $attributes, $content, $block )`.
pub fn render_block_core_navigation_submenu(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let mut attributes = as_map(attributes);
    if !block_core_shared_navigation_item_should_render(ctx, &attributes, block) {
        return String::new();
    }
    if empty(&attributes, "label") {
        return String::new();
    }

    let inner_blocks_html = render_inner(ctx, block);
    let has_submenu = !rf_blocks::php_json::php_empty_str(php_trim(&inner_blocks_html));

    let is_active = is_active_item(ctx, &attributes);

    let show_submenu_indicators = truthy(&block.context, "showSubmenuIcon");
    let computed_visibility = block_core_navigation_submenu_get_submenu_visibility(&block.context);
    let open_on_click = computed_visibility == "click";
    let open_on_hover = computed_visibility == "hover";
    let open_on_hover_and_click = open_on_hover && show_submenu_indicators;

    let mut classes = vec!["wp-block-navigation-item"];
    if has_submenu {
        classes.push("has-child");
    }
    if open_on_click {
        classes.push("open-on-click");
    }
    if open_on_hover_and_click {
        classes.push("open-on-hover-click");
    }
    if computed_visibility == "always" {
        classes.push("open-always");
    }
    if is_active {
        classes.push("current-menu-item");
    }

    let wrapper_attributes = wrapper(ctx, &[("class", &classes.join(" "))]);

    let mut label = String::new();
    if isset(&attributes, "label") {
        label.push_str(&kses_post(ctx, &s(&attributes, "label")));
    }

    let aria_label = rf_core::util::sprintf(&t(ctx, "%s submenu"), &[&strip_all_tags(&label)]);

    let mut html = format!("<li {wrapper_attributes}>");

    // If Submenus open on hover or are always open, we render an anchor tag with attributes.
    // If submenu icons are set to show, we also render a submenu button, so the submenu can be opened on click.
    if !open_on_click {
        let item_url = s(&attributes, "url");
        // Start appending HTML attributes to anchor tag.
        html.push_str("<a class=\"wp-block-navigation-item__content\"");
        if !rf_blocks::php_json::php_empty_str(&item_url) {
            html.push_str(&format!(" href=\"{}\"", esc_url(ctx, &item_url)));
        }
        if is_active {
            html.push_str(" aria-current=\"page\"");
        }
        if is_true(&attributes, "opensInNewTab") {
            html.push_str(" target=\"_blank\"  ");
        }
        if isset(&attributes, "rel") {
            html.push_str(&format!(" rel=\"{}\"", esc_attr(ctx, &s(&attributes, "rel"))));
        } else if truthy(&attributes, "nofollow") {
            html.push_str(" rel=\"nofollow\"");
        }
        if isset(&attributes, "title") {
            html.push_str(&format!(" title=\"{}\"", esc_attr(ctx, &s(&attributes, "title"))));
        }
        html.push('>');
        // End appending HTML attributes to anchor tag.

        html.push_str("<span class=\"wp-block-navigation-item__label\">");
        html.push_str(&label);
        html.push_str("</span>");

        // Add description if available.
        if !empty(&attributes, "description") {
            html.push_str("<span class=\"wp-block-navigation-item__description\">");
            html.push_str(&kses_post(ctx, &s(&attributes, "description")));
            html.push_str("</span>");
        }
        html.push_str("</a>");
        // End anchor tag content.

        if show_submenu_indicators && has_submenu {
            // The submenu icon is rendered in a button here
            // so that there's a clickable element to open the submenu.
            html.push_str(&format!(
                "<button aria-label=\"{}\" class=\"wp-block-navigation__submenu-icon wp-block-navigation-submenu__toggle\" aria-expanded=\"false\">",
                esc_attr(ctx, &aria_label)
            ));
            html.push_str(block_core_shared_navigation_render_submenu_icon());
            html.push_str("</button>");
        }
    } else {
        html.push_str(&format!(
            "<button aria-label=\"{}\" class=\"wp-block-navigation-item__content wp-block-navigation-submenu__toggle\" aria-expanded=\"false\">",
            esc_attr(ctx, &aria_label)
        ));
        // Wrap title with span to isolate it from submenu icon.
        html.push_str("<span class=\"wp-block-navigation-item__label\">");
        html.push_str(&label);
        html.push_str("</span>");
        // Add description if available.
        if !empty(&attributes, "description") {
            html.push_str("<span class=\"wp-block-navigation-item__description\">");
            html.push_str(&kses_post(ctx, &s(&attributes, "description")));
            html.push_str("</span>");
        }
        html.push_str("</button>");
        if has_submenu {
            html.push_str("<span class=\"wp-block-navigation__submenu-icon\">");
            html.push_str(block_core_shared_navigation_render_submenu_icon());
            html.push_str("</span>");
        }
    }

    if has_submenu {
        // Copy some attributes from the parent block to this one.
        // Ideally this would happen in the client when the block is created.
        if let Some(v) = block.context.get("overlayTextColor") {
            attributes.insert("textColor".into(), v.clone());
        }
        if let Some(v) = block.context.get("overlayBackgroundColor") {
            attributes.insert("backgroundColor".into(), v.clone());
        }
        if let Some(v) = block.context.get("customOverlayTextColor") {
            set_style_color(&mut attributes, "text", v.clone());
        }
        if let Some(v) = block.context.get("customOverlayBackgroundColor") {
            set_style_color(&mut attributes, "background", v.clone());
        }

        // This allows us to be able to get a response from wp_apply_colors_support.
        // `$block->block_type->supports['color'] = true;` mutates the registered type for
        // the rest of the request: mirrored with a request-time override of the type.
        let colors_supports = match &block.block_type {
            Some(bt) => {
                let mut bt2 = (**bt).clone();
                bt2.supports.get_or_insert_with(Map::new).insert("color".into(), Value::Bool(true));
                let bt2 = Arc::new(bt2);
                override_block_type_for_request(ctx, bt2.clone());
                rf_supports::colors::wp_apply_colors_support(ctx, &bt2, &attributes)
            }
            None => Map::new(),
        };
        let mut css_classes = "wp-block-navigation__submenu-container".to_string();
        if let Some(c) = colors_supports.get("class") {
            css_classes.push(' ');
            css_classes.push_str(&to_php_string(c));
        }
        let style_attribute = colors_supports.get("style").map(to_php_string).unwrap_or_default();

        if inner_blocks_html.find("current-menu-item").is_some_and(|p| p > 0) {
            let mut tag_processor = rf_html::TagProcessor::new(html.clone());
            while tag_processor.next_tag(rf_html::TagQuery::new().class_name("wp-block-navigation-item")) {
                tag_processor.add_class("current-menu-ancestor");
            }
            html = tag_processor.get_updated_html();
        }

        let wrapper_attributes = wrapper(ctx, &[("class", &css_classes), ("style", &style_attribute)]);
        html.push_str(&format!("<ul {wrapper_attributes}>{inner_blocks_html}</ul>"));
    }

    html.push_str("</li>");
    html
}

/// `$attributes['style']['color'][ $key ] = $value` (PHP auto-vivification).
fn set_style_color(attributes: &mut Map<String, Value>, key: &str, value: Value) {
    let style = attributes.entry("style").or_insert_with(|| Value::Object(Map::new()));
    if !style.is_object() {
        *style = Value::Object(Map::new());
    }
    let color = style.as_object_mut().expect("object").entry("color").or_insert_with(|| Value::Object(Map::new()));
    if !color.is_object() {
        *color = Value::Object(Map::new());
    }
    color.as_object_mut().expect("object").insert(key.to_string(), value);
}

/// Makes `get_block_type()` return `bt` for the rest of the request (the PHP code mutates
/// the shared `WP_Block_Type` instance).
fn override_block_type_for_request(ctx: &Ctx, bt: Arc<rf_blocks::BlockType>) {
    rf_blocks::registry::replace_block_type_for_request(ctx, bt);
}

/// `build_variation_for_navigation_link( $entity, $kind )`.
pub fn build_variation_for_navigation_link(
    ctx: &Ctx,
    name: &str,
    labels: &indexmap::IndexMap<String, String>,
    kind: &str,
    is_post_type: bool,
) -> Value {
    let default_item_link: [String; 2] = if is_post_type {
        [tx(ctx, "Post Link", "navigation link block title"), tx(ctx, "Page Link", "navigation link block title")]
    } else {
        [tx(ctx, "Tag Link", "navigation link block title"), tx(ctx, "Category Link", "navigation link block title")]
    };
    let default_item_desc: [String; 2] = if is_post_type {
        [tx(ctx, "A link to a post.", "navigation link block description"), tx(ctx, "A link to a page.", "navigation link block description")]
    } else {
        [tx(ctx, "A link to a tag.", "navigation link block description"), tx(ctx, "A link to a category.", "navigation link block description")]
    };

    let mut title = String::new();
    let mut is_default_title = false;
    if let Some(t) = labels.get("item_link") {
        title = t.clone();
        is_default_title = default_item_link.contains(&title);
    }
    let mut description = String::new();
    let mut is_default_description = false;
    if let Some(d) = labels.get("item_link_description") {
        description = d.clone();
        is_default_description = default_item_desc.contains(&description);
    }

    let singular = labels.get("singular_name").cloned().unwrap_or_else(|| ucfirst(name));
    if is_default_title || title.is_empty() {
        title = rf_core::util::sprintf(&t(ctx, "%s link"), &[&singular]);
    }
    if is_default_description || description.is_empty() {
        description = " ".to_string();
    }

    let mut variation = json!({
        "name": name,
        "title": title,
        "description": description,
        "attributes": { "type": name, "kind": kind },
    });
    let v = variation.as_object_mut().expect("object");
    match name {
        "post_tag" => {
            v.insert("name".into(), json!("tag"));
            v.insert("attributes".into(), json!({ "type": "tag", "kind": kind }));
        }
        "post_format" => {
            v.insert("title".into(), json!(t(ctx, "Post Format Link")));
            v.insert("description".into(), json!(t(ctx, "A link to a post format")));
            v.insert("attributes".into(), json!({ "type": "post_format", "kind": kind }));
        }
        _ => {}
    }
    variation
}

fn ucfirst(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// `block_core_navigation_link_build_variations()`.
pub fn block_core_navigation_link_build_variations(ctx: &Ctx) -> Vec<Value> {
    let mut built_ins = Vec::new();
    let mut variations = Vec::new();
    for pt in rf_models::post_types::get_post_types_objects(ctx, &json!({"show_in_nav_menus": true}), "and") {
        let v = build_variation_for_navigation_link(ctx, &pt.name, &pt.labels, "post-type", true);
        if pt.builtin { built_ins.push(v) } else { variations.push(v) }
    }
    for tax in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"show_in_nav_menus": true}), "and") {
        let v = build_variation_for_navigation_link(ctx, &tax.name, &tax.labels, "taxonomy", false);
        if tax.builtin { built_ins.push(v) } else { variations.push(v) }
    }
    built_ins.extend(variations);
    built_ins
}

/// `block_core_navigation_link_filter_variations( $variations, $block_type )`.
pub fn block_core_navigation_link_filter_variations(ctx: &Ctx, variations: Value, block_type: &Value) -> Value {
    if block_type.get("name").and_then(Value::as_str) != Some("core/navigation-link") {
        return variations;
    }
    let mut out = block_core_navigation_link_build_variations(ctx);
    out.extend(rf_blocks::php_json::php_values(&variations).into_iter().cloned());
    Value::Array(out)
}

pub(crate) fn register_hooks(b: &mut AppBuilder) {
    b.hooks.add_filter("get_block_type_variations", "block_core_navigation_link_filter_variations", 10, |ctx, v, args| {
        let bt = args.first().cloned().unwrap_or(Value::Null);
        block_core_navigation_link_filter_variations(ctx, v, &bt)
    });
}
