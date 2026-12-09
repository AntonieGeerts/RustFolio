//! `core/post-template` (wp-includes/blocks/post-template.php).

use crate::query_vars::build_query_vars_from_query_block;
use crate::thumbnail::update_post_thumbnail_cache;
use crate::util::{attr, bctx, esc_attr, get_page, nonempty, page_key, s, wrapper_with_class};
use rf_blocks::{Block, ParsedBlock};
use rf_core::hooks::{add_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};
use rf_query::WpQuery;
use std::rc::Rc;

/// Per-request counter used to give each `render_block_context` closure a unique id (PHP
/// closures are distinct callables).
#[derive(Default)]
pub(crate) struct ClosureIds(u64);

/// A unique hook id for a request-time closure.
pub(crate) fn closure_id(ctx: &Ctx, base: &str) -> String {
    let st = ctx.st::<ClosureIds>();
    let mut st = st.borrow_mut();
    st.0 += 1;
    format!("{base}#{}", st.0)
}

/// `block_core_post_template_uses_featured_image( $inner_blocks )` over parsed blocks.
pub fn block_core_post_template_uses_featured_image(inner_blocks: &[ParsedBlock]) -> bool {
    for block in inner_blocks {
        let name = block.block_name.as_deref();
        if name == Some("core/post-featured-image") {
            return true;
        }
        if name == Some("core/cover") && block.attrs.get("useFeaturedImage").is_some_and(truthy) {
            return true;
        }
        if !block.inner_blocks.is_empty() && block_core_post_template_uses_featured_image(&block.inner_blocks) {
            return true;
        }
    }
    false
}

/// `clone $wp_query` (a separate `WP_Query` object with the same state).
pub fn clone_query(q: &Rc<WpQuery>) -> Rc<WpQuery> {
    let c = WpQuery::empty();
    *c.data_mut() = q.data().clone();
    c
}

/// Renders `$block->parsed_block` renamed to `core/null` with `dynamic => false` while a
/// `render_block_context` filter (priority 1) adds `extra` to the inner blocks' context —
/// the per-item rendering of the Post Template and Term Template blocks.
pub(crate) fn render_item_with_context(ctx: &Ctx, block: &Block, base_id: &str, extra: Vec<(&'static str, Value)>) -> String {
    let mut block_instance = block.parsed_block.clone();
    block_instance.block_name = Some("core/null".to_string());
    let id = closure_id(ctx, base_id);
    add_filter(ctx, "render_block_context", &id, 1, move |_ctx, context, _args| {
        let mut m = match context {
            Value::Object(m) => m,
            Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
            _ => Map::new(),
        };
        for (k, v) in &extra {
            m.insert((*k).to_string(), v.clone());
        }
        Value::Object(m)
    });
    let mut instance = Block::new(ctx, block_instance, Map::new());
    let out = instance.render_with(ctx, false);
    remove_filter(ctx, "render_block_context", &id, Some(1));
    out
}

/// `render_block_core_post_template( $attributes, $content, $block )`.
pub fn render_block_core_post_template(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let page_key = page_key(block);
    let enhanced_pagination = bctx(block, &["enhancedPagination"]).is_some_and(truthy);
    let page = get_page(ctx, &page_key);

    // Use global query if needed.
    let use_global_query = bctx(block, &["query", "inherit"]).is_some_and(truthy);
    let query = if use_global_query {
        let wp_query = rf_query::main_query(ctx);
        if rf_query::conditionals::in_the_loop(ctx) {
            let q = clone_query(&wp_query);
            q.rewind_posts();
            q
        } else {
            wp_query
        }
    } else {
        let query_args = build_query_vars_from_query_block(ctx, block, page);
        WpQuery::new(ctx, &query_args)
    };

    if !query.have_posts(ctx) {
        return String::new();
    }

    if block_core_post_template_uses_featured_image(&block.parsed_block.inner_blocks) {
        update_post_thumbnail_cache(ctx, Some(&query));
    }

    let mut classnames = String::new();
    if let (Some(layout), Some(_)) = (bctx(block, &["displayLayout"]), bctx(block, &["query"]))
        && layout.get("type").map(to_php_string).as_deref() == Some("flex")
        && layout.get("type").is_some_and(Value::is_string)
    {
        classnames = format!("is-flex-container columns-{}", s(layout.get("columns")));
    }
    if crate::util::has_link_color(attributes) {
        classnames.push_str(" has-link-color");
    }
    let is_grid = attr(attributes, &["layout", "type"]).is_some_and(|t| t.as_str() == Some("grid"));
    let column_count = attr(attributes, &["layout", "columnCount"]);
    // Ensure backwards compatibility by flagging the number of columns via classname when using grid layout.
    if is_grid && nonempty(column_count) {
        let c = format!("columns-{}", s(column_count));
        classnames.push(' ');
        classnames.push_str(&rf_formatting::sanitize::sanitize_title(ctx, &c, "", "save"));
    }
    if is_grid && nonempty(column_count) && nonempty(attr(attributes, &["layout", "minimumColumnWidth"])) {
        classnames.push_str(" has-native-responsive-grid");
    }

    let wrapper_attributes = wrapper_with_class(ctx, crate::util::php_trim(&classnames));

    let mut content = String::new();
    while query.have_posts(ctx) {
        query.the_post(ctx);
        let global = rf_query::global_post(ctx);
        let post_id = global.as_ref().map(|p| json!(p.id)).unwrap_or(Value::Bool(false));
        let post_type = global.as_ref().map(|p| json!(p.post_type)).unwrap_or(Value::Bool(false));

        // Render the inner blocks of the Post Template block with `dynamic` set to `false` to
        // prevent calling `render_callback` and ensure that no wrapper markup is included.
        let block_content =
            render_item_with_context(ctx, block, "render_block_core_post_template::filter_block_context", vec![("postType", post_type), ("postId", post_id.clone())]);

        // Wrap the render inner blocks in a `li` element with the appropriate post classes.
        let post_classes = rf_query::post_template::get_post_class(ctx, &json!("wp-block-post"), None).join(" ");
        let inner_block_directives =
            if enhanced_pagination { format!(" data-wp-key=\"post-template-item-{}\"", to_php_string(&post_id)) } else { String::new() };
        content.push_str(&format!("<li{inner_block_directives} class=\"{}\">{block_content}</li>", esc_attr(ctx, &post_classes)));
    }

    // Restore the context of the template tags from a secondary query loop back to the
    // main query loop.
    rf_query::conditionals::wp_reset_postdata(ctx);

    format!("<ul {wrapper_attributes}>{content}</ul>")
}
