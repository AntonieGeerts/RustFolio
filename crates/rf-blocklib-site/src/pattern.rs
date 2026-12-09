//! `core/pattern` (wp-includes/blocks/pattern.php).

use crate::util::*;
use rf_blocks::Block;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value};
use std::collections::HashSet;

/// `static $seen_refs` of `render_block_core_pattern()` (per request).
#[derive(Default)]
struct SeenPatternRefs(HashSet<String>);

/// `render_block_core_pattern( $attributes )`.
pub fn render_block_core_pattern(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    if empty(&attributes, "slug") {
        return String::new();
    }
    let slug = to_php_string(&attributes["slug"]);
    if !rf_blocks::patterns::is_block_pattern_registered(ctx, &slug) {
        return String::new();
    }
    let seen = ctx.st::<SeenPatternRefs>();
    if seen.borrow().0.contains(&slug) {
        return if is_debug_display(ctx) {
            rf_core::util::sprintf(&t(ctx, "[block rendering halted for pattern \"%s\"]"), &[&slug])
        } else {
            String::new()
        };
    }
    let pattern = rf_blocks::patterns::get_registered_block_pattern(ctx, &slug).unwrap_or_default();
    let content = pattern.get("content").map(to_php_string).unwrap_or_default();

    seen.borrow_mut().0.insert(slug.clone());
    let content = rf_blocks::do_blocks(ctx, &content);
    let content = rf_media::embed::autoembed(ctx, &content);
    seen.borrow_mut().0.remove(&slug);
    content
}
