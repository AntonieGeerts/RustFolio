//! `core/home-link` (wp-includes/blocks/home-link.php).

use crate::util::*;
use rf_blocks::Block;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value};
use rf_query::conditionals as q;

/// `block_core_home_link_build_css_colors( $context )` → `(css_classes, inline_styles)`.
pub fn block_core_home_link_build_css_colors(context: &Map<String, Value>) -> (Vec<String>, String) {
    let mut classes = Vec::new();
    let mut styles = String::new();
    let has_named_text_color = context.contains_key("textColor");
    let has_custom_text_color = isset_path(context, &["style", "color", "text"]);
    if has_custom_text_color || has_named_text_color {
        classes.push("has-text-color".to_string());
    }
    if has_named_text_color {
        classes.push(format!("has-{}-color", to_php_string(&context["textColor"])));
    } else if has_custom_text_color {
        styles.push_str(&format!("color: {};", s_path(context, &["style", "color", "text"])));
    }
    let has_named_background_color = context.contains_key("backgroundColor");
    let has_custom_background_color = isset_path(context, &["style", "color", "background"]);
    if has_custom_background_color || has_named_background_color {
        classes.push("has-background".to_string());
    }
    if has_named_background_color {
        classes.push(format!("has-{}-background-color", to_php_string(&context["backgroundColor"])));
    } else if has_custom_background_color {
        styles.push_str(&format!("background-color: {};", s_path(context, &["style", "color", "background"])));
    }
    (classes, styles)
}

/// `is_front_page() || ( is_home() && page_for_posts != queried object id )`.
fn is_current(ctx: &Ctx) -> bool {
    q::is_front_page(ctx) || (q::is_home(ctx) && rf_core::options::get_option_i64(ctx, "page_for_posts") != q::get_queried_object_id(ctx))
}

/// `block_core_home_link_build_li_wrapper_attributes( $context )`.
pub fn block_core_home_link_build_li_wrapper_attributes(ctx: &Ctx, context: &Map<String, Value>) -> String {
    let (mut classes, style) = block_core_home_link_build_css_colors(context);
    classes.push("wp-block-navigation-item".into());
    if is_current(ctx) {
        classes.push("current-menu-item".into());
    }
    wrapper(ctx, &[("class", &classes.join(" ")), ("style", &style)])
}

/// `render_block_core_home_link( $attributes, $content, $block )`.
pub fn render_block_core_home_link(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    let label = if empty(&attributes, "label") { t(ctx, "Home") } else { s(&attributes, "label") };
    let aria_current = if is_current(ctx) { " aria-current=\"page\"" } else { "" };
    let target = if is_true(&attributes, "opensInNewTab") { " target=\"_blank\"" } else { "" };
    let description = if !empty(&attributes, "description") {
        format!("<span class=\"wp-block-navigation-item__description\">{}</span>", kses_post(ctx, &s(&attributes, "description")))
    } else {
        String::new()
    };
    format!(
        "<li {}><a class=\"wp-block-home-link__content wp-block-navigation-item__content\" href=\"{}\" rel=\"home\" {}{}>{}{}</a></li>",
        block_core_home_link_build_li_wrapper_attributes(ctx, &block.context),
        esc_url(ctx, &rf_core::links::home_url(ctx, "")),
        target,
        aria_current,
        kses_post(ctx, &label),
        description
    )
}
