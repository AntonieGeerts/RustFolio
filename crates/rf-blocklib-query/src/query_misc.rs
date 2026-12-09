//! `core/query-no-results`, `core/query-title` and `core/query-total`
//! (wp-includes/blocks/query-no-results.php, query-title.php, query-total.php).

use crate::query_vars::build_query_vars_from_query_block;
use crate::util::{attr, bctx, get_page, int, page_key, php_trim, s, t, tn, wrapper, wrapper_with_class};
use rf_blocks::Block;
use rf_core::hooks::{add_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::util::sprintf;
use rf_core::{Ctx, Value, json};
use rf_query::WpQuery;

/// `render_block_core_query_no_results( $attributes, $content, $block )`.
pub fn render_block_core_query_no_results(ctx: &Ctx, attributes: &Value, content: &str, block: &Block) -> String {
    if php_trim(content).is_empty() {
        return String::new();
    }
    let page_key = page_key(block);
    let page = get_page(ctx, &page_key);
    // Override the custom query with the global query if needed.
    let use_global_query = bctx(block, &["query", "inherit"]).is_some_and(truthy);
    let query = if use_global_query {
        rf_query::main_query(ctx)
    } else {
        WpQuery::new(ctx, &build_query_vars_from_query_block(ctx, block, page))
    };
    if query.post_count() > 0 {
        return String::new();
    }
    let classes = if crate::util::has_link_color(attributes) { "has-link-color" } else { "" };
    let wrapper_attributes = wrapper_with_class(ctx, classes);
    format!("<div {wrapper_attributes}>{content}</div>")
}

/// `get_post_type()` of the global post (`None` = false).
fn current_post_type(ctx: &Ctx) -> Option<String> {
    rf_query::global_post(ctx).map(|p| p.post_type)
}

/// `render_block_core_query_title( $attributes, $content, $block )`.
pub fn render_block_core_query_title(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let type_ = attr(attributes, &["type"]).map(to_php_string);
    let is_archive = rf_query::conditionals::is_archive(ctx);
    let is_search = rf_query::conditionals::is_search(ctx);
    let post_type: Option<Value> = match bctx(block, &["query", "postType"]) {
        Some(v) => Some(v.clone()),
        None => current_post_type(ctx).map(Value::String),
    };
    let type_s = type_.clone().unwrap_or_default();
    if type_.as_deref().is_none_or(|t| t.is_empty() || t == "0")
        || (type_s == "archive" && !is_archive)
        || (type_s == "search" && !is_search)
        || (type_s == "post-type" && !post_type.as_ref().is_some_and(truthy))
    {
        return String::new();
    }

    let mut title = String::new();
    if is_archive {
        let show_prefix = attr(attributes, &["showPrefix"]).map(truthy).unwrap_or(true);
        if !show_prefix {
            add_filter(ctx, "get_the_archive_title_prefix", "__return_empty_string", 1, |_, _, _| json!(""));
            title = rf_query::general_template::get_the_archive_title(ctx);
            remove_filter(ctx, "get_the_archive_title_prefix", "__return_empty_string", Some(1));
        } else {
            title = rf_query::general_template::get_the_archive_title(ctx);
        }
    }
    if is_search {
        title = t(ctx, "Search results");
        if attr(attributes, &["showSearchTerm"]).is_some_and(truthy) {
            title = sprintf(&t(ctx, "Search results for: &#8220;%s&#8221;"), &[&rf_query::general_template::get_search_query(ctx, true)]);
        }
    }
    if type_s == "post-type" {
        let pt = post_type.as_ref().map(to_php_string).unwrap_or_default();
        let Some(post_type_object) = rf_models::post_types::get_post_type_object(ctx, &pt) else { return String::new() };
        let post_type_name = post_type_object.labels.get("singular_name").cloned().unwrap_or_default();
        let show_prefix = attr(attributes, &["showPrefix"]).map(truthy).unwrap_or(true);
        title = if show_prefix { sprintf(&t(ctx, "Post Type: &#8220;%s&#8221;"), &[&post_type_name]) } else { post_type_name };
    }

    let level = attr(attributes, &["level"]).map(|v| int(Some(v))).unwrap_or(1);
    let tag_name = if level == 0 { "p".to_string() } else { format!("h{level}") };
    let align_class_name = match attr(attributes, &["textAlign"]).filter(|v| truthy(v)) {
        Some(a) => format!("has-text-align-{}", to_php_string(a)),
        None => String::new(),
    };
    let wrapper_attributes = wrapper_with_class(ctx, &align_class_name);
    format!("<{tag_name} {wrapper_attributes}>{title}</{tag_name}>")
}

/// `render_block_core_query_total( $attributes, $content, $block )`.
pub fn render_block_core_query_total(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let wrapper_attributes = wrapper(ctx);
    let (query_to_use, current_page) = if bctx(block, &["query", "inherit"]).is_some_and(truthy) {
        let paged = rf_query::conditionals::get_query_var(ctx, "paged", json!(1));
        (rf_query::main_query(ctx), int(Some(&paged)).max(1))
    } else {
        let page_key = page_key(block);
        // `(int) ( $_GET[ $page_key ] ?? 1 )`.
        let current_page = match crate::util::get_param(ctx, &page_key) {
            Some(v) => int(Some(v)),
            None => 1,
        };
        (WpQuery::new(ctx, &build_query_vars_from_query_block(ctx, block, current_page)), current_page)
    };
    let max_rows = query_to_use.found_posts();
    let posts_per_page = int(query_to_use.data().query_vars.get("posts_per_page"));

    // Calculate the range of posts being displayed.
    let start = if max_rows == 0 { 0 } else { (current_page - 1) * posts_per_page + 1 };
    let end = (start + posts_per_page - 1).min(max_rows);

    let display_type = s(attr(attributes, &["displayType"]));
    let output = match display_type.as_str() {
        "range-display" => {
            if start == end {
                sprintf(&t(ctx, "Displaying %1$s of %2$s"), &[&start.to_string(), &max_rows.to_string()])
            } else {
                sprintf(&t(ctx, "Displaying %1$s – %2$s of %3$s"), &[&start.to_string(), &end.to_string(), &max_rows.to_string()])
            }
        }
        _ => sprintf(&tn(ctx, "%d result found", "%d results found", max_rows), &[&max_rows.to_string()]),
    };
    format!("<div {wrapper_attributes}>{output}</div>")
}
