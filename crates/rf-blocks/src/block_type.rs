//! `WP_Block_Type` (wp-includes/class-wp-block-type.php) and `block_has_support()`.

use crate::block::Block;
use crate::parser::ParsedBlock;
use crate::php_json::php_values;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value};
use serde_json::{json, Map};
use std::sync::Arc;

/// A block render callback: `( $attributes, $content, $block )` plus the request context.
///
/// Attributes are the prepared attributes (a JSON object), `content` the rendered inner
/// content, and `block` the `WP_Block` instance being rendered.
pub type RenderCallback = Arc<dyn Fn(&Ctx, &Value, &str, &Block) -> String + Send + Sync>;

/// A `variation_callback` — returns the block variations lazily.
pub type VariationCallback = Arc<dyn Fn(&Ctx) -> Vec<Value> + Send + Sync>;

/// Arguments for registering a block type (the PHP `$args` array). Plain data goes in
/// `props` (keys are `WP_Block_Type` property names, e.g. `title`, `attributes`,
/// `uses_context`, `style_handles`, `skip_inner_blocks`); callables are separate.
#[derive(Clone, Default)]
pub struct BlockTypeArgs {
    /// Property values keyed by `WP_Block_Type` property name.
    pub props: Map<String, Value>,
    /// `render_callback`
    pub render_callback: Option<RenderCallback>,
    /// `variation_callback`
    pub variation_callback: Option<VariationCallback>,
}

impl BlockTypeArgs {
    /// Args from a property map.
    pub fn from_props(props: Map<String, Value>) -> Self {
        BlockTypeArgs { props, ..Default::default() }
    }
    /// Builder: set the render callback.
    pub fn with_render_callback(mut self, cb: RenderCallback) -> Self {
        self.render_callback = Some(cb);
        self
    }
}

/// `WP_Block_Type::GLOBAL_ATTRIBUTES`.
pub fn global_attributes() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("lock".into(), json!({"type": "object"}));
    m.insert("metadata".into(), json!({"type": "object"}));
    m
}

/// `WP_Block_Type` — a registered block type with all `block.json` metadata.
#[derive(Clone)]
pub struct BlockType {
    /// `api_version` (default 1).
    pub api_version: i64,
    /// `name` — namespaced block type name.
    pub name: String,
    /// `title`
    pub title: String,
    /// `category`
    pub category: Option<String>,
    /// `parent`
    pub parent: Option<Vec<String>>,
    /// `ancestor`
    pub ancestor: Option<Vec<String>>,
    /// `allowed_blocks`
    pub allowed_blocks: Option<Vec<String>>,
    /// `icon` (string or object)
    pub icon: Option<Value>,
    /// `description`
    pub description: String,
    /// `keywords`
    pub keywords: Vec<String>,
    /// `textdomain`
    pub textdomain: Option<String>,
    /// `styles`
    pub styles: Vec<Value>,
    variations: Option<Vec<Value>>,
    /// `variation_callback`
    pub variation_callback: Option<VariationCallback>,
    /// `selectors`
    pub selectors: Map<String, Value>,
    /// `supports` (null when never set)
    pub supports: Option<Map<String, Value>>,
    /// `example`
    pub example: Option<Value>,
    /// `render_callback`
    pub render_callback: Option<RenderCallback>,
    /// `attributes` — attribute schemas (always a map after construction).
    pub attributes: Map<String, Value>,
    uses_context: Vec<String>,
    /// `provides_context` — context name → attribute name.
    pub provides_context: Option<Map<String, Value>>,
    /// `block_hooks` — anchor block name → relative position.
    pub block_hooks: IndexMap<String, String>,
    /// `editor_script_handles`
    pub editor_script_handles: Vec<String>,
    /// `script_handles`
    pub script_handles: Vec<String>,
    /// `view_script_handles`
    pub view_script_handles: Vec<String>,
    /// `view_script_module_ids`
    pub view_script_module_ids: Vec<String>,
    /// `editor_style_handles`
    pub editor_style_handles: Vec<String>,
    /// `style_handles`
    pub style_handles: Vec<String>,
    /// `view_style_handles`
    pub view_style_handles: Vec<String>,
    /// Dynamic properties (`#[AllowDynamicProperties]`), e.g. `skip_inner_blocks`.
    pub extra: Map<String, Value>,
    /// RustFolio: whether the type was registered from a core block folder in wp-includes
    /// (its core style handles depend on `wp_should_load_separate_core_block_assets()`).
    pub is_core_block_file: bool,
    /// RustFolio: WordPress registers this (core) block type with a PHP `render_callback`.
    /// [`BlockType::is_dynamic`] is true even before the Rust render callback is attached
    /// (until then the saved markup is rendered unchanged).
    pub core_dynamic: bool,
}

impl std::fmt::Debug for BlockType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockType")
            .field("name", &self.name)
            .field("title", &self.title)
            .field("is_dynamic", &self.is_dynamic())
            .finish_non_exhaustive()
    }
}

fn to_string_list(v: &Value) -> Vec<String> {
    php_values(v).into_iter().map(rf_core::php::to_php_string).collect()
}

fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        _ => Map::new(),
    }
}

fn opt_list(v: &Value) -> Option<Vec<String>> {
    if v.is_null() { None } else { Some(to_string_list(v)) }
}

impl BlockType {
    /// An empty block type with WordPress' property defaults (no `set_props()`).
    pub fn empty(name: &str) -> Self {
        BlockType {
            api_version: 1,
            name: name.to_string(),
            title: String::new(),
            category: None,
            parent: None,
            ancestor: None,
            allowed_blocks: None,
            icon: None,
            description: String::new(),
            keywords: Vec::new(),
            textdomain: None,
            styles: Vec::new(),
            variations: None,
            variation_callback: None,
            selectors: Map::new(),
            supports: None,
            example: None,
            render_callback: None,
            attributes: Map::new(),
            uses_context: Vec::new(),
            provides_context: None,
            block_hooks: IndexMap::new(),
            editor_script_handles: Vec::new(),
            script_handles: Vec::new(),
            view_script_handles: Vec::new(),
            view_script_module_ids: Vec::new(),
            editor_style_handles: Vec::new(),
            style_handles: Vec::new(),
            view_style_handles: Vec::new(),
            extra: Map::new(),
            is_core_block_file: false,
            core_dynamic: false,
        }
    }

    /// `new WP_Block_Type( $block_type, $args )`. `ctx` is used for the
    /// `register_block_type_args` filter (skipped when `None`).
    pub fn new(ctx: Option<&Ctx>, name: &str, args: BlockTypeArgs) -> Self {
        let mut bt = BlockType::empty(name);
        bt.set_props(ctx, args);
        bt
    }

    /// `WP_Block_Type::set_props( $args )`.
    pub fn set_props(&mut self, ctx: Option<&Ctx>, args: BlockTypeArgs) {
        let BlockTypeArgs { props, render_callback, variation_callback } = args;
        let mut args = props;
        if !args.contains_key("render_callback") {
            args.insert("render_callback".into(), Value::Null);
        }
        if render_callback.is_some() {
            args.insert("render_callback".into(), Value::Bool(true));
        }
        args.insert("name".into(), Value::String(self.name.clone()));
        // Setup attributes if needed.
        if !matches!(args.get("attributes"), Some(Value::Object(_)) | Some(Value::Array(_))) {
            args.insert("attributes".into(), Value::Object(Map::new()));
        }
        // Register core attributes.
        {
            let attrs = crate::php_json::ensure_object(args.get_mut("attributes").expect("attributes set above"));
            for (k, schema) in global_attributes() {
                if !attrs.contains_key(&k) {
                    attrs.insert(k, schema);
                }
            }
        }
        // `register_block_type_args` filter.
        if let Some(ctx) = ctx
            && has_filter(ctx, "register_block_type_args") {
                let filtered = apply_filters(ctx, "register_block_type_args", Value::Object(args.clone()), &[Value::String(self.name.clone())]);
                if let Value::Object(m) = filtered {
                    args = m;
                }
            }
        if render_callback.is_some() {
            self.render_callback = render_callback;
        }
        if variation_callback.is_some() {
            self.variation_callback = variation_callback;
        }
        for (k, v) in args {
            self.set_prop(&k, v);
        }
    }

    /// `WP_Block_Type::__set()` / property assignment by name.
    pub fn set_prop(&mut self, name: &str, value: Value) {
        match name {
            "api_version" => self.api_version = rf_core::php::value_intval(&value),
            "name" => self.name = rf_core::php::to_php_string(&value),
            "title" => self.title = rf_core::php::to_php_string(&value),
            "category" => self.category = if value.is_null() { None } else { Some(rf_core::php::to_php_string(&value)) },
            "parent" => self.parent = opt_list(&value),
            "ancestor" => self.ancestor = opt_list(&value),
            "allowed_blocks" => self.allowed_blocks = opt_list(&value),
            "icon" => self.icon = if value.is_null() { None } else { Some(value) },
            "description" => self.description = rf_core::php::to_php_string(&value),
            "keywords" => self.keywords = to_string_list(&value),
            "textdomain" => self.textdomain = if value.is_null() { None } else { Some(rf_core::php::to_php_string(&value)) },
            "styles" => self.styles = php_values(&value).into_iter().cloned().collect(),
            "variations" => self.variations = if value.is_null() { None } else { Some(php_values(&value).into_iter().cloned().collect()) },
            "variation_callback" | "render_callback" => {
                // Callables cannot travel through Values; a filter returning `null` removes them.
                if value.is_null() {
                    if name == "render_callback" {
                        self.render_callback = None;
                    } else {
                        self.variation_callback = None;
                    }
                }
            }
            "selectors" => self.selectors = to_map(&value),
            "supports" => self.supports = if value.is_null() { None } else { Some(to_map(&value)) },
            "example" => self.example = if value.is_null() { None } else { Some(value) },
            "attributes" => self.attributes = to_map(&value),
            "uses_context" => self.uses_context = to_string_list(&value),
            "provides_context" => self.provides_context = if value.is_null() { None } else { Some(to_map(&value)) },
            "block_hooks" => {
                self.block_hooks = to_map(&value).into_iter().map(|(k, v)| (k, rf_core::php::to_php_string(&v))).collect();
            }
            "editor_script_handles" => self.editor_script_handles = to_string_list(&value),
            "script_handles" => self.script_handles = to_string_list(&value),
            "view_script_handles" => self.view_script_handles = to_string_list(&value),
            "view_script_module_ids" => self.view_script_module_ids = to_string_list(&value),
            "editor_style_handles" => self.editor_style_handles = to_string_list(&value),
            "style_handles" => self.style_handles = to_string_list(&value),
            "view_style_handles" => self.view_style_handles = to_string_list(&value),
            // Deprecated properties map onto the `*_handles` arrays.
            "editor_script" | "script" | "view_script" | "editor_style" | "style" => {
                let handles: Option<Vec<String>> = match &value {
                    Value::Array(_) | Value::Object(_) => {
                        Some(php_values(&value).into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    }
                    Value::String(s) => Some(vec![s.clone()]),
                    _ => None,
                };
                if let Some(h) = handles {
                    match name {
                        "editor_script" => self.editor_script_handles = h,
                        "script" => self.script_handles = h,
                        "view_script" => self.view_script_handles = h,
                        "editor_style" => self.editor_style_handles = h,
                        _ => self.style_handles = h,
                    }
                }
            }
            _ => {
                self.extra.insert(name.to_string(), value);
            }
        }
    }

    /// `WP_Block_Type::__get()` for the deprecated single-handle properties
    /// (`editor_script`, `script`, `view_script`, `editor_style`, `style`).
    pub fn deprecated_handle(&self, name: &str) -> Value {
        let list = match name {
            "editor_script" => &self.editor_script_handles,
            "script" => &self.script_handles,
            "view_script" => &self.view_script_handles,
            "editor_style" => &self.editor_style_handles,
            "style" => &self.style_handles,
            _ => return Value::Null,
        };
        if list.len() > 1 {
            return json!(list);
        }
        list.first().map(|s| Value::String(s.clone())).unwrap_or(Value::Null)
    }

    /// `WP_Block_Type::is_dynamic()` — `is_callable( $this->render_callback )`; core blocks
    /// WordPress registers with a PHP render callback count as dynamic even before their
    /// Rust callback is attached ([`BlockType::core_dynamic`]).
    pub fn is_dynamic(&self) -> bool {
        self.render_callback.is_some() || self.core_dynamic
    }

    /// Dynamic `skip_inner_blocks` property (truthy).
    pub fn skip_inner_blocks(&self) -> bool {
        self.extra.get("skip_inner_blocks").is_some_and(rf_core::php::truthy)
    }

    /// `WP_Block_Type::get_attributes()`.
    pub fn get_attributes(&self) -> &Map<String, Value> {
        &self.attributes
    }

    /// Raw `variations` property (without calling the callback or filters).
    pub fn raw_variations(&self) -> Option<&Vec<Value>> {
        self.variations.as_ref()
    }

    /// Raw `uses_context` property (without the `get_block_type_uses_context` filter).
    pub fn raw_uses_context(&self) -> &[String] {
        &self.uses_context
    }

    /// `WP_Block_Type::get_variations()` — calls the `variation_callback` if needed and
    /// applies the `get_block_type_variations` filter.
    pub fn get_variations(&self, ctx: &Ctx) -> Vec<Value> {
        let variations = match &self.variations {
            Some(v) => v.clone(),
            None => self.variation_callback.as_ref().map(|cb| cb(ctx)).unwrap_or_default(),
        };
        if !has_filter(ctx, "get_block_type_variations") {
            return variations;
        }
        let v = apply_filters(ctx, "get_block_type_variations", Value::Array(variations), &[Value::Object(self.to_props())]);
        php_values(&v).into_iter().cloned().collect()
    }

    /// `WP_Block_Type::get_uses_context()` — applies `get_block_type_uses_context`.
    pub fn get_uses_context(&self, ctx: &Ctx) -> Vec<String> {
        if !has_filter(ctx, "get_block_type_uses_context") {
            return self.uses_context.clone();
        }
        let v = apply_filters(ctx, "get_block_type_uses_context", json!(self.uses_context), &[Value::Object(self.to_props())]);
        to_string_list(&v)
    }

    /// `WP_Block_Type::prepare_attributes_for_render( $attributes )` — validates
    /// attribute values against their schema (invalid values are dropped) and fills in
    /// defaults for missing attributes.
    pub fn prepare_attributes_for_render(&self, attributes: &Value) -> Map<String, Value> {
        let mut attrs = to_map(attributes);
        let names: Vec<String> = attrs.keys().cloned().collect();
        for name in names {
            let Some(schema) = self.attributes.get(&name).filter(|s| !s.is_null()) else { continue };
            let value = &attrs[&name];
            if crate::schema::rest_validate_value_from_schema(value, schema, &name).is_err() {
                attrs.shift_remove(&name);
            }
        }
        for (name, schema) in &self.attributes {
            if attrs.contains_key(name) {
                continue;
            }
            if let Some(default) = schema.get("default").filter(|d| !d.is_null()) {
                attrs.insert(name.clone(), default.clone());
            }
        }
        attrs
    }

    /// `WP_Block_Type::render( $attributes, $content )` — renders a dynamic block type
    /// outside of a block tree.
    pub fn render(&self, ctx: &Ctx, attributes: &Value, content: &str) -> String {
        let Some(cb) = &self.render_callback else { return String::new() };
        let prepared = Value::Object(self.prepare_attributes_for_render(attributes));
        let parsed = ParsedBlock { block_name: Some(self.name.clone()), attrs: attributes.clone(), ..Default::default() };
        let block = Block::new(ctx, parsed, Map::new());
        cb(ctx, &prepared, content, &block)
    }

    /// Public properties as a PHP-like map (`get_object_vars()` order), for filters and
    /// REST. `variations`/`uses_context` are the raw stored values.
    pub fn to_props(&self) -> Map<String, Value> {
        let mut m = Map::new();
        let opt = |o: &Option<Vec<String>>| o.as_ref().map(|v| json!(v)).unwrap_or(Value::Null);
        m.insert("api_version".into(), json!(self.api_version));
        m.insert("name".into(), json!(self.name));
        m.insert("title".into(), json!(self.title));
        m.insert("category".into(), self.category.clone().map(Value::String).unwrap_or(Value::Null));
        m.insert("parent".into(), opt(&self.parent));
        m.insert("ancestor".into(), opt(&self.ancestor));
        m.insert("allowed_blocks".into(), opt(&self.allowed_blocks));
        m.insert("icon".into(), self.icon.clone().unwrap_or(Value::Null));
        m.insert("description".into(), json!(self.description));
        m.insert("keywords".into(), json!(self.keywords));
        m.insert("textdomain".into(), self.textdomain.clone().map(Value::String).unwrap_or(Value::Null));
        m.insert("styles".into(), Value::Array(self.styles.clone()));
        m.insert("variations".into(), self.variations.clone().map(Value::Array).unwrap_or(Value::Null));
        m.insert("selectors".into(), Value::Object(self.selectors.clone()));
        m.insert("supports".into(), self.supports.clone().map(Value::Object).unwrap_or(Value::Null));
        m.insert("example".into(), self.example.clone().unwrap_or(Value::Null));
        m.insert("render_callback".into(), if self.render_callback.is_some() { Value::Bool(true) } else { Value::Null });
        m.insert("attributes".into(), Value::Object(self.attributes.clone()));
        m.insert("uses_context".into(), json!(self.uses_context));
        m.insert("provides_context".into(), self.provides_context.clone().map(Value::Object).unwrap_or(Value::Null));
        m.insert("block_hooks".into(), Value::Object(self.block_hooks.iter().map(|(k, v)| (k.clone(), json!(v))).collect()));
        m.insert("editor_script_handles".into(), json!(self.editor_script_handles));
        m.insert("script_handles".into(), json!(self.script_handles));
        m.insert("view_script_handles".into(), json!(self.view_script_handles));
        m.insert("view_script_module_ids".into(), json!(self.view_script_module_ids));
        m.insert("editor_style_handles".into(), json!(self.editor_style_handles));
        m.insert("style_handles".into(), json!(self.style_handles));
        m.insert("view_style_handles".into(), json!(self.view_style_handles));
        for (k, v) in &self.extra {
            m.insert(k.clone(), v.clone());
        }
        m
    }

    /// Style handles to enqueue/report for the current request: core block style
    /// handles are only used when `wp_should_load_separate_core_block_assets()`.
    pub fn effective_style_handles(&self, ctx: &Ctx) -> Vec<String> {
        if self.is_core_block_file && !crate::assets::wp_should_load_separate_core_block_assets(ctx) {
            return Vec::new();
        }
        self.style_handles.clone()
    }

    /// Editor style handles for the current request (see [`Self::effective_style_handles`]).
    pub fn effective_editor_style_handles(&self, ctx: &Ctx) -> Vec<String> {
        if self.is_core_block_file && !crate::assets::wp_should_load_separate_core_block_assets(ctx) {
            return Vec::new();
        }
        self.editor_style_handles.clone()
    }
}

/// `block_has_support( $block_type, $feature, $default_value )`.
pub fn block_has_support(block_type: Option<&BlockType>, feature: &[&str], default_value: Value) -> bool {
    // Borrows the supports map (this runs ~20k times per block-theme page; cloning the map
    // each time was a large share of the render cost).
    let supported = |v: &Value| *v == Value::Bool(true) || v.is_array() || v.is_object();
    let found: Option<&Value> = match block_type {
        Some(bt) => match bt.supports.as_ref() {
            Some(supports) if feature.len() == 1 => supports.get(feature[0]).filter(|v| !v.is_null()),
            Some(supports) if feature.len() > 1 => match supports.get(feature[0]) {
                // `_wp_array_get( $supports, $feature, $default_value )`.
                // `_wp_array_get()` returns a `null` found at the end of the path (and so
                // `false`), not the default.
                Some(first) if !first.is_null() => match crate::php_json::wp_array_get_ref(first, &feature[1..feature.len() - 1]) {
                    Some(parent) if feature.len() > 2 => match parent {
                        Value::Object(m) => m.get(feature[feature.len() - 1]),
                        Value::Array(a) => feature[feature.len() - 1].parse::<usize>().ok().and_then(|i| a.get(i)),
                        _ => None,
                    },
                    _ if feature.len() == 2 => match first {
                        Value::Object(m) => m.get(feature[1]),
                        Value::Array(a) => feature[1].parse::<usize>().ok().and_then(|i| a.get(i)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        None => None,
    };
    match found {
        Some(v) => supported(v),
        None => supported(&default_value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_and_defaults() {
        let args = BlockTypeArgs::from_props(
            json!({
                "title": "T",
                "attributes": {"a": {"type": "string", "default": "x"}, "n": {"type": "number"}},
                "style": "h1",
                "supports": {"color": {"link": true}, "html": false},
                "skip_inner_blocks": true
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        let bt = BlockType::new(None, "my/b", args);
        assert_eq!(bt.title, "T");
        assert_eq!(bt.style_handles, vec!["h1".to_string()]);
        assert!(bt.attributes.contains_key("lock"));
        assert!(bt.attributes.contains_key("metadata"));
        assert!(bt.skip_inner_blocks());
        let p = bt.prepare_attributes_for_render(&json!({"n": "nope", "z": 1}));
        assert_eq!(Value::Object(p), json!({"z": 1, "a": "x"}));
        assert!(block_has_support(Some(&bt), &["color", "link"], json!(false)));
        assert!(block_has_support(Some(&bt), &["color"], json!(false)));
        assert!(!block_has_support(Some(&bt), &["html"], json!(true)));
        assert!(block_has_support(Some(&bt), &["multiple"], json!(true)));
        assert_eq!(bt.deprecated_handle("style"), json!("h1"));
    }
}
