//! `core/block` — synced patterns / reusable blocks (wp-includes/blocks/block.php).

use crate::util::*;
use rf_blocks::{Block, HookedBlocksCallback, ParsedBlock};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use std::collections::HashSet;

/// `static $seen_refs` of `render_block_core_block()` (per request), keyed like the PHP
/// array key (`(string)` of the ref).
#[derive(Default)]
struct SeenBlockRefs(HashSet<String>);

/// PHP array-key normalization of `$attributes['ref']`.
fn ref_key(v: &Value) -> String {
    match v {
        Value::Bool(b) => (*b as i64).to_string(),
        Value::Number(n) if n.is_f64() => (n.as_f64().unwrap_or(0.0) as i64).to_string(),
        other => to_php_string(other),
    }
}

/// `render_block_core_block( $attributes, $content, $block_instance )`.
///
/// The `content` / `overrides` back-compat rewrites of the PHP only touch the local
/// `$attributes` copy, which is not used afterwards, so they have no observable effect and
/// are omitted.
pub fn render_block_core_block(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    if empty(&attributes, "ref") {
        return String::new();
    }
    let ref_v = &attributes["ref"];
    let reusable_block = match get_post_php(ctx, ref_v) {
        Some(p) if p.post_type == "wp_block" => p,
        _ => return String::new(),
    };
    let key = ref_key(ref_v);
    let seen = ctx.st::<SeenBlockRefs>();
    if seen.borrow().0.contains(&key) {
        return if is_debug_display(ctx) { t(ctx, "[block rendering halted]") } else { String::new() };
    }
    if reusable_block.post_status != "publish" || !rf_blocks::php_json::php_empty_str(&reusable_block.post_password) {
        return String::new();
    }
    seen.borrow_mut().0.insert(key.clone());

    let content = rf_media::embed::run_shortcode(ctx, &reusable_block.post_content);
    let content = rf_media::embed::autoembed(ctx, &content);
    let content = rf_blocks::apply_block_hooks_to_content_from_post_object(ctx, &content, Some(&reusable_block.to_value()), HookedBlocksCallback::Insert, None);

    let mut instance = block.clone();
    let inner: Vec<ParsedBlock> = rf_blocks::parse_blocks(&content);
    let n = inner.len();
    instance.parsed_block.inner_blocks = inner;
    instance.parsed_block.inner_content = vec![None; n];
    instance.refresh_context_dependents(ctx);
    let out = instance.render_with(ctx, false);

    seen.borrow_mut().0.remove(&key);
    out
}
