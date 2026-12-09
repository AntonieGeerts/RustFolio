//! `core/page-list` (wp-includes/blocks/page-list.php). `core/page-list-item` has no
//! server-side rendering (it only exists inside the editor).

use crate::util::*;
use indexmap::IndexMap;
use rf_blocks::Block;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value, json};
use rf_supports::util::wp_to_kebab_case;

/// `block_core_page_list_get_submenu_visibility( $context )`.
pub fn block_core_page_list_get_submenu_visibility(context: &Map<String, Value>) -> String {
    if let Some(v) = context.get("openSubmenusOnClick").filter(|v| !v.is_null()) {
        return if rf_core::php::truthy(v) { "click" } else { "hover" }.into();
    }
    match context.get("submenuVisibility").filter(|v| !v.is_null()) {
        Some(v) => to_php_string(v),
        None => "hover".into(),
    }
}

/// The colors of `block_core_page_list_build_css_colors()`.
#[derive(Debug, Clone, Default)]
pub struct PageListColors {
    pub css_classes: Vec<String>,
    pub inline_styles: String,
    pub overlay_css_classes: Vec<String>,
    pub overlay_inline_styles: String,
}

/// `block_core_page_list_build_css_colors( $attributes, $context )`.
pub fn block_core_page_list_build_css_colors(context: &Map<String, Value>) -> PageListColors {
    let mut c = PageListColors::default();
    let kebab = |k: &str| wp_to_kebab_case(&to_php_string(&context[k]));
    let raw = |k: &str| to_php_string(&context[k]);

    let has_named_text_color = context.contains_key("textColor");
    let has_picked_text_color = context.contains_key("customTextColor");
    let has_custom_text_color = isset_path(context, &["style", "color", "text"]);
    if has_custom_text_color || has_picked_text_color || has_named_text_color {
        c.css_classes.push("has-text-color".into());
    }
    if has_named_text_color {
        c.css_classes.push(format!("has-{}-color", kebab("textColor")));
    } else if has_picked_text_color {
        c.inline_styles.push_str(&format!("color: {};", raw("customTextColor")));
    } else if has_custom_text_color {
        c.inline_styles.push_str(&format!("color: {};", s_path(context, &["style", "color", "text"])));
    }

    let has_named_background_color = context.contains_key("backgroundColor");
    let has_picked_background_color = context.contains_key("customBackgroundColor");
    let has_custom_background_color = isset_path(context, &["style", "color", "background"]);
    if has_custom_background_color || has_picked_background_color || has_named_background_color {
        c.css_classes.push("has-background".into());
    }
    if has_named_background_color {
        c.css_classes.push(format!("has-{}-background-color", kebab("backgroundColor")));
    } else if has_picked_background_color {
        c.inline_styles.push_str(&format!("background-color: {};", raw("customBackgroundColor")));
    } else if has_custom_background_color {
        c.inline_styles.push_str(&format!("background-color: {};", s_path(context, &["style", "color", "background"])));
    }

    let has_named_overlay_text_color = context.contains_key("overlayTextColor");
    let has_picked_overlay_text_color = context.contains_key("customOverlayTextColor");
    if has_named_overlay_text_color || has_picked_overlay_text_color {
        c.overlay_css_classes.push("has-text-color".into());
    }
    if has_named_overlay_text_color {
        c.overlay_css_classes.push(format!("has-{}-color", kebab("overlayTextColor")));
    } else if has_picked_overlay_text_color {
        c.overlay_inline_styles.push_str(&format!("color: {};", raw("customOverlayTextColor")));
    }

    let has_named_overlay_background_color = context.contains_key("overlayBackgroundColor");
    let has_picked_overlay_background_color = context.contains_key("customOverlayBackgroundColor");
    if has_named_overlay_background_color || has_picked_overlay_background_color {
        c.overlay_css_classes.push("has-background".into());
    }
    if has_named_overlay_background_color {
        c.overlay_css_classes.push(format!("has-{}-background-color", kebab("overlayBackgroundColor")));
    } else if has_picked_overlay_background_color {
        c.overlay_inline_styles.push_str(&format!("background-color: {};", raw("customOverlayBackgroundColor")));
    }
    c
}

/// A page entry of the nested page tree.
#[derive(Debug, Clone)]
pub struct PageEntry {
    pub page_id: u64,
    pub title: String,
    pub link: String,
    pub is_active: bool,
    pub children: Option<IndexMap<u64, PageEntry>>,
}

const SUBMENU_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"12\" height=\"12\" viewBox=\"0 0 12 12\" fill=\"none\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M1.50002 4L6.00002 8L10.5 4\" stroke-width=\"1.5\"></path></svg>";

/// The rendering options of `block_core_page_list_render_nested_page_list()`.
pub struct NestedPageListOptions<'a> {
    pub submenu_visibility: &'a str,
    pub show_submenu_icons: bool,
    pub is_navigation_child: bool,
    pub is_nested: bool,
    pub active_page_ancestor_ids: &'a [u64],
    pub colors: &'a PageListColors,
}

/// `block_core_page_list_render_nested_page_list()`.
pub fn block_core_page_list_render_nested_page_list(ctx: &Ctx, o: &NestedPageListOptions<'_>, nested_pages: &IndexMap<u64, PageEntry>, depth: u32) -> String {
    if nested_pages.is_empty() {
        return String::new();
    }
    let front_page_id = rf_core::options::get_option_i64(ctx, "page_on_front");
    let mut markup = String::new();
    let open_on_click = o.submenu_visibility == "click";
    let open_on_hover = o.submenu_visibility == "hover";
    let open_always = o.submenu_visibility == "always";

    for page in nested_pages.values() {
        let mut css_class = if page.is_active { " current-menu-item".to_string() } else { String::new() };
        let aria_current = if page.is_active { " aria-current=\"page\"" } else { "" };
        let mut style_attribute = String::new();

        if o.active_page_ancestor_ids.contains(&page.page_id) {
            css_class.push_str(" current-menu-ancestor");
        }
        if page.children.is_some() {
            css_class.push_str(" has-child");
        }
        if o.is_navigation_child {
            css_class.push_str(" wp-block-navigation-item");
            if open_on_click {
                css_class.push_str(" open-on-click");
            } else if open_on_hover && o.show_submenu_icons {
                css_class.push_str(" open-on-hover-click");
            } else if open_always {
                css_class.push_str(" open-always");
            }
        }
        let navigation_child_content_class = if o.is_navigation_child { " wp-block-navigation-item__content" } else { "" };

        if (0 < depth && !o.is_nested) || o.is_nested {
            css_class.push(' ');
            css_class.push_str(php_trim(&o.colors.overlay_css_classes.join(" ")));
            if !o.colors.overlay_inline_styles.is_empty() {
                style_attribute = format!(" style=\"{}\"", esc_attr(ctx, &o.colors.overlay_inline_styles));
            }
        }
        if page.page_id as i64 == front_page_id {
            css_class.push_str(" menu-item-home");
        }

        let title = if rf_core::php::truthy(&Value::String(page.title.clone())) { page.title.clone() } else { t(ctx, "(no title)") };
        let aria_label = rf_core::util::sprintf(&t(ctx, "%s submenu"), &[&strip_all_tags(&title)]);

        markup.push_str(&format!("<li class=\"wp-block-pages-list__item{}\"{}>", esc_attr(ctx, &css_class), style_attribute));

        if page.children.is_some() && o.is_navigation_child && open_on_click {
            markup.push_str(&format!(
                "<button aria-label=\"{}\" class=\"{} wp-block-navigation-submenu__toggle\" aria-expanded=\"false\">{}</button><span class=\"wp-block-page-list__submenu-icon wp-block-navigation__submenu-icon\">{SUBMENU_SVG}</span>",
                esc_attr(ctx, &aria_label),
                esc_attr(ctx, navigation_child_content_class),
                kses_post(ctx, &title)
            ));
        } else {
            markup.push_str(&format!(
                "<a class=\"wp-block-pages-list__item__link{}\" href=\"{}\"{}>{}</a>",
                esc_attr(ctx, navigation_child_content_class),
                esc_url(ctx, &page.link),
                aria_current,
                kses_post(ctx, &title)
            ));
        }

        if let Some(children) = &page.children {
            if o.is_navigation_child && o.show_submenu_icons && !open_on_click {
                markup.push_str(&format!(
                    "<button aria-label=\"{}\" class=\"wp-block-navigation__submenu-icon wp-block-navigation-submenu__toggle\" aria-expanded=\"false\">{SUBMENU_SVG}</button>",
                    esc_attr(ctx, &aria_label)
                ));
            }
            markup.push_str("<ul class=\"wp-block-navigation__submenu-container\">");
            markup.push_str(&block_core_page_list_render_nested_page_list(ctx, o, children, depth + 1));
            markup.push_str("</ul>");
        }
        markup.push_str("</li>");
    }
    markup
}

/// `block_core_page_list_nest_pages( $current_level, $children )`.
pub fn block_core_page_list_nest_pages(current_level: &IndexMap<u64, PageEntry>, children: &IndexMap<u64, IndexMap<u64, PageEntry>>) -> IndexMap<u64, PageEntry> {
    let mut out = current_level.clone();
    for (key, current) in out.iter_mut() {
        if let Some(c) = children.get(key) {
            current.children = Some(block_core_page_list_nest_pages(c, children));
        }
    }
    out
}

/// `render_block_core_page_list( $attributes, $content, $block )`.
pub fn render_block_core_page_list(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    let parent_page_id = attributes.get("parentPageID").cloned().unwrap_or(json!(0));
    let is_nested = block.context.get("core/isInsideSubmenu").is_some_and(|v| !rf_blocks::php_json::php_empty(v));

    let all_pages = rf_models::posts::query::get_pages(ctx, &json!({"sort_column": "menu_order,post_title", "order": "asc"})).ok().flatten().unwrap_or_default();
    if all_pages.is_empty() {
        return String::new();
    }

    let mut top_level_pages: IndexMap<u64, PageEntry> = IndexMap::new();
    let mut pages_with_children: IndexMap<u64, IndexMap<u64, PageEntry>> = IndexMap::new();
    let mut active_page_ancestor_ids: Vec<u64> = Vec::new();
    let queried = rf_query::conditionals::get_queried_object_id(ctx);

    for page in &all_pages {
        let is_active = page.id != 0 && queried == page.id as i64;
        if is_active {
            active_page_ancestor_ids = rf_models::posts::query::get_post_ancestors(ctx, page.id).unwrap_or_default();
        }
        let entry = PageEntry {
            page_id: page.id,
            title: page.post_title.clone(),
            link: rf_query::links::get_permalink(ctx, page),
            is_active,
            children: None,
        };
        if page.post_parent != 0 {
            pages_with_children.entry(page.post_parent).or_default().insert(page.id, entry);
        } else {
            top_level_pages.insert(page.id, entry);
        }
    }

    let colors = block_core_page_list_build_css_colors(&block.context);
    let css_classes = php_trim(&colors.css_classes.join(" ")).to_string();
    let style_attribute = colors.inline_styles.clone();

    let mut nested_pages = block_core_page_list_nest_pages(&top_level_pages, &pages_with_children);

    let parent_is_zero = matches!(&parent_page_id, Value::Number(n) if n.as_i64() == Some(0));
    if !parent_is_zero {
        let key = match &parent_page_id {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.parse::<u64>().ok().filter(|n| n.to_string() == *s),
            _ => None,
        };
        let Some(children) = key.and_then(|k| pages_with_children.get(&k)) else {
            return String::new();
        };
        nested_pages = block_core_page_list_nest_pages(children, &pages_with_children);
    }

    let is_navigation_child = block.context.contains_key("showSubmenuIcon");
    let submenu_visibility = if is_navigation_child { block_core_page_list_get_submenu_visibility(&block.context) } else { "hover".into() };
    let show_submenu_icons = block.context.get("showSubmenuIcon").is_some_and(rf_core::php::truthy);

    let items_markup = block_core_page_list_render_nested_page_list(
        ctx,
        &NestedPageListOptions {
            submenu_visibility: &submenu_visibility,
            show_submenu_icons,
            is_navigation_child,
            is_nested,
            active_page_ancestor_ids: &active_page_ancestor_ids,
            colors: &colors,
        },
        &nested_pages,
        0,
    );
    let wrapper_attributes = wrapper(ctx, &[("class", &css_classes), ("style", &style_attribute)]);
    if is_nested { items_markup } else { format!("<ul {wrapper_attributes}>{items_markup}</ul>") }
}
