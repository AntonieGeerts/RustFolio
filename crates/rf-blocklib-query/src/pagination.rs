//! `core/query-pagination`, `core/query-pagination-next`, `core/query-pagination-previous`
//! and `core/query-pagination-numbers` (wp-includes/blocks/query-pagination*.php).

use crate::post_template::closure_id;
use crate::query_vars::{build_query_vars_from_query_block, get_query_pagination_arrow};
use crate::util::{attr, bctx, esc_html, esc_url, get_page, int, nonempty, page_key, php_trim, s, t, wrapper, wrapper_with};
use rf_blocks::Block;
use rf_core::hooks::{add_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};
use rf_html::TagProcessor;
use rf_html::types::TagQuery;
use rf_query::WpQuery;

/// `render_block_core_query_pagination( $attributes, $content )`.
pub fn render_block_core_query_pagination(ctx: &Ctx, attributes: &Value, content: &str, _block: &Block) -> String {
    if php_trim(content).is_empty() {
        return String::new();
    }
    let classes = if crate::util::has_link_color(attributes) { "has-link-color" } else { "" };
    let wrapper_attributes = wrapper_with(ctx, &[("aria-label", t(ctx, "Pagination")), ("class", classes.to_string())]);
    format!("<nav {wrapper_attributes}>{content}</nav>")
}

/// `add_query_arg( $key, $value )` on the current request URI.
fn add_query_arg_current(ctx: &Ctx, key: &str, value: i64) -> String {
    let v = value.to_string();
    rf_core::util::add_query_arg(&[(key, Some(v.as_str()))], &ctx.request_uri())
}

/// Adds the enhanced-pagination directives to the first `a.{class}` of `content`.
fn add_navigation_directives(content: &str, class_name: &str, key: &str) -> String {
    let mut p = TagProcessor::new(content.to_string());
    let q = TagQuery { tag_name: Some("a".into()), class_name: Some(class_name.into()), ..Default::default() };
    if p.next_tag(q) {
        p.set_attribute("data-wp-key", key);
        p.set_attribute("data-wp-on--click", "core/query::actions.navigate");
        p.set_attribute("data-wp-on--mouseenter", "core/query::actions.prefetch");
        p.set_attribute("data-wp-watch", "core/query::callbacks.prefetch");
        return p.get_updated_html();
    }
    content.to_string()
}

/// The label of a next/previous link (`$label_text`, `$label`) and the arrow.
fn label_parts(ctx: &Ctx, attributes: &Value, block: &Block, default_label: &str, is_next: bool) -> (String, String, Option<String>) {
    let show_label = bctx(block, &["showLabel"]).map(truthy).unwrap_or(true);
    let label_text = match attr(attributes, &["label"]).filter(|v| truthy(v)) {
        Some(l) => esc_html(ctx, &to_php_string(l)),
        None => t(ctx, default_label),
    };
    let label = if show_label { label_text.clone() } else { String::new() };
    (label_text, label, get_query_pagination_arrow(block, is_next))
}

/// `render_block_core_query_pagination_next( $attributes, $content, $block )`.
pub fn render_block_core_query_pagination_next(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let page_key = page_key(block);
    let enhanced_pagination = bctx(block, &["enhancedPagination"]).is_some_and(truthy);
    let page = get_page(ctx, &page_key);
    let mut max_page = int(bctx(block, &["query", "pages"]));

    let mut wrapper_attributes = wrapper(ctx);
    let (label_text, mut label, pagination_arrow) = label_parts(ctx, attributes, block, "Next Page", true);
    if label.is_empty() {
        wrapper_attributes.push_str(&format!(" aria-label=\"{label_text}\""));
    }
    if let Some(arrow) = pagination_arrow.filter(|a| !a.is_empty()) {
        label.push_str(&arrow);
    }
    let mut content: Option<String> = Some(String::new());

    // Check if the pagination is for Query that inherits the global context.
    if bctx(block, &["query", "inherit"]).is_some_and(truthy) {
        let id = closure_id(ctx, "render_block_core_query_pagination_next::filter_link_attributes");
        let wa = wrapper_attributes.clone();
        add_filter(ctx, "next_posts_link_attributes", &id, 10, move |_, _, _| Value::String(wa.clone()));
        // Take into account if we have set a bigger `max page` than what the query has.
        let wp_query_max = rf_query::main_query(ctx).max_num_pages();
        if max_page > wp_query_max {
            max_page = wp_query_max;
        }
        content = rf_rewrite::nav::get_next_posts_link(ctx, Some(&label), max_page);
        remove_filter(ctx, "next_posts_link_attributes", &id, Some(10));
    } else if max_page == 0 || max_page > page {
        let custom_query = WpQuery::new(ctx, &build_query_vars_from_query_block(ctx, block, page));
        let custom_query_max_pages = custom_query.max_num_pages();
        if custom_query_max_pages != 0 && custom_query_max_pages != page {
            content = Some(format!(
                "<a href=\"{}\" {wrapper_attributes}>{label}</a>",
                esc_url(ctx, &add_query_arg_current(ctx, &page_key, page + 1))
            ));
        }
        rf_query::conditionals::wp_reset_postdata(ctx);
    }

    if enhanced_pagination && let Some(c) = &content {
        content = Some(add_navigation_directives(c, "wp-block-query-pagination-next", "query-pagination-next"));
    }
    content.unwrap_or_default()
}

/// `render_block_core_query_pagination_previous( $attributes, $content, $block )`.
pub fn render_block_core_query_pagination_previous(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let page_key = page_key(block);
    let enhanced_pagination = bctx(block, &["enhancedPagination"]).is_some_and(truthy);
    let max_page = int(bctx(block, &["query", "pages"]));
    let page = get_page(ctx, &page_key);
    let mut wrapper_attributes = wrapper(ctx);
    let (label_text, mut label, pagination_arrow) = label_parts(ctx, attributes, block, "Previous Page", false);
    if label.is_empty() {
        wrapper_attributes.push_str(&format!(" aria-label=\"{label_text}\""));
    }
    if let Some(arrow) = pagination_arrow.filter(|a| !a.is_empty()) {
        label = format!("{arrow}{label}");
    }
    let mut content: Option<String> = Some(String::new());
    if bctx(block, &["query", "inherit"]).is_some_and(truthy) {
        let id = closure_id(ctx, "render_block_core_query_pagination_previous::filter_link_attributes");
        let wa = wrapper_attributes.clone();
        add_filter(ctx, "previous_posts_link_attributes", &id, 10, move |_, _, _| Value::String(wa.clone()));
        content = rf_rewrite::nav::get_previous_posts_link(ctx, Some(&label));
        remove_filter(ctx, "previous_posts_link_attributes", &id, Some(10));
    } else {
        let block_query = WpQuery::new(ctx, &build_query_vars_from_query_block(ctx, block, page));
        let block_max_pages = block_query.max_num_pages();
        let total = if max_page == 0 || max_page > block_max_pages { block_max_pages } else { max_page };
        rf_query::conditionals::wp_reset_postdata(ctx);
        if 1 < page && page <= total {
            content = Some(format!(
                "<a href=\"{}\" {wrapper_attributes}>{label}</a>",
                esc_url(ctx, &add_query_arg_current(ctx, &page_key, page - 1))
            ));
        }
    }
    if enhanced_pagination && let Some(c) = &content {
        content = Some(add_navigation_directives(c, "wp-block-query-pagination-previous", "query-pagination-previous"));
    }
    content.unwrap_or_default()
}

/// `render_block_core_query_pagination_numbers( $attributes, $content, $block )`.
pub fn render_block_core_query_pagination_numbers(ctx: &Ctx, _attributes: &Value, _content: &str, block: &Block) -> String {
    let page_key = page_key(block);
    let enhanced_pagination = bctx(block, &["enhancedPagination"]).is_some_and(truthy);
    let page = get_page(ctx, &page_key);
    let max_page = int(bctx(block, &["query", "pages"]));

    let wrapper_attributes = wrapper(ctx);
    let block_attributes = block.attributes();
    let mid_size = block_attributes.get("midSize").filter(|v| !v.is_null()).map(|v| int(Some(v)));
    let content: Value = if bctx(block, &["query", "inherit"]).is_some_and(truthy) {
        let wp_max = rf_query::main_query(ctx).max_num_pages();
        // Take into account if we have set a bigger `max page` than what the query has.
        let total = if max_page == 0 || max_page > wp_max { wp_max } else { max_page };
        let mut paginate_args = Map::new();
        paginate_args.insert("prev_next".into(), json!(false));
        paginate_args.insert("total".into(), json!(total));
        if let Some(m) = mid_size {
            paginate_args.insert("mid_size".into(), json!(m));
        }
        rf_rewrite::nav::paginate_links(ctx, &Value::Object(paginate_args))
    } else {
        let block_query = WpQuery::new(ctx, &build_query_vars_from_query_block(ctx, block, page));
        // `paginate_links` works with the global $wp_query, so we have to temporarily
        // switch it with our custom query.
        let prev_wp_query = rf_query::main_query(ctx);
        rf_query::set_wp_query(ctx, block_query.clone());
        let wp_max = block_query.max_num_pages();
        let total = if max_page == 0 || max_page > wp_max { wp_max } else { max_page };
        let mut paginate_args = Map::new();
        paginate_args.insert("base".into(), json!("%_%"));
        paginate_args.insert("format".into(), json!(format!("?{page_key}=%#%")));
        paginate_args.insert("current".into(), json!(page.max(1)));
        paginate_args.insert("total".into(), json!(total));
        paginate_args.insert("prev_next".into(), json!(false));
        if let Some(m) = mid_size {
            paginate_args.insert("mid_size".into(), json!(m));
        }
        if page != 1 {
            paginate_args.insert("add_args".into(), json!({"cst": ""}));
        }
        // We still need to preserve `paged` query param if exists, as is used for Queries
        // that inherit from global context.
        let paged_v = crate::util::get_param(ctx, "paged");
        let paged = if nonempty(paged_v) { int(paged_v) } else { 0 };
        if paged != 0 {
            paginate_args.insert("add_args".into(), json!({"paged": paged}));
        }
        let c = rf_rewrite::nav::paginate_links(ctx, &Value::Object(paginate_args));
        rf_query::conditionals::wp_reset_postdata(ctx);
        rf_query::set_wp_query(ctx, prev_wp_query);
        c
    };

    if !truthy(&content) {
        return String::new();
    }
    let mut content = s(Some(&content));

    if enhanced_pagination {
        let mut p = TagProcessor::new(content.clone());
        let mut tag_index = 0;
        let q = TagQuery { class_name: Some("page-numbers".into()), ..Default::default() };
        while p.next_tag(q.clone()) {
            if p.get_attribute("data-wp-key").is_none() {
                p.set_attribute("data-wp-key", format!("index-{tag_index}").as_str());
                tag_index += 1;
            }
            if p.get_tag().as_deref() == Some("A") {
                p.set_attribute("data-wp-on--click", "core/query::actions.navigate");
            }
        }
        content = p.get_updated_html();
    }

    format!("<div {wrapper_attributes}>{content}</div>")
}
