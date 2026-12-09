//! `WP_Block` and `WP_Block_List` (wp-includes/class-wp-block.php,
//! class-wp-block-list.php): a parsed block instance bound to its block type and
//! context, and its rendering.
//!
//! Filters receive the block instance (`$this` / `$parent_block` in PHP) as the value
//! returned by [`Block::to_value`].

use crate::assets::{
    dequeue_block_script, dequeue_block_script_module, dequeue_block_style, enqueue_block_script, enqueue_block_script_module, enqueue_block_style, BlockAssetsUsed,
};
use crate::bindings::{get_block_bindings_source, get_block_bindings_supported_attributes};
use crate::block_type::BlockType;
use crate::parser::ParsedBlock;
use crate::php_json::{dig, php_empty, php_empty_str, php_identical, php_identical_maps};
use crate::registry::get_block_type;
use crate::supports::BlockSupportsState;
use rf_core::hooks::{apply_filters, apply_filters_bool, did_action, has_filter};
use rf_core::{Ctx, Value};
use serde_json::{json, Map};
use std::cell::RefCell;
use std::sync::Arc;

/// `WP_Block_List` — lazily instantiated list of inner blocks sharing an available
/// context.
#[derive(Clone, Default)]
pub struct BlockList {
    blocks: Vec<ParsedBlock>,
    instances: Vec<Option<Block>>,
    available_context: Map<String, Value>,
}

impl BlockList {
    /// `new WP_Block_List( $blocks, $available_context )`.
    pub fn new(blocks: Vec<ParsedBlock>, available_context: Map<String, Value>) -> Self {
        let n = blocks.len();
        Self { blocks, instances: (0..n).map(|_| None).collect(), available_context }
    }

    /// `count()`.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether the list is empty.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// The parsed blocks backing the list.
    pub fn parsed_blocks(&self) -> &[ParsedBlock] {
        &self.blocks
    }

    /// `offsetGet( $offset )` — instantiates the block on first access.
    pub fn get(&mut self, ctx: &Ctx, index: usize) -> Option<&mut Block> {
        if index >= self.blocks.len() {
            return None;
        }
        if self.instances[index].is_none() {
            self.instances[index] = Some(Block::new(ctx, self.blocks[index].clone(), self.available_context.clone()));
        }
        self.instances[index].as_mut()
    }

    fn take(&mut self, ctx: &Ctx, index: usize) -> Option<Block> {
        self.get(ctx, index)?;
        self.instances[index].take()
    }

    fn put(&mut self, index: usize, block: Block) {
        self.instances[index] = Some(block);
    }
}

/// Nested [`Block::render_with`] calls allowed before blocks are output as their raw
/// `innerHTML`: twice the parser's [`crate::MAX_BLOCK_DEPTH`], so content at the parser cap
/// still renders inside templates, template parts and patterns.
pub const MAX_RENDER_DEPTH: usize = 2 * crate::parser::MAX_BLOCK_DEPTH;

/// Free stack below which a nested render continues on a new stack segment. Large enough
/// for the non-render recursion of one level (converting / comparing / dropping a parsed
/// block tree up to the parser's nesting cap).
pub(crate) const STACK_RED_ZONE: usize = 1024 * 1024;
/// Size of each stack segment allocated by [`stacker::maybe_grow`].
pub(crate) const STACK_SEGMENT: usize = 8 * 1024 * 1024;

/// Per-request render bookkeeping (the `static $root_interactive_block` of
/// `WP_Block::render()`), tracked as a render depth.
#[derive(Debug, Clone, Default)]
pub struct BlockRenderState {
    depth: usize,
    root_interactive_depth: Option<usize>,
}

/// `WP_Block` — a parsed block instance.
#[derive(Clone)]
pub struct Block {
    /// `$parsed_block`
    pub parsed_block: ParsedBlock,
    /// Keys of `$parsed_block` beyond the five parser keys, in order — e.g. `parentLayout`
    /// added by a `render_block_data` filter. Included in [`Block::parsed_block_value`].
    pub parsed_block_extra: Map<String, Value>,
    /// `$name`
    pub name: Option<String>,
    /// `$block_type`
    pub block_type: Option<Arc<BlockType>>,
    /// `$context` — values provided to the block (filtered by its `uses_context`).
    pub context: Map<String, Value>,
    /// `$available_context` — all values available from ancestors.
    pub available_context: Map<String, Value>,
    /// `$inner_blocks`
    pub inner_blocks: BlockList,
    /// `$inner_html`
    pub inner_html: String,
    /// `$inner_content`
    pub inner_content: Vec<Option<String>>,
    attributes: RefCell<Option<Map<String, Value>>>,
    /// [`Block::parsed_block_value`] already built by the parent's `render_block_data` /
    /// `render_block_context` step, handed to the next [`Block::render_with`] so the
    /// `render_block` filters do not rebuild it (`$parsed_block` does not change between).
    pub(crate) parsed_value_hint: Option<Value>,
}

impl std::fmt::Debug for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Block").field("name", &self.name).field("parsed_block", &self.parsed_block).field("context", &self.context).finish()
    }
}

/// Converts an attribute-ish value to a map (lists become index-keyed maps).
fn value_to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    }
}

impl Block {
    /// `new WP_Block( $block, $available_context )`.
    pub fn new(ctx: &Ctx, block: ParsedBlock, available_context: Map<String, Value>) -> Self {
        let name = block.block_name.clone();
        let block_type = name.as_deref().and_then(|n| get_block_type(ctx, n));
        let mut b = Block {
            parsed_block: block,
            parsed_block_extra: Map::new(),
            name,
            block_type,
            context: Map::new(),
            available_context,
            inner_blocks: BlockList::default(),
            inner_html: String::new(),
            inner_content: Vec::new(),
            attributes: RefCell::new(None),
            parsed_value_hint: None,
        };
        b.refresh_context_dependents(ctx);
        b
    }

    /// `WP_Block::refresh_context_dependents()`.
    pub fn refresh_context_dependents(&mut self, ctx: &Ctx) {
        // Merge the parent context with the block's own context.
        for (k, v) in &self.context {
            self.available_context.insert(k.clone(), v.clone());
        }
        if let Some(bt) = &self.block_type {
            let uses_context = bt.get_uses_context(ctx);
            for context_name in uses_context {
                if let Some(v) = self.available_context.get(&context_name) {
                    self.context.insert(context_name, v.clone());
                }
            }
        }
        self.refresh_parsed_block_dependents();
    }

    /// `WP_Block::refresh_parsed_block_dependents()`.
    pub fn refresh_parsed_block_dependents(&mut self) {
        if !self.parsed_block.inner_blocks.is_empty() {
            let mut child_context = self.available_context.clone();
            if let Some(provides) = self.block_type.as_ref().and_then(|bt| bt.provides_context.clone()).filter(|p| !p.is_empty()) {
                let attributes = self.attributes();
                for (context_name, attribute_name) in provides {
                    let key = rf_core::php::to_php_string(&attribute_name);
                    if let Some(v) = attributes.get(&key) {
                        child_context.insert(context_name, v.clone());
                    }
                }
            }
            self.inner_blocks = BlockList::new(self.parsed_block.inner_blocks.clone(), child_context);
        }
        if !php_empty_str(&self.parsed_block.inner_html) {
            self.inner_html = self.parsed_block.inner_html.clone();
        }
        if !self.parsed_block.inner_content.is_empty() {
            self.inner_content = self.parsed_block.inner_content.clone();
        }
    }

    fn compute_attributes(&self) -> Map<String, Value> {
        let raw = match &self.parsed_block.attrs {
            Value::Null => Value::Object(Map::new()),
            other => other.clone(),
        };
        match &self.block_type {
            Some(bt) => bt.prepare_attributes_for_render(&raw),
            None => value_to_map(&raw),
        }
    }

    /// `$block->attributes` — the block attributes prepared for render (computed lazily
    /// on first access, then cached like the PHP magic getter).
    pub fn attributes(&self) -> Map<String, Value> {
        if let Some(a) = self.attributes.borrow().as_ref() {
            return a.clone();
        }
        let a = self.compute_attributes();
        *self.attributes.borrow_mut() = Some(a.clone());
        a
    }

    /// Assigns `$block->attributes`.
    pub fn set_attributes(&mut self, attributes: Map<String, Value>) {
        *self.attributes.borrow_mut() = Some(attributes);
    }

    /// `$this->parsed_block` as the PHP array, including [`Block::parsed_block_extra`].
    pub fn parsed_block_value(&self) -> Value {
        self.parsed_block.to_value_with_extra(&self.parsed_block_extra)
    }

    /// The block as a value for filters: `{name, parsed_block, context,
    /// available_context, attributes, inner_html, inner_content}`. Does not populate the
    /// lazy attribute cache.
    pub fn to_value(&self) -> Value {
        let attributes = match self.attributes.borrow().as_ref() {
            Some(a) => a.clone(),
            None => self.compute_attributes(),
        };
        json!({
            "name": self.name,
            "parsed_block": self.parsed_block_value(),
            "context": crate::php_json::php_shape(&Value::Object(self.context.clone())),
            "available_context": crate::php_json::php_shape(&Value::Object(self.available_context.clone())),
            "attributes": crate::php_json::php_shape(&Value::Object(attributes)),
            "inner_html": self.inner_html,
            "inner_content": self.inner_content,
        })
    }

    /// `WP_Block::process_block_bindings()` — values of bound attributes from their
    /// block bindings sources.
    pub fn process_block_bindings(&mut self, ctx: &Ctx) -> Map<String, Value> {
        let mut computed_attributes = Map::new();
        let supported_block_attributes = get_block_bindings_supported_attributes(ctx, self.name.as_deref());
        let bindings_v = dig(&self.parsed_block.attrs, &["metadata", "bindings"]).cloned().unwrap_or(Value::Null);
        if supported_block_attributes.is_empty() || php_empty(&bindings_v) || !(bindings_v.is_object() || bindings_v.is_array()) {
            return computed_attributes;
        }
        let mut bindings: Map<String, Value> = match &bindings_v {
            Value::Object(m) => m.clone(),
            // A list has integer keys, which never match an attribute name.
            _ => Map::new(),
        };
        let default_source = bindings.get("__default").and_then(|d| d.get("source")).filter(|s| !s.is_null());
        if default_source.and_then(Value::as_str) == Some("core/pattern-overrides") || default_source.is_some_and(|s| rf_core::php::to_php_string(s) == "core/pattern-overrides") {
            let mut updated = Map::new();
            for attribute_name in &supported_block_attributes {
                let v = bindings.get(attribute_name).filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!({"source": "core/pattern-overrides"}));
                updated.insert(attribute_name.clone(), v);
            }
            bindings = updated;
            let mut metadata = value_to_map(dig(&self.parsed_block.attrs, &["metadata"]).unwrap_or(&Value::Null));
            metadata.insert("bindings".into(), Value::Object(bindings.clone()));
            computed_attributes.insert("metadata".into(), Value::Object(metadata));
        }
        for (attribute_name, block_binding) in &bindings {
            if !supported_block_attributes.iter().any(|a| a == attribute_name) {
                continue;
            }
            let Some(source_name) = block_binding.get("source").and_then(Value::as_str) else { continue };
            let Some(source) = get_block_bindings_source(ctx, source_name) else { continue };
            if let Some(uses) = source.uses_context.as_ref().filter(|u| !u.is_empty()) {
                for context_name in uses {
                    if let Some(v) = self.available_context.get(context_name) {
                        self.context.insert(context_name.clone(), v.clone());
                    }
                }
            }
            let args = block_binding.get("args").filter(|a| !php_empty(a) && (a.is_object() || a.is_array())).map(value_to_map).unwrap_or_default();
            if let Some(v) = source.get_value(ctx, &args, self, attribute_name)
                && !v.is_null() {
                    computed_attributes.insert(attribute_name.clone(), v);
                }
        }
        computed_attributes
    }

    /// `WP_Block::replace_html()` — updates the block markup with a bound attribute value.
    pub fn replace_html(&self, ctx: &Ctx, block_content: &str, attribute_name: &str, source_value: &Value, inner_block_offsets: &[usize]) -> String {
        let Some(bt) = &self.block_type else { return block_content.to_string() };
        let Some(schema) = bt.attributes.get(attribute_name) else { return block_content.to_string() };
        let Some(source) = schema.get("source").filter(|s| !s.is_null()) else { return block_content.to_string() };
        if let Some(f) = crate::hookpoints::hook_points(ctx).and_then(|h| h.bindings_replace_html.as_ref()) {
            return f(ctx, block_content, schema, source_value, inner_block_offsets);
        }
        let selector = schema.get("selector").map(rf_core::php::to_php_string).unwrap_or_default();
        match source.as_str().unwrap_or("") {
            "html" | "rich-text" => crate::html::replace_rich_text(ctx, block_content, &selector, source_value, inner_block_offsets),
            "attribute" => {
                let attribute = schema.get("attribute").map(rf_core::php::to_php_string).unwrap_or_default();
                crate::html::set_attribute_on_first(ctx, block_content, &selector, &attribute, source_value)
            }
            _ => block_content.to_string(),
        }
    }

    /// `WP_Block::render()` with the default options (`dynamic => true`).
    pub fn render(&mut self, ctx: &Ctx) -> String {
        self.render_with(ctx, true)
    }

    /// `WP_Block::render( array( 'dynamic' => $dynamic ) )`.
    ///
    /// Rendering recurses once per nesting level (inner blocks, and render callbacks that
    /// render more blocks: patterns, template parts, post content). The stack grows on
    /// demand ([`stacker`]), and nested renders deeper than [`MAX_RENDER_DEPTH`] output the
    /// block's raw `innerHTML` instead of rendering it (audit 03 S-02).
    pub fn render_with(&mut self, ctx: &Ctx, dynamic: bool) -> String {
        if ctx.st::<BlockRenderState>().borrow().depth >= MAX_RENDER_DEPTH {
            self.parsed_value_hint = None;
            return self.inner_html.clone();
        }
        stacker::maybe_grow(STACK_RED_ZONE, STACK_SEGMENT, || self.render_with_impl(ctx, dynamic))
    }

    fn render_with_impl(&mut self, ctx: &Ctx, dynamic: bool) -> String {
        let parsed_value_hint = self.parsed_value_hint.take();
        let before_wp_enqueue_scripts_count = did_action(ctx, "wp_enqueue_scripts");
        let before_queues = ctx.st::<BlockAssetsUsed>().borrow().clone();

        // Interactivity API: remember the root interactive block.
        let depth = {
            let st = ctx.st::<BlockRenderState>();
            let mut st = st.borrow_mut();
            st.depth += 1;
            st.depth
        };
        let interactivity_process_directives_enabled = apply_filters_bool(ctx, "interactivity_process_directives", true, &[]);
        if interactivity_process_directives_enabled && ctx.st::<BlockRenderState>().borrow().root_interactive_depth.is_none() {
            let interactive = self.block_type.as_ref().and_then(|bt| bt.supports.as_ref()).and_then(|s| s.get("interactivity")).is_some_and(|i| {
                *i == Value::Bool(true) || i.get("interactive").is_some_and(|x| !php_empty(x))
            });
            if interactive {
                ctx.st::<BlockRenderState>().borrow_mut().root_interactive_depth = Some(depth);
            }
        }

        // Process the block bindings and get attributes updated with the values from the sources.
        let computed_attributes = self.process_block_bindings(ctx);
        if !computed_attributes.is_empty() {
            let mut attrs = self.attributes();
            for (k, v) in &computed_attributes {
                attrs.insert(k.clone(), v.clone());
            }
            self.set_attributes(attrs);
        }

        let is_dynamic = dynamic && self.name.is_some() && self.block_type.as_ref().is_some_and(|bt| bt.is_dynamic());
        let mut block_content = String::new();
        let mut inner_block_offsets: Vec<usize> = Vec::new();
        let collect_offsets = !computed_attributes.is_empty();

        let skip_inner = self.block_type.as_ref().is_some_and(|bt| bt.skip_inner_blocks());
        if !dynamic || !skip_inner {
            let mut index = 0usize;
            // `$this` as the `$parent_block` argument of the inner blocks' filters: built
            // once for all inner blocks (it does not change while they render).
            let mut parent_value: Option<Value> = None;
            let chunks = self.inner_content.clone();
            for chunk in chunks {
                match chunk {
                    Some(s) => block_content.push_str(&s),
                    None => {
                        if collect_offsets {
                            inner_block_offsets.push(block_content.len());
                        }
                        let Some(mut inner_block) = self.inner_blocks.take(ctx, index) else {
                            index += 1;
                            continue;
                        };
                        block_content.push_str(&self.render_inner_block(ctx, &mut inner_block, &mut parent_value));
                        self.inner_blocks.put(index, inner_block);
                        index += 1;
                    }
                }
            }
        }

        if !computed_attributes.is_empty() && !block_content.is_empty() {
            for (attribute_name, source_value) in &computed_attributes {
                let updated = self.replace_html(ctx, &block_content, attribute_name, source_value, &inner_block_offsets);
                if updated != block_content {
                    inner_block_offsets.clear();
                }
                block_content = updated;
            }
        }

        if is_dynamic {
            let bt = self.block_type.clone().expect("dynamic block has a type");
            let parent = {
                let st = ctx.st::<BlockSupportsState>();
                let mut st = st.borrow_mut();
                let prev_extra = std::mem::replace(&mut st.block_to_render_extra, self.parsed_block_extra.clone());
                (st.block_to_render.replace(self.parsed_block.clone()), prev_extra)
            };
            let attributes = Value::Object(self.attributes());
            if let Some(cb) = &bt.render_callback {
                block_content = crate::hookpoints::preserving_global_post(ctx, || cb(ctx, &attributes, &block_content, self));
            }
            {
                let st = ctx.st::<BlockSupportsState>();
                let mut st = st.borrow_mut();
                st.block_to_render = parent.0;
                st.block_to_render_extra = parent.1;
            }
        }

        if let Some(bt) = self.block_type.clone() {
            for h in &bt.script_handles {
                enqueue_block_script(ctx, h);
            }
            for h in &bt.view_script_handles {
                enqueue_block_script(ctx, h);
            }
            for id in &bt.view_script_module_ids {
                enqueue_block_script_module(ctx, id);
            }
            for h in bt.effective_style_handles(ctx) {
                enqueue_block_style(ctx, &h);
            }
            for h in &bt.view_style_handles {
                enqueue_block_style(ctx, h);
            }
        }

        let dynamic_tag = format!("render_block_{}", self.name.as_deref().unwrap_or(""));
        let has_render_block = has_filter(ctx, "render_block");
        let has_dynamic = has_filter(ctx, &dynamic_tag);
        if has_render_block || has_dynamic {
            // `$instance` for typed consumers (see [`rendering_block`]).
            ctx.st::<RenderingBlockStack>().borrow_mut().0.push(RenderingBlock { name: self.name.clone(), block_type: self.block_type.clone() });
            // `$parsed_block` and `$instance`, built once and shared by both filters.
            let parsed = parsed_value_hint.unwrap_or_else(|| self.parsed_block_value());
            let args = [parsed, self.to_value()];
            if has_render_block {
                let v = apply_filters(ctx, "render_block", Value::String(block_content), &args);
                block_content = into_php_string(v);
            }
            if has_dynamic {
                let v = apply_filters(ctx, &dynamic_tag, Value::String(block_content), &args);
                block_content = into_php_string(v);
            }
            ctx.st::<RenderingBlockStack>().borrow_mut().0.pop();
        }

        let is_root = ctx.st::<BlockRenderState>().borrow().root_interactive_depth == Some(depth);
        if is_root {
            block_content = match crate::hookpoints::hook_points(ctx).and_then(|h| h.interactivity_process_directives.as_ref()) {
                Some(f) => f(ctx, &block_content),
                None => block_content,
            };
            ctx.st::<BlockRenderState>().borrow_mut().root_interactive_depth = None;
        }
        ctx.st::<BlockRenderState>().borrow_mut().depth -= 1;

        // Dequeue the assets enqueued by an empty block.
        let after_queues = ctx.st::<BlockAssetsUsed>().borrow().clone();
        let just_did_wp_enqueue_scripts = did_action(ctx, "wp_enqueue_scripts") != before_wp_enqueue_scripts_count;
        let has_new_styles = before_queues.styles != after_queues.styles;
        let has_new_scripts = before_queues.scripts != after_queues.scripts;
        let has_new_script_modules = before_queues.script_modules != after_queues.script_modules;
        if !just_did_wp_enqueue_scripts
            && (has_new_styles || has_new_scripts || has_new_script_modules)
            && php_trim(&block_content).is_empty()
            && !apply_filters_bool(ctx, "enqueue_empty_block_content_assets", false, &[json!(self.name)])
        {
            for h in after_queues.styles.iter().filter(|h| !before_queues.styles.contains(h)) {
                dequeue_block_style(ctx, h);
            }
            for h in after_queues.scripts.iter().filter(|h| !before_queues.scripts.contains(h)) {
                dequeue_block_script(ctx, h);
            }
            for h in after_queues.script_modules.iter().filter(|h| !before_queues.script_modules.contains(h)) {
                dequeue_block_script_module(ctx, h);
            }
        }

        block_content
    }

    /// The inner-block part of `WP_Block::render()`: `pre_render_block`,
    /// `render_block_data`, `render_block_context`, then render. `parent_value` memoizes
    /// [`Block::to_value`] of `self` across the inner blocks.
    fn render_inner_block(&self, ctx: &Ctx, inner_block: &mut Block, parent_value: &mut Option<Value>) -> String {
        let has_pre = has_filter(ctx, "pre_render_block");
        let has_data = has_filter(ctx, "render_block_data");
        let has_context = has_filter(ctx, "render_block_context");
        if !has_pre && !has_data && !has_context {
            return inner_block.render(ctx);
        }
        // `[ $inner_block->parsed_block, $parent_block ]`; the parent value is moved in and
        // handed back to the memo afterwards.
        let parent = parent_value.take().unwrap_or_else(|| self.to_value());
        let mut args = [inner_block.parsed_block_value(), parent];
        let out = self.render_inner_block_with(ctx, inner_block, &mut args, has_pre, has_data, has_context);
        let [_, parent] = args;
        *parent_value = Some(parent);
        out
    }

    fn render_inner_block_with(
        &self,
        ctx: &Ctx,
        inner_block: &mut Block,
        args: &mut [Value; 2],
        has_pre: bool,
        has_data: bool,
        has_context: bool,
    ) -> String {
        if has_pre {
            // `pre_render_block` sees the parsed block before any filter added keys to it.
            let pre_render = if inner_block.parsed_block_extra.is_empty() {
                apply_filters(ctx, "pre_render_block", Value::Null, &args[..])
            } else {
                apply_filters(ctx, "pre_render_block", Value::Null, &[inner_block.parsed_block.to_value(), args[1].clone()])
            };
            if !pre_render.is_null() {
                return rf_core::php::to_php_string(&pre_render);
            }
        }
        let inner_block_context = inner_block.context.clone();
        let mut parsed_changed = false;
        if has_data {
            let v = apply_filters(ctx, "render_block_data", args[0].clone(), &args[..]);
            if !php_identical(&v, &args[0]) {
                parsed_changed = true;
                if let Some((pb, extra)) = ParsedBlock::from_value_with_extra(&v) {
                    inner_block.parsed_block = pb;
                    inner_block.parsed_block_extra = extra;
                }
                args[0] = inner_block.parsed_block_value();
            }
        }
        if has_context {
            let v = apply_filters(ctx, "render_block_context", Value::Object(inner_block.context.clone()), &args[..]);
            inner_block.context = value_to_map(&v);
        }
        if !php_identical_maps(&inner_block.context, &inner_block_context) {
            inner_block.refresh_context_dependents(ctx);
        } else if parsed_changed {
            inner_block.refresh_parsed_block_dependents();
        }
        inner_block.parsed_value_hint = Some(std::mem::take(&mut args[0]));
        inner_block.render(ctx)
    }
}

/// The block whose `render_block` / `render_block_{$name}` filters are running: the typed
/// part of the `$instance` argument (`$instance->name`, `$instance->block_type`), which
/// filters otherwise only see as the value [`Block::to_value`].
#[derive(Clone, Debug)]
pub struct RenderingBlock {
    /// `$instance->name`.
    pub name: Option<String>,
    /// `$instance->block_type` (`None` for unregistered blocks and freeform HTML).
    pub block_type: Option<Arc<BlockType>>,
}

/// Stack of blocks whose `render_block` filters are running (nested renders inside a
/// filter push their own entry).
#[derive(Default)]
struct RenderingBlockStack(Vec<RenderingBlock>);

/// The block instance whose `render_block` / `render_block_{$name}` filters are currently
/// running (`None` outside those filters). Value-based filters use it to reach
/// `$instance->block_type` without a registry lookup.
pub fn rendering_block(ctx: &Ctx) -> Option<RenderingBlock> {
    ctx.state.try_get::<RenderingBlockStack>()?.borrow().0.last().cloned()
}

/// Shortcut for `rendering_block(ctx)?.block_type`.
pub fn rendering_block_type(ctx: &Ctx) -> Option<Arc<BlockType>> {
    rendering_block(ctx)?.block_type
}

/// `(string) $value` without copying when the value already is a string.
fn into_php_string(v: Value) -> String {
    match v {
        Value::String(s) => s,
        other => rf_core::php::to_php_string(&other),
    }
}

/// PHP `trim()` with the default character list.
pub(crate) fn php_trim(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}
