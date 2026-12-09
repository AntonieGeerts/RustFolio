//! The Block Hooks API (wp-includes/blocks.php): `get_hooked_blocks()`,
//! `insert_hooked_blocks()`, `set_ignored_hooked_blocks_metadata()`, the block visitors
//! and `apply_block_hooks_to_content()` / `apply_block_hooks_to_content_from_post_object()`.
//!
//! The `$context` argument (a `WP_Post`, `WP_Block_Template` or navigation post in PHP)
//! is a [`Value`]; a post is recognised by its `ID` and `post_type` keys.

use crate::block_type::block_has_support;
use crate::parser::{parse_blocks, ParsedBlock};
use crate::php_json::{dig, ensure_object, php_empty, php_json_decode_assoc, php_json_encode_default, php_values};
use crate::registry::{get_all_block_types, get_block_type};
use crate::serialize::{
    extract_serialized_parent_block, get_comment_delimited_block_content, has_block, has_blocks, remove_serialized_parent_block, serialize_block, traverse_and_serialize_blocks, BlockVisitorFn,
    BlockVisitors,
};
use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, has_filter, remove_filter};
use rf_core::{Ctx, Value};
use serde_json::{json, Map};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// `get_hooked_blocks()` result: anchor block type → relative position → hooked block types.
pub type HookedBlocks = IndexMap<String, IndexMap<String, Vec<String>>>;

/// A custom block hooks callback: `( &$parsed_anchor_block, $relative_position,
/// $hooked_blocks, $context )` → markup.
pub type HookedBlocksCallbackFn = Arc<dyn Fn(&Ctx, &mut ParsedBlock, &str, &HookedBlocks, &Value) -> String + Send + Sync>;

/// The `$callback` argument of the block hooks functions.
#[derive(Clone)]
pub enum HookedBlocksCallback {
    /// `'insert_hooked_blocks'`
    Insert,
    /// `'set_ignored_hooked_blocks_metadata'`
    SetIgnored,
    /// `'insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata'`
    InsertAndSetIgnored,
    /// Any other callable.
    Custom(HookedBlocksCallbackFn),
}

impl HookedBlocksCallback {
    /// Calls the callback.
    pub fn call(&self, ctx: &Ctx, anchor: &mut ParsedBlock, relative_position: &str, hooked_blocks: &HookedBlocks, context: &Value) -> String {
        match self {
            Self::Insert => insert_hooked_blocks(ctx, anchor, relative_position, hooked_blocks, context),
            Self::SetIgnored => set_ignored_hooked_blocks_metadata(ctx, anchor, relative_position, hooked_blocks, context),
            Self::InsertAndSetIgnored => insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata(ctx, anchor, relative_position, hooked_blocks, context),
            Self::Custom(f) => f(ctx, anchor, relative_position, hooked_blocks, context),
        }
    }
}

/// `get_hooked_blocks()` — hooked block types indexed by anchor block type and position.
pub fn get_hooked_blocks(ctx: &Ctx) -> HookedBlocks {
    let mut hooked_blocks = HookedBlocks::new();
    for block_type in get_all_block_types(ctx) {
        for (anchor_block_type, relative_position) in &block_type.block_hooks {
            hooked_blocks.entry(anchor_block_type.clone()).or_default().entry(relative_position.clone()).or_default().push(block_type.name.clone());
        }
    }
    hooked_blocks
}

fn hooked_block_types_for(ctx: &Ctx, anchor: &ParsedBlock, relative_position: &str, hooked_blocks: &HookedBlocks, context: &Value) -> Vec<String> {
    let anchor_block_type = anchor.block_name.clone();
    let types: Vec<String> = anchor_block_type
        .as_deref()
        .and_then(|t| hooked_blocks.get(t))
        .and_then(|p| p.get(relative_position))
        .cloned()
        .unwrap_or_default();
    if !has_filter(ctx, "hooked_block_types") {
        return types;
    }
    let v = apply_filters(ctx, "hooked_block_types", json!(types), &[json!(relative_position), json!(anchor_block_type), context.clone()]);
    php_values(&v).into_iter().map(rf_core::php::to_php_string).collect()
}

fn filter_hooked_block(ctx: &Ctx, parsed_hooked_block: Value, hooked_block_type: &str, relative_position: &str, anchor: &ParsedBlock, context: &Value) -> Value {
    let mut v = parsed_hooked_block;
    let dynamic = format!("hooked_block_{hooked_block_type}");
    let has_generic = has_filter(ctx, "hooked_block");
    let has_dynamic = has_filter(ctx, &dynamic);
    if !has_generic && !has_dynamic {
        return v;
    }
    let args = [json!(hooked_block_type), json!(relative_position), anchor.to_value(), context.clone()];
    if has_generic {
        v = apply_filters(ctx, "hooked_block", v, &args);
    }
    if has_dynamic {
        v = apply_filters(ctx, &dynamic, v, &args);
    }
    v
}

fn ignored_hooked_blocks(anchor: &ParsedBlock) -> Option<&Value> {
    dig(&anchor.attrs, &["metadata", "ignoredHookedBlocks"]).filter(|v| !v.is_null())
}

/// `insert_hooked_blocks( &$parsed_anchor_block, $relative_position, $hooked_blocks,
/// $context )` — markup of the blocks hooked to the anchor at the given position.
pub fn insert_hooked_blocks(ctx: &Ctx, parsed_anchor_block: &mut ParsedBlock, relative_position: &str, hooked_blocks: &HookedBlocks, context: &Value) -> String {
    let hooked_block_types = hooked_block_types_for(ctx, parsed_anchor_block, relative_position, hooked_blocks, context);
    let mut markup = String::new();
    for hooked_block_type in hooked_block_types {
        let parsed_hooked_block = json!({
            "blockName": hooked_block_type,
            "attrs": [],
            "innerBlocks": [],
            "innerHTML": "",
            "innerContent": [],
        });
        let v = filter_hooked_block(ctx, parsed_hooked_block, &hooked_block_type, relative_position, parsed_anchor_block, context);
        if v.is_null() {
            continue;
        }
        let ignored = ignored_hooked_blocks(parsed_anchor_block)
            .is_some_and(|list| (list.is_array() || list.is_object()) && php_values(list).iter().any(|x| x.as_str() == Some(hooked_block_type.as_str())));
        if !ignored
            && let Some(pb) = ParsedBlock::from_value(&v) {
                markup.push_str(&serialize_block(&pb));
            }
    }
    markup
}

/// PHP `array_unique( array_merge( $a, $b ) )` on string lists: keeps the first
/// occurrence and its (renumbered) index, so the result may not be a list.
fn array_unique_merge(a: Vec<String>, b: Vec<String>) -> Value {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<(usize, String)> = Vec::new();
    for (i, s) in a.into_iter().chain(b).enumerate() {
        if seen.contains(&s) {
            continue;
        }
        seen.push(s.clone());
        out.push((i, s));
    }
    if out.iter().enumerate().all(|(i, (k, _))| i == *k) {
        Value::Array(out.into_iter().map(|(_, s)| Value::String(s)).collect())
    } else {
        Value::Object(out.into_iter().map(|(k, s)| (k.to_string(), Value::String(s))).collect())
    }
}

/// `set_ignored_hooked_blocks_metadata( &$parsed_anchor_block, $relative_position,
/// $hooked_blocks, $context )` — records the hooked block types in the anchor's
/// `metadata.ignoredHookedBlocks`. Returns an empty string.
pub fn set_ignored_hooked_blocks_metadata(ctx: &Ctx, parsed_anchor_block: &mut ParsedBlock, relative_position: &str, hooked_blocks: &HookedBlocks, context: &Value) -> String {
    let hooked_block_types = hooked_block_types_for(ctx, parsed_anchor_block, relative_position, hooked_blocks, context);
    if hooked_block_types.is_empty() {
        return String::new();
    }
    let mut kept = Vec::new();
    for hooked_block_type in hooked_block_types {
        let parsed_hooked_block = json!({
            "blockName": hooked_block_type,
            "attrs": [],
            "innerBlocks": [],
            "innerContent": [],
        });
        let v = filter_hooked_block(ctx, parsed_hooked_block, &hooked_block_type, relative_position, parsed_anchor_block, context);
        if !v.is_null() {
            kept.push(hooked_block_type);
        }
    }
    let previously: Vec<String> = ignored_hooked_blocks(parsed_anchor_block).map(|v| php_values(v).into_iter().map(rf_core::php::to_php_string).collect()).unwrap_or_default();
    let merged = array_unique_merge(previously, kept);
    let attrs = &mut parsed_anchor_block.attrs;
    let metadata = ensure_object(attrs).entry("metadata").or_insert_with(|| Value::Object(Map::new()));
    ensure_object(metadata).insert("ignoredHookedBlocks".into(), merged);
    String::new()
}

/// `insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata()`.
pub fn insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata(ctx: &Ctx, parsed_anchor_block: &mut ParsedBlock, relative_position: &str, hooked_blocks: &HookedBlocks, context: &Value) -> String {
    let mut markup = insert_hooked_blocks(ctx, parsed_anchor_block, relative_position, hooked_blocks, context);
    markup.push_str(&set_ignored_hooked_blocks_metadata(ctx, parsed_anchor_block, relative_position, hooked_blocks, context));
    markup
}

/// `_inject_theme_attribute_in_template_part_block( &$block )`.
pub fn inject_theme_attribute_in_template_part_block(ctx: &Ctx, block: &mut ParsedBlock) {
    if block.block_name.as_deref() == Some("core/template-part") && block.attr("theme").is_none_or(Value::is_null) {
        let stylesheet = crate::hookpoints::get_stylesheet(ctx);
        ensure_object(&mut block.attrs).insert("theme".into(), Value::String(stylesheet));
    }
}

/// `make_before_block_visitor( $hooked_blocks, $context, $callback )`.
pub fn make_before_block_visitor<'a>(ctx: &'a Ctx, hooked_blocks: HookedBlocks, context: Value, callback: HookedBlocksCallback) -> BlockVisitorFn<'a> {
    Box::new(move |block: &mut ParsedBlock, parent_block: Option<&mut ParsedBlock>, prev: Option<&ParsedBlock>| {
        inject_theme_attribute_in_template_part_block(ctx, block);
        let mut markup = String::new();
        if let Some(parent) = parent_block
            && prev.is_none() {
                // Candidate for first-child insertion.
                markup.push_str(&callback.call(ctx, parent, "first_child", &hooked_blocks, &context));
            }
        markup.push_str(&callback.call(ctx, block, "before", &hooked_blocks, &context));
        markup
    })
}

/// `make_after_block_visitor( $hooked_blocks, $context, $callback )`.
pub fn make_after_block_visitor<'a>(ctx: &'a Ctx, hooked_blocks: HookedBlocks, context: Value, callback: HookedBlocksCallback) -> BlockVisitorFn<'a> {
    Box::new(move |block: &mut ParsedBlock, parent_block: Option<&mut ParsedBlock>, next: Option<&ParsedBlock>| {
        let mut markup = callback.call(ctx, block, "after", &hooked_blocks, &context);
        if let Some(parent) = parent_block
            && next.is_none() {
                // Candidate for last-child insertion.
                markup.push_str(&callback.call(ctx, parent, "last_child", &hooked_blocks, &context));
            }
        markup
    })
}

static FILTER_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_filter_id(prefix: &str) -> String {
    format!("rf_blocks::{prefix}#{}", FILTER_SEQ.fetch_add(1, Ordering::Relaxed))
}

fn allows_multiple(ctx: &Ctx, hooked_block_type: &str) -> bool {
    let def = get_block_type(ctx, hooked_block_type);
    block_has_support(def.as_deref(), &["multiple"], Value::Bool(true))
}

/// `apply_block_hooks_to_content( $content, $context, $callback )` — runs the Block
/// Hooks algorithm on serialized content. A `None`/null context defaults to the current
/// post ([`crate::BlockHookPoints::current_post`]).
pub fn apply_block_hooks_to_content(ctx: &Ctx, content: &str, context: Option<&Value>, callback: HookedBlocksCallback) -> String {
    let context = match context {
        Some(v) if !v.is_null() => v.clone(),
        _ => crate::hookpoints::current_post(ctx),
    };
    let mut hooked_blocks = get_hooked_blocks(ctx);

    let use_visitors = !hooked_blocks.is_empty() || has_filter(ctx, "hooked_block_types");

    // Remove single-instance hooked blocks that are already present in the content.
    let mut block_allows_multiple_instances: HashMap<String, bool> = HashMap::new();
    for positions in hooked_blocks.values_mut() {
        for types in positions.values_mut() {
            types.retain(|t| {
                let allows = allows_multiple(ctx, t);
                block_allows_multiple_instances.insert(t.clone(), allows);
                allows || !has_block(t, content)
            });
        }
        positions.retain(|_, t| !t.is_empty());
    }
    hooked_blocks.retain(|_, p| !p.is_empty());

    let mut visitors = if use_visitors {
        BlockVisitors {
            pre: Some(make_before_block_visitor(ctx, hooked_blocks.clone(), context.clone(), callback.clone())),
            post: Some(make_after_block_visitor(ctx, hooked_blocks.clone(), context.clone(), callback.clone())),
        }
    } else {
        BlockVisitors {
            pre: Some(Box::new(move |block: &mut ParsedBlock, _parent: Option<&mut ParsedBlock>, _prev: Option<&ParsedBlock>| {
                inject_theme_attribute_in_template_part_block(ctx, block);
                String::new()
            })),
            post: None,
        }
    };

    // Suppress single-instance blocks that would be inserted more than once.
    let state = Arc::new(Mutex::new((block_allows_multiple_instances, Vec::<String>::new())));
    let content_owned = content.to_string();
    let filter_id = unique_filter_id("suppress_single_instance_blocks");
    add_filter(ctx, "hooked_block_types", &filter_id, i32::MAX, move |ctx, v, _args| {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for t in php_values(&v) {
            let t_s = rf_core::php::to_php_string(t);
            let allows = match st.0.get(&t_s) {
                Some(a) => *a,
                None => {
                    let a = allows_multiple(ctx, &t_s);
                    st.0.insert(t_s.clone(), a);
                    a
                }
            };
            if allows {
                out.push(t.clone());
                continue;
            }
            if st.1.contains(&t_s) || has_block(&t_s, &content_owned) {
                continue;
            }
            st.1.push(t_s);
            out.push(t.clone());
        }
        Value::Array(out)
    });
    let result = traverse_and_serialize_blocks(&parse_blocks(content), &mut visitors);
    remove_filter(ctx, "hooked_block_types", &filter_id, Some(i32::MAX));
    result
}

fn is_post(v: &Value) -> bool {
    v.get("ID").is_some() && v.get("post_type").is_some()
}

fn wrapper_block_type(post_type: &str) -> &'static str {
    match post_type {
        "wp_navigation" => "core/navigation",
        "wp_block" => "core/block",
        _ => "core/post-content",
    }
}

fn ignored_hooked_blocks_meta(ctx: &Ctx, post_id: i64) -> String {
    match crate::hookpoints::hook_points(ctx).and_then(|h| h.get_post_meta.as_ref()) {
        Some(f) => f(ctx, post_id, "_wp_ignored_hooked_blocks"),
        None => String::new(),
    }
}

/// `apply_block_hooks_to_content_from_post_object( $content, $post, $callback,
/// &$ignored_hooked_blocks_at_root )`.
pub fn apply_block_hooks_to_content_from_post_object(ctx: &Ctx, content: &str, post: Option<&Value>, callback: HookedBlocksCallback, ignored_hooked_blocks_at_root: Option<&mut Value>) -> String {
    let post = match post {
        Some(v) if !v.is_null() => v.clone(),
        _ => crate::hookpoints::current_post(ctx),
    };
    if !is_post(&post) {
        return apply_block_hooks_to_content(ctx, content, Some(&post), callback);
    }

    let mut content = content.to_string();
    let mut original_content = None;
    let mut content_wrapped_in_classic_block = String::new();
    if !has_blocks(&content) {
        original_content = Some(content.clone());
        content_wrapped_in_classic_block = get_comment_delimited_block_content(Some("core/freeform"), &json!([]), &content);
        content = content_wrapped_in_classic_block.clone();
    }

    let mut attributes = Map::new();
    let post_id = rf_core::php::value_intval(&post["ID"]);
    let ignored = ignored_hooked_blocks_meta(ctx, post_id);
    if !crate::php_json::php_empty_str(&ignored) {
        let decoded = php_json_decode_assoc(&ignored).unwrap_or(Value::Null);
        attributes.insert("metadata".into(), json!({"ignoredHookedBlocks": decoded}));
    }

    let wrapper = wrapper_block_type(post["post_type"].as_str().unwrap_or(""));
    content = get_comment_delimited_block_content(Some(wrapper), &Value::Object(attributes), &content);

    let filter_id = unique_filter_id("suppress_blocks_from_insertion_before_and_after_wrapper_block");
    add_filter(ctx, "hooked_block_types", &filter_id, i32::MAX, move |_ctx, v, args| {
        let relative_position = args.first().and_then(Value::as_str).unwrap_or("");
        let anchor = args.get(1).and_then(Value::as_str);
        if anchor == Some(wrapper) && matches!(relative_position, "before" | "after") {
            return json!([]);
        }
        v
    });
    content = apply_block_hooks_to_content(ctx, &content, Some(&post), callback);
    remove_filter(ctx, "hooked_block_types", &filter_id, Some(i32::MAX));

    if let Some(at_root) = ignored_hooked_blocks_at_root {
        let wrapper_markup = extract_serialized_parent_block(&content);
        if let Some(wrapper_block) = parse_blocks(&wrapper_markup).into_iter().next()
            && let Some(v) = dig(&wrapper_block.attrs, &["metadata", "ignoredHookedBlocks"]).filter(|v| !php_empty(v)) {
                *at_root = v.clone();
            }
    }

    content = remove_serialized_parent_block(&content);
    if let Some(original) = original_content
        && !content_wrapped_in_classic_block.is_empty() {
            content = content.replace(&content_wrapped_in_classic_block, &original);
        }
    content
}

/// `update_ignored_hooked_blocks_postmeta( $post )` — given a post being saved (with
/// `ID`, `post_content`, `post_type`), records ignored hooked blocks into
/// `meta_input._wp_ignored_hooked_blocks` and strips the temporary wrapper. Existing meta
/// and the stored post are read through the hook points.
pub fn update_ignored_hooked_blocks_postmeta(ctx: &Ctx, mut post: Value) -> Value {
    if post.get("ID").is_none_or(php_empty) || post.get("post_content").is_none_or(Value::is_null) || post.get("post_type").is_none_or(Value::is_null) {
        return post;
    }
    let post_id = rf_core::php::value_intval(&post["ID"]);
    let mut attributes = Map::new();
    let existing_meta = ignored_hooked_blocks_meta(ctx, post_id);
    if !crate::php_json::php_empty_str(&existing_meta) {
        let decoded = php_json_decode_assoc(&existing_meta).unwrap_or(Value::Null);
        attributes.insert("metadata".into(), json!({"ignoredHookedBlocks": decoded}));
    }
    let wrapper = wrapper_block_type(post["post_type"].as_str().unwrap_or(""));
    let markup = get_comment_delimited_block_content(Some(wrapper), &Value::Object(attributes), &rf_core::php::to_php_string(&post["post_content"]));

    // Merge the stored post with the updated one for context.
    let mut context = match crate::hookpoints::hook_points(ctx).and_then(|h| h.get_post.as_ref()) {
        Some(f) => f(ctx, post_id),
        None => Value::Null,
    };
    if !context.is_object() {
        context = Value::Object(Map::new());
    }
    if let (Some(c), Some(p)) = (context.as_object_mut(), post.as_object()) {
        for (k, v) in p {
            c.insert(k.clone(), v.clone());
        }
    }
    let serialized_block = apply_block_hooks_to_content(ctx, &markup, Some(&context), HookedBlocksCallback::SetIgnored);
    let root_block = parse_blocks(&serialized_block).into_iter().next().unwrap_or_default();
    let ignored = dig(&root_block.attrs, &["metadata", "ignoredHookedBlocks"]).cloned().unwrap_or(Value::Null);
    if !php_empty(&ignored) {
        let mut final_value = ignored;
        if !crate::php_json::php_empty_str(&existing_meta) {
            let existing = php_json_decode_assoc(&existing_meta).unwrap_or(Value::Null);
            let to_strings = |v: &Value| php_values(v).into_iter().map(rf_core::php::to_php_string).collect::<Vec<_>>();
            final_value = array_unique_merge(to_strings(&final_value), to_strings(&existing));
        }
        let encoded = php_json_encode_default(&final_value);
        let obj = ensure_object(&mut post);
        let meta_input = obj.entry("meta_input").or_insert_with(|| Value::Object(Map::new()));
        ensure_object(meta_input).insert("_wp_ignored_hooked_blocks".into(), Value::String(encoded));
    }
    ensure_object(&mut post).insert("post_content".into(), Value::String(remove_serialized_parent_block(&serialized_block)));
    post
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_merge_keeps_keys() {
        assert_eq!(array_unique_merge(vec!["a".into()], vec!["b".into()]), json!(["a", "b"]));
        assert_eq!(array_unique_merge(vec!["a".into()], vec!["a".into(), "b".into()]), json!({"0": "a", "2": "b"}));
    }
}
