//! Top-level rendering (wp-includes/blocks.php): `render_block()`, `do_blocks()`,
//! `_restore_wpautop_hook()` and the excerpt helpers.
//!
//! ## wpautop interplay
//! WordPress' `do_blocks()` (on `the_content` at priority 9) removes `wpautop` (priority
//! 10) for the rest of the current `the_content` run when the content has blocks, and
//! `_restore_wpautop_hook()` re-adds it afterwards. rf-core's `apply_filters()` iterates
//! over a snapshot of the callbacks, so removing a callback mid-run has no effect.
//! Instead `do_blocks()` sets a per-request suppression flag that the `wpautop` callback
//! consumes: register `wpautop` with [`register_the_content_wpautop`] (which wraps it),
//! or register it under the id `"wpautop"` and install [`crate::BlockHookPoints::wpautop`]
//! before [`crate::init`] (which then wraps it, see [`install_wpautop_interplay`]), or
//! check [`wpautop_suppressed_take`] at the start of your own `wpautop` callback. A flag
//! no `wpautop` consumed is cleared at the end of the `the_content` run.

use crate::block::Block;
use crate::parser::{parse_blocks, ParsedBlock};
use crate::php_json::dig;
use crate::serialize::has_blocks;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, doing_filter, has_filter};
use rf_core::hooks::Hooks;
use rf_core::{Ctx, Value};
use serde_json::{json, Map};

/// Per-request flag set by `do_blocks()` when `wpautop` must be skipped for the current
/// `the_content` run (the effect of `remove_filter( 'the_content', 'wpautop' )` +
/// `_restore_wpautop_hook()`).
#[derive(Debug, Clone, Default)]
pub struct WpautopSuppression {
    /// Whether the next `wpautop` run on `the_content` must be skipped.
    pub suppressed: bool,
    /// Whether `do_blocks()` removed `wpautop` once in this request: `_restore_wpautop_hook()`
    /// then re-added it at the end of its priority, after `shortcode_unautop`.
    pub restored: bool,
}

/// Returns (and clears) whether `do_blocks()` asked to skip `wpautop` for the current
/// `the_content` run. A `wpautop` callback registered on `the_content` by another crate
/// must call this and return the content unchanged when it is true.
pub fn wpautop_suppressed_take(ctx: &Ctx) -> bool {
    std::mem::take(&mut ctx.st::<WpautopSuppression>().borrow_mut().suppressed)
}

/// Registers `add_filter( 'the_content', 'wpautop' )` (id `"wpautop"`, priority 10) with
/// `wpautop` wrapped so that `do_blocks()` can suppress it for block content.
pub fn register_the_content_wpautop(hooks: &mut Hooks, wpautop: crate::hookpoints::TextFn) {
    hooks.add_filter("the_content", "wpautop", 10, move |ctx, v, _args| {
        if wpautop_suppressed_take(ctx) {
            return v;
        }
        Value::String(wpautop(ctx, &rf_core::php::to_php_string(&v)))
    });
}

/// Id of the filter that clears a pending wpautop suppression at the very end of a
/// `the_content` run (the role of `_restore_wpautop_hook()`, which re-adds `wpautop` for
/// subsequent `the_content` calls).
pub const RESTORE_WPAUTOP_FILTER_ID: &str = "_restore_wpautop_hook";

/// Boot part of the wpautop interplay, called by [`crate::init`]:
/// * a `the_content` filter at the last priority clears a suppression flag that no
///   `wpautop` consumed (so it cannot leak into the next `the_content` call);
/// * when another crate registered `the_content` → `wpautop` (id `"wpautop"`) and
///   installed [`crate::BlockHookPoints::wpautop`], that callback is replaced, at the
///   same priority, by one that honours the suppression flag.
pub fn install_wpautop_interplay(b: &mut rf_core::AppBuilder) {
    b.hooks.add_filter("the_content", RESTORE_WPAUTOP_FILTER_ID, i32::MAX, |ctx, v, _args| {
        ctx.st::<WpautopSuppression>().borrow_mut().suppressed = false;
        v
    });
    let wpautop = b.registry::<crate::hookpoints::BlockHookPoints>().wpautop.clone();
    if let (Some(priority), Some(wpautop)) = (b.hooks.has_filter("the_content", Some("wpautop")), wpautop) {
        let original = wpautop.clone();
        b.hooks.add_filter("the_content", "wpautop", priority, move |ctx, v, _args| {
            // Once `_restore_wpautop_hook()` re-added `wpautop`, it runs from the end of
            // its priority instead (the callback below).
            if ctx.st::<WpautopSuppression>().borrow().restored {
                return v;
            }
            if wpautop_suppressed_take(ctx) {
                return v;
            }
            Value::String(original(ctx, &rf_core::php::to_php_string(&v)))
        });
        b.hooks.add_filter("the_content", RESTORED_WPAUTOP_FILTER_ID, priority, move |ctx, v, _args| {
            if !ctx.st::<WpautopSuppression>().borrow().restored || wpautop_suppressed_take(ctx) {
                return v;
            }
            Value::String(wpautop(ctx, &rf_core::php::to_php_string(&v)))
        });
    }
}

/// Id of the `wpautop` callback at the end of its priority: where
/// `_restore_wpautop_hook()`'s `add_filter( 'the_content', 'wpautop', $priority )` puts it
/// (after `shortcode_unautop` etc.) for every `the_content` run that follows the first
/// block content of the request.
pub const RESTORED_WPAUTOP_FILTER_ID: &str = "wpautop (restored)";

/// `render_block( $parsed_block )` — renders a single top-level parsed block.
pub fn render_block(ctx: &Ctx, parsed_block: ParsedBlock) -> String {
    stacker::maybe_grow(crate::block::STACK_RED_ZONE, crate::block::STACK_SEGMENT, || render_block_impl(ctx, parsed_block))
}

fn render_block_impl(ctx: &Ctx, parsed_block: ParsedBlock) -> String {
    // `$parsed_block` as the PHP array for the filter arguments, built once and reused
    // while the block does not change (the `None` slot of `args` is `$parent_block`).
    let mut parsed_value: Option<Value> = None;
    if has_filter(ctx, "pre_render_block") {
        let args = [parsed_block.to_value(), Value::Null];
        let pre_render = apply_filters(ctx, "pre_render_block", Value::Null, &args);
        if !pre_render.is_null() {
            return rf_core::php::to_php_string(&pre_render);
        }
        let [pv, _] = args;
        parsed_value = Some(pv);
    }
    let mut parsed_block = parsed_block;
    let mut extra = Map::new();
    if has_filter(ctx, "render_block_data") {
        let args = [parsed_value.take().unwrap_or_else(|| parsed_block.to_value()), Value::Null];
        let v = apply_filters(ctx, "render_block_data", args[0].clone(), &args);
        if let Some((pb, x)) = ParsedBlock::from_value_with_extra(&v) {
            parsed_block = pb;
            extra = x;
        } else {
            let [pv, _] = args;
            parsed_value = Some(pv);
        }
    }
    let mut context = Map::new();
    let post = crate::hookpoints::current_post(ctx);
    if let Some(id) = post.get("ID") {
        context.insert("postId".into(), id.clone());
        // Also set postType; template parts and other blocks need both.
        context.insert("postType".into(), post.get("post_type").cloned().unwrap_or(Value::Null));
    }
    if has_filter(ctx, "render_block_context") {
        let args = [parsed_value.take().unwrap_or_else(|| parsed_block.to_value_with_extra(&extra)), Value::Null];
        let v = apply_filters(ctx, "render_block_context", Value::Object(context), &args);
        context = match v {
            Value::Object(m) => m,
            Value::Array(a) => a.into_iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
            _ => Map::new(),
        };
        let [pv, _] = args;
        parsed_value = Some(pv);
    }
    let mut block = Block::new(ctx, parsed_block, context);
    block.parsed_block_extra = extra;
    block.parsed_value_hint = parsed_value;
    block.render(ctx)
}

/// `do_blocks( $content )` — parses and renders all blocks in the content.
pub fn do_blocks(ctx: &Ctx, content: &str) -> String {
    let blocks = parse_blocks(content);
    let mut output = String::new();
    for block in blocks {
        output.push_str(&render_block(ctx, block));
    }
    // If there are blocks in this content, we shouldn't run wpautop() on it later.
    let priority = ctx.hooks.borrow().has_filter("the_content", Some("wpautop"));
    if priority.is_some() && doing_filter(ctx, Some("the_content")) && has_blocks(content) {
        let st = ctx.st::<WpautopSuppression>();
        let mut st = st.borrow_mut();
        st.suppressed = true;
        st.restored = true;
    }
    output
}

/// `excerpt_remove_blocks( $content )` — renders only the blocks allowed in excerpts.
pub fn excerpt_remove_blocks(ctx: &Ctx, content: &str) -> String {
    if !has_blocks(content) {
        return content.to_string();
    }
    let allowed_inner_blocks: Vec<Value> = vec![
        Value::Null,
        json!("core/freeform"),
        json!("core/heading"),
        json!("core/html"),
        json!("core/list"),
        json!("core/media-text"),
        json!("core/paragraph"),
        json!("core/preformatted"),
        json!("core/pullquote"),
        json!("core/quote"),
        json!("core/table"),
        json!("core/verse"),
    ];
    let mut allowed_wrapper_blocks = json!(["core/columns", "core/column", "core/group"]);
    allowed_wrapper_blocks = apply_filters(ctx, "excerpt_allowed_wrapper_blocks", allowed_wrapper_blocks, &[]);
    let wrappers: Vec<Value> = crate::php_json::php_values(&allowed_wrapper_blocks).into_iter().cloned().collect();
    let mut allowed_blocks: Vec<Value> = allowed_inner_blocks.clone();
    allowed_blocks.extend(wrappers.iter().cloned());
    let allowed_blocks_v = apply_filters(ctx, "excerpt_allowed_blocks", Value::Array(allowed_blocks), &[]);
    let allowed_blocks: Vec<Value> = crate::php_json::php_values(&allowed_blocks_v).into_iter().cloned().collect();

    let mut output = String::new();
    'blocks: for block in parse_blocks(content) {
        if is_hidden(&block) {
            continue;
        }
        let name = name_value(&block);
        if !allowed_blocks.contains(&name) {
            continue;
        }
        if !block.inner_blocks.is_empty() {
            if wrappers.contains(&name) {
                output.push_str(&excerpt_render_inner_blocks(ctx, &block, &allowed_blocks));
                continue;
            }
            // Skip the block if it has disallowed or nested inner blocks.
            for inner in &block.inner_blocks {
                if !allowed_inner_blocks.contains(&name_value(inner)) || !inner.inner_blocks.is_empty() {
                    continue 'blocks;
                }
            }
        }
        output.push_str(&render_block(ctx, block));
    }
    output
}

fn name_value(b: &ParsedBlock) -> Value {
    b.block_name.clone().map(Value::String).unwrap_or(Value::Null)
}

fn is_hidden(b: &ParsedBlock) -> bool {
    dig(&b.attrs, &["metadata", "blockVisibility"]) == Some(&Value::Bool(false))
}

/// `_excerpt_render_inner_blocks( $parsed_block, $allowed_blocks )`.
pub fn excerpt_render_inner_blocks(ctx: &Ctx, parsed_block: &ParsedBlock, allowed_blocks: &[Value]) -> String {
    let mut output = String::new();
    for inner_block in &parsed_block.inner_blocks {
        if is_hidden(inner_block) {
            continue;
        }
        if !allowed_blocks.contains(&name_value(inner_block)) {
            continue;
        }
        if inner_block.inner_blocks.is_empty() {
            output.push_str(&render_block(ctx, inner_block.clone()));
        } else {
            output.push_str(&excerpt_render_inner_blocks(ctx, inner_block, allowed_blocks));
        }
    }
    output
}

static RE_FOOTNOTES: Lazy<Regex> = Lazy::new(|| Regex::new(r#"<sup data-fn="[^"]+" class="[^"]+">[\t\n\x0B\x0C\r ]*<a href="[^"]+" id="[^"]+">[0-9]+</a>[\t\n\x0B\x0C\r ]*</sup>"#).expect("valid regex"));

/// `excerpt_remove_footnotes( $content )`.
pub fn excerpt_remove_footnotes(content: &str) -> String {
    if !content.contains("data-fn=") {
        return content.to_string();
    }
    RE_FOOTNOTES.replace_all(content, "").into_owned()
}
