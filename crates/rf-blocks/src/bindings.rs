//! Block Bindings API: `WP_Block_Bindings_Registry`, `WP_Block_Bindings_Source`
//! (wp-includes/class-wp-block-bindings-*.php), wp-includes/block-bindings.php and the
//! core sources of wp-includes/block-bindings/.
//!
//! `core/pattern-overrides` is fully implemented here. `core/post-data`, `core/post-meta`
//! and `core/term-data` need posts/meta/terms (rf-models/rf-query); they are registered
//! with their labels and `uses_context`, returning `null` until those crates install the
//! real callbacks with [`set_block_bindings_source_callback`].

use crate::block::Block;
use crate::overlay;
use crate::registry::doing_it_wrong;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{AppBuilder, Ctx, Value};
use serde_json::{json, Map};
use std::sync::Arc;

/// `get_value_callback( $source_args, $block_instance, $attribute_name )`.
pub type BindingsValueCallback = Arc<dyn Fn(&Ctx, &Map<String, Value>, &Block, &str) -> Option<Value> + Send + Sync>;

/// `WP_Block_Bindings_Source`.
#[derive(Clone)]
pub struct BlockBindingsSource {
    /// `name`
    pub name: String,
    /// `label`
    pub label: String,
    /// `uses_context`
    pub uses_context: Option<Vec<String>>,
    get_value_callback: BindingsValueCallback,
}

impl std::fmt::Debug for BlockBindingsSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockBindingsSource").field("name", &self.name).field("label", &self.label).field("uses_context", &self.uses_context).finish()
    }
}

impl BlockBindingsSource {
    /// `WP_Block_Bindings_Source::get_value( $source_args, $block_instance, $attribute_name )` —
    /// calls the source callback and applies `block_bindings_source_value`.
    pub fn get_value(&self, ctx: &Ctx, source_args: &Map<String, Value>, block: &Block, attribute_name: &str) -> Option<Value> {
        let value = (self.get_value_callback)(ctx, source_args, block, attribute_name);
        if !has_filter(ctx, "block_bindings_source_value") {
            return value;
        }
        let v = apply_filters(
            ctx,
            "block_bindings_source_value",
            value.unwrap_or(Value::Null),
            &[json!(self.name), Value::Object(source_args.clone()), block.to_value(), json!(attribute_name)],
        );
        if v.is_null() { None } else { Some(v) }
    }
}

/// Properties accepted by `register_block_bindings_source()`.
#[derive(Clone, Default)]
pub struct BlockBindingsSourceArgs {
    /// `label` (required)
    pub label: Option<String>,
    /// `get_value_callback` (required)
    pub get_value_callback: Option<BindingsValueCallback>,
    /// `uses_context`
    pub uses_context: Option<Vec<String>>,
}

static UPPER: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Z]+").unwrap());
static NAME_MATCHER: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z0-9-]+/[a-z0-9-]+$").unwrap());

/// `WP_Block_Bindings_Registry`.
#[derive(Clone, Default)]
pub struct BlockBindingsRegistry {
    sources: IndexMap<String, Arc<BlockBindingsSource>>,
}

impl BlockBindingsRegistry {
    /// `WP_Block_Bindings_Registry::register( $source_name, $source_properties )`.
    pub fn register(&mut self, source_name: &str, props: BlockBindingsSourceArgs) -> Option<Arc<BlockBindingsSource>> {
        let m = "WP_Block_Bindings_Registry::register";
        if UPPER.is_match(source_name) {
            doing_it_wrong(m, "Block bindings source names must not contain uppercase characters.", "6.5.0");
            return None;
        }
        if !NAME_MATCHER.is_match(source_name) {
            doing_it_wrong(m, "Block bindings source names must contain a namespace prefix. Example: my-plugin/my-custom-source", "6.5.0");
            return None;
        }
        if self.is_registered(source_name) {
            doing_it_wrong(m, &format!("Block bindings source \"{source_name}\" already registered."), "6.5.0");
            return None;
        }
        let Some(label) = props.label else {
            doing_it_wrong(m, "The $source_properties must contain a \"label\".", "6.5.0");
            return None;
        };
        let Some(cb) = props.get_value_callback else {
            doing_it_wrong(m, "The $source_properties must contain a \"get_value_callback\".", "6.5.0");
            return None;
        };
        let source = Arc::new(BlockBindingsSource { name: source_name.to_string(), label, uses_context: props.uses_context, get_value_callback: cb });
        self.sources.insert(source_name.to_string(), source.clone());
        Some(source)
    }

    /// `WP_Block_Bindings_Registry::unregister( $source_name )`.
    pub fn unregister(&mut self, source_name: &str) -> Option<Arc<BlockBindingsSource>> {
        let r = self.sources.shift_remove(source_name);
        if r.is_none() {
            doing_it_wrong("WP_Block_Bindings_Registry::unregister", &format!("Block binding \"{source_name}\" not found."), "6.5.0");
        }
        r
    }

    /// `WP_Block_Bindings_Registry::get_all_registered()`.
    pub fn get_all_registered(&self) -> &IndexMap<String, Arc<BlockBindingsSource>> {
        &self.sources
    }

    /// `WP_Block_Bindings_Registry::get_registered( $source_name )`.
    pub fn get_registered(&self, source_name: &str) -> Option<&Arc<BlockBindingsSource>> {
        self.sources.get(source_name)
    }

    /// `WP_Block_Bindings_Registry::is_registered( $source_name )`.
    pub fn is_registered(&self, source_name: &str) -> bool {
        self.sources.contains_key(source_name)
    }

    /// Replace the callback of a registered source (RustFolio extension used to install
    /// the model-backed core sources).
    pub fn set_callback(&mut self, source_name: &str, cb: BindingsValueCallback) -> bool {
        match self.sources.get_mut(source_name) {
            Some(s) => {
                Arc::make_mut(s).get_value_callback = cb;
                true
            }
            None => false,
        }
    }
}

/// `register_block_bindings_source( $source_name, $source_properties )` at boot.
pub fn register_block_bindings_source(b: &mut AppBuilder, source_name: &str, props: BlockBindingsSourceArgs) -> Option<Arc<BlockBindingsSource>> {
    b.registry::<BlockBindingsRegistry>().register(source_name, props)
}

/// `unregister_block_bindings_source( $source_name )` at boot.
pub fn unregister_block_bindings_source(b: &mut AppBuilder, source_name: &str) -> Option<Arc<BlockBindingsSource>> {
    b.registry::<BlockBindingsRegistry>().unregister(source_name)
}

/// Install the real `get_value_callback` for a registered source (e.g. `core/post-meta`).
pub fn set_block_bindings_source_callback(b: &mut AppBuilder, source_name: &str, cb: BindingsValueCallback) -> bool {
    b.registry::<BlockBindingsRegistry>().set_callback(source_name, cb)
}

/// `register_block_bindings_source( $source_name, $source_properties )` while handling a
/// request (e.g. from a theme's `init` callback). The request sees boot sources plus the
/// ones registered here.
pub fn register_block_bindings_source_at_request(ctx: &Ctx, source_name: &str, props: BlockBindingsSourceArgs) -> Option<Arc<BlockBindingsSource>> {
    // Validate against the current view first so an invalid call does not copy the registry.
    if overlay::read(ctx, |r: &BlockBindingsRegistry| r.is_registered(source_name)) {
        doing_it_wrong(
            "WP_Block_Bindings_Registry::register",
            &format!("Block bindings source \"{source_name}\" already registered."),
            "6.5.0",
        );
        return None;
    }
    overlay::write(ctx, |r: &mut BlockBindingsRegistry| r.register(source_name, props))
}

/// `unregister_block_bindings_source( $source_name )` while handling a request.
pub fn unregister_block_bindings_source_at_request(ctx: &Ctx, source_name: &str) -> Option<Arc<BlockBindingsSource>> {
    if !overlay::read(ctx, |r: &BlockBindingsRegistry| r.is_registered(source_name)) {
        doing_it_wrong("WP_Block_Bindings_Registry::unregister", &format!("Block binding \"{source_name}\" not found."), "6.5.0");
        return None;
    }
    overlay::write(ctx, |r: &mut BlockBindingsRegistry| r.unregister(source_name))
}

/// `get_all_registered_block_bindings_sources()` (boot sources plus request-time changes).
pub fn get_all_registered_block_bindings_sources(ctx: &Ctx) -> Vec<Arc<BlockBindingsSource>> {
    overlay::read(ctx, |r: &BlockBindingsRegistry| r.sources.values().cloned().collect())
}

/// `get_block_bindings_source( $source_name )` (boot sources plus request-time changes).
pub fn get_block_bindings_source(ctx: &Ctx, source_name: &str) -> Option<Arc<BlockBindingsSource>> {
    overlay::read(ctx, |r: &BlockBindingsRegistry| r.get_registered(source_name).cloned())
}

/// `get_block_bindings_supported_attributes( $block_type )` — attributes of a block type
/// that can be bound, filtered by `block_bindings_supported_attributes` and
/// `block_bindings_supported_attributes_{$block_type}`.
pub fn get_block_bindings_supported_attributes(ctx: &Ctx, block_type: Option<&str>) -> Vec<String> {
    let supported: &[&str] = match block_type {
        Some("core/paragraph") | Some("core/heading") | Some("core/list-item") => &["content"],
        Some("core/image") => &["id", "url", "title", "alt", "caption"],
        Some("core/button") => &["url", "text", "linkTarget", "rel"],
        Some("core/post-date") => &["datetime"],
        Some("core/navigation-link") | Some("core/navigation-submenu") => &["url"],
        _ => &[],
    };
    let mut v = json!(supported);
    let bt = block_type.map(|s| json!(s)).unwrap_or(Value::Null);
    if has_filter(ctx, "block_bindings_supported_attributes") {
        v = apply_filters(ctx, "block_bindings_supported_attributes", v, &[bt]);
    }
    let dynamic = format!("block_bindings_supported_attributes_{}", block_type.unwrap_or(""));
    if has_filter(ctx, &dynamic) {
        v = apply_filters(ctx, &dynamic, v, &[]);
    }
    crate::php_json::php_values(&v).into_iter().map(rf_core::php::to_php_string).collect()
}

/// `_block_bindings_pattern_overrides_get_value( $source_args, $block_instance, $attribute_name )`.
pub fn block_bindings_pattern_overrides_get_value(_ctx: &Ctx, _source_args: &Map<String, Value>, block: &Block, attribute_name: &str) -> Option<Value> {
    let attrs = block.attributes();
    let metadata_name = attrs.get("metadata").and_then(|m| m.get("name")).filter(|n| !crate::php_json::php_empty(n))?;
    let metadata_name = rf_core::php::to_php_string(metadata_name);
    let ctxv = Value::Object(block.context.clone());
    let v = crate::php_json::wp_array_get(&ctxv, &["pattern/overrides", &metadata_name, attribute_name], Value::Null);
    if v.is_null() { None } else { Some(v) }
}

/// Registers the four core sources (`core/pattern-overrides`, `core/post-data`,
/// `core/post-meta`, `core/term-data`) — the `init` callbacks of wp-includes/block-bindings/.
pub fn register_core_block_bindings_sources(reg: &mut BlockBindingsRegistry) {
    reg.register(
        "core/pattern-overrides",
        BlockBindingsSourceArgs {
            label: Some("Pattern Overrides".into()),
            get_value_callback: Some(Arc::new(block_bindings_pattern_overrides_get_value)),
            uses_context: Some(vec!["pattern/overrides".into()]),
        },
    );
    let unavailable: BindingsValueCallback = Arc::new(|_, _, _, _| None);
    reg.register(
        "core/post-data",
        BlockBindingsSourceArgs {
            label: Some("Post Data".into()),
            get_value_callback: Some(unavailable.clone()),
            uses_context: Some(vec!["postId".into(), "postType".into()]),
        },
    );
    reg.register(
        "core/post-meta",
        BlockBindingsSourceArgs {
            label: Some("Post Meta".into()),
            get_value_callback: Some(unavailable.clone()),
            uses_context: Some(vec!["postId".into(), "postType".into()]),
        },
    );
    if !reg.is_registered("core/term-data") {
        reg.register(
            "core/term-data",
            BlockBindingsSourceArgs {
                label: Some("Term Data".into()),
                get_value_callback: Some(unavailable),
                uses_context: Some(vec!["termId".into(), "taxonomy".into()]),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_validation() {
        let mut r = BlockBindingsRegistry::default();
        let cb: BindingsValueCallback = Arc::new(|_, _, _, _| None);
        let ok = BlockBindingsSourceArgs { label: Some("L".into()), get_value_callback: Some(cb.clone()), uses_context: None };
        assert!(r.register("Bad/Name", ok.clone()).is_none());
        assert!(r.register("noslash", ok.clone()).is_none());
        assert!(r.register("my/src", BlockBindingsSourceArgs { label: None, ..ok.clone() }).is_none());
        assert!(r.register("my/src", ok.clone()).is_some());
        assert!(r.register("my/src", ok).is_none());
        register_core_block_bindings_sources(&mut r);
        assert_eq!(r.get_all_registered().len(), 5);
        assert_eq!(r.get_registered("core/term-data").unwrap().uses_context, Some(vec!["termId".to_string(), "taxonomy".to_string()]));
    }
}
