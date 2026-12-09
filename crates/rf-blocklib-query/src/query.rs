//! `core/query` (wp-includes/blocks/query.php): the render callback (enhanced pagination
//! directives, `wp-block-query` style handle toggling) and the
//! `block_core_query_disable_enhanced_pagination` `render_block_data` filter.

use crate::util::{attr, s};
use rf_blocks::Block;
use rf_core::hooks::{add_filter, remove_filter};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Value, json};
use rf_html::TagProcessor;
use std::collections::HashMap;

/// Id of the boot `render_block_core/query` filter that drops the `wp-block-query` style when
/// a non-interactive Query block removed it from the block type's style handles (see
/// [`render_block_core_query`]).
pub const STYLE_HANDLE_FILTER_ID: &str = "rf_blocklib_query::query_style_handles";
/// Id of the request-time `render_block_core/query` closure of
/// [`block_core_query_disable_enhanced_pagination`].
pub const DISABLE_ENHANCED_FILTER_ID: &str = "block_core_query_disable_enhanced_pagination::render_query_callback";

const STYLE_ASSET: &str = "wp-block-query";

/// Per-request statics of `render_block_core_query()` / `block_core_query_disable_enhanced_pagination()`.
#[derive(Default)]
struct QueryState {
    /// `static $enhanced_query_stack`.
    enhanced_query_stack: Vec<String>,
    /// `static $dirty_enhanced_queries` (only `true` entries; `null` = removed).
    dirty_enhanced_queries: HashMap<String, bool>,
    /// `static $render_query_callback` is set.
    render_query_callback: bool,
    /// The style handle of the block type was removed by this render callback
    /// (`$block->block_type->style_handles = array_diff( … )`): dequeue it after
    /// `WP_Block::render()` enqueued the (shared, immutable) type's handles.
    drop_style: bool,
    /// The style handle was removed earlier in this request and not re-added.
    style_removed: bool,
}

/// `wp_style_is( $handle )` (enqueued) including styles enqueued while rendering blocks.
fn style_enqueued(ctx: &Ctx, handle: &str) -> bool {
    if ctx.st::<rf_blocks::BlockAssetsUsed>().borrow().styles.iter().any(|h| h == handle) {
        return true;
    }
    rf_assets::styles::wp_style_is(ctx, handle, "enqueued")
}

/// `render_block_core_query( $attributes, $content, $block )`.
pub fn render_block_core_query(ctx: &Ctx, attributes: &Value, content: &str, block: &Block) -> String {
    let mut content = content.to_string();
    let is_interactive = attr(attributes, &["enhancedPagination"]) == Some(&Value::Bool(true)) && attr(attributes, &["queryId"]).is_some();

    if is_interactive {
        rf_assets::script_modules::wp_enqueue_script_module_id(ctx, "@wordpress/block-library/query/view");
        let mut p = TagProcessor::new(content.clone());
        if p.next_tag(()) {
            let query_id = s(attr(attributes, &["queryId"]));
            p.set_attribute("data-wp-interactive", "core/query");
            p.set_attribute("data-wp-router-region", format!("query-{query_id}").as_str());
            p.set_attribute("data-wp-context", "{}");
            p.set_attribute("data-wp-key", query_id.as_str());
            content = p.get_updated_html();
        }
    }

    // Add the styles to the block type if the block is interactive and remove them if
    // it's not. Block types are shared and immutable here: the effect of removing the
    // handle (the style is not enqueued by this render) is applied by the boot
    // `render_block_core/query` filter, which runs right after the enqueue.
    if !style_enqueued(ctx, STYLE_ASSET) {
        let in_handles = block.block_type.as_ref().is_some_and(|bt| bt.style_handles.iter().any(|h| h == STYLE_ASSET));
        let st = ctx.st::<QueryState>();
        let mut st = st.borrow_mut();
        let currently_in = in_handles && !st.style_removed;
        if !is_interactive && currently_in {
            st.style_removed = true;
        }
        if is_interactive && !currently_in && st.style_removed {
            st.style_removed = false;
        }
        st.drop_style = st.style_removed;
    } else {
        let st = ctx.st::<QueryState>();
        let mut st = st.borrow_mut();
        st.drop_style = false;
    }

    content
}

/// The boot `render_block_core/query` filter: undoes the enqueue of a removed
/// `wp-block-query` handle (see [`render_block_core_query`]).
fn query_style_handles_filter(ctx: &Ctx, content: Value) -> Value {
    let drop = {
        let st = ctx.st::<QueryState>();
        let mut st = st.borrow_mut();
        std::mem::take(&mut st.drop_style)
    };
    if drop {
        rf_blocks::assets::dequeue_block_style(ctx, STYLE_ASSET);
    }
    content
}

fn has_enhanced_pagination(parsed_block: &Value) -> bool {
    let attrs = parsed_block.get("attrs");
    attrs.and_then(|a| a.get("enhancedPagination")) == Some(&Value::Bool(true))
        && attrs.and_then(|a| a.get("queryId")).is_some_and(|v| !v.is_null())
}

/// `block_core_query_disable_enhanced_pagination( $parsed_block )` — the
/// `render_block_data` filter. Returns the parsed block unmodified.
pub fn block_core_query_disable_enhanced_pagination(ctx: &Ctx, parsed_block: Value) -> Value {
    let block_name = parsed_block.get("blockName").filter(|v| !v.is_null()).map(to_php_string);
    let block_type = block_name.as_deref().and_then(|n| rf_blocks::get_block_type(ctx, n));
    let has_enhanced = has_enhanced_pagination(&parsed_block);
    let supports_client_navigation = block_type.as_ref().and_then(|bt| bt.supports.as_ref()).is_some_and(|s| {
        let i = s.get("interactivity");
        i.and_then(|i| i.get("clientNavigation")) == Some(&Value::Bool(true)) || i == Some(&Value::Bool(true))
    });

    if block_name.as_deref() == Some("core/query") && has_enhanced {
        let query_id = parsed_block.get("attrs").and_then(|a| a.get("queryId")).map(to_php_string).unwrap_or_default();
        let install = {
            let st = ctx.st::<QueryState>();
            let mut st = st.borrow_mut();
            st.enhanced_query_stack.push(query_id);
            if st.render_query_callback {
                false
            } else {
                st.render_query_callback = true;
                true
            }
        };
        if install {
            add_filter(ctx, "render_block_core/query", DISABLE_ENHANCED_FILTER_ID, 10, |ctx, content, args| {
                let block = args.first().cloned().unwrap_or(Value::Null);
                if !has_enhanced_pagination(&block) {
                    return content;
                }
                let query_id = block.get("attrs").and_then(|a| a.get("queryId")).map(to_php_string).unwrap_or_default();
                let dirty = ctx.st::<QueryState>().borrow().dirty_enhanced_queries.contains_key(&query_id);
                if dirty {
                    // Disable navigation in the router store config.
                    rf_html::interactivity::wp_interactivity_config(ctx, "core/router", Some(&json!({"clientNavigationDisabled": true})));
                    ctx.st::<QueryState>().borrow_mut().dirty_enhanced_queries.remove(&query_id);
                }
                let empty = {
                    let st = ctx.st::<QueryState>();
                    let mut st = st.borrow_mut();
                    st.enhanced_query_stack.pop();
                    if st.enhanced_query_stack.is_empty() {
                        st.render_query_callback = false;
                        true
                    } else {
                        false
                    }
                };
                if empty {
                    remove_filter(ctx, "render_block_core/query", DISABLE_ENHANCED_FILTER_ID, Some(10));
                }
                content
            });
        }
    } else {
        let st = ctx.st::<QueryState>();
        let mut st = st.borrow_mut();
        if !st.enhanced_query_stack.is_empty() && block_name.is_some() && !supports_client_navigation {
            let ids = st.enhanced_query_stack.clone();
            for id in ids {
                st.dirty_enhanced_queries.insert(id, true);
            }
        }
    }
    parsed_block
}

/// Boot registration of the query.php hooks.
pub(crate) fn register(b: &mut AppBuilder) {
    // add_filter( 'render_block_data', 'block_core_query_disable_enhanced_pagination', 10, 1 );
    b.hooks.add_filter("render_block_data", "block_core_query_disable_enhanced_pagination", 10, |ctx, v, _| {
        block_core_query_disable_enhanced_pagination(ctx, v)
    });
    b.hooks.add_filter("render_block_core/query", STYLE_HANDLE_FILTER_ID, i32::MIN, |ctx, v, _| query_style_handles_filter(ctx, v));
}
