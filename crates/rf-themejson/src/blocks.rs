//! Block type data this crate needs (selectors, supports, styles), read directly from
//! `wp-includes/blocks/blocks-json.php`, plus the block styles registry
//! (`WP_Block_Styles_Registry`) and `wp_get_block_css_selector()` / `block_has_support()`.
//!
//! The integration layer may install a different [`BlockTypes`] list (e.g. one generated from
//! the rf-blocks registry) with [`register_block_types`].

use crate::arr::{aget, is_arr, php_empty, wp_array_get_ref};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::{AppBuilder, Ctx, Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::{Arc, OnceLock};

/// The parts of a `WP_Block_Type` used by theme.json processing.
#[derive(Debug, Clone, Default)]
pub struct BlockTypeInfo {
    /// `core/paragraph`.
    pub name: String,
    /// `$block_type->supports` (after `wp_migrate_old_typography_shape()`).
    pub supports: Value,
    /// `$block_type->selectors` (empty array when unset).
    pub selectors: Value,
    /// `$block_type->styles` (list of `{name, label, ...}`).
    pub styles: Value,
}

impl BlockTypeInfo {
    /// Build from block.json metadata.
    pub fn from_metadata(meta: &Value) -> Option<Self> {
        let name = aget(meta, "name")?.as_str()?.to_string();
        let mut supports = aget(meta, "supports")
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        wp_migrate_old_typography_shape(&mut supports);
        Some(BlockTypeInfo {
            name,
            supports,
            selectors: aget(meta, "selectors")
                .cloned()
                .unwrap_or(Value::Array(vec![])),
            styles: aget(meta, "styles")
                .cloned()
                .unwrap_or(Value::Array(vec![])),
        })
    }
}

/// `wp_migrate_old_typography_shape()` applied to a supports array.
pub fn wp_migrate_old_typography_shape(supports: &mut Value) {
    const KEYS: &[&str] = &[
        "__experimentalFontFamily",
        "__experimentalFontStyle",
        "__experimentalFontWeight",
        "__experimentalLetterSpacing",
        "__experimentalTextDecoration",
        "__experimentalTextTransform",
        "fontSize",
        "lineHeight",
    ];
    for k in KEYS {
        if let Some(v) = aget(supports, k).cloned() {
            let has = crate::arr::path_get(supports, &["typography", k]).is_some();
            if !has {
                crate::arr::wp_array_set(supports, &["typography", k], v);
            }
            crate::arr::aunset(supports, k);
        }
    }
}

/// The registered block types, in registration order (`WP_Block_Type_Registry`).
#[derive(Debug, Default)]
pub struct BlockTypes {
    pub blocks: Vec<BlockTypeInfo>,
    index: HashMap<String, usize>,
    /// Cached base blocks metadata (without block styles registry entries).
    pub(crate) base_metadata: OnceLock<Value>,
}

impl BlockTypes {
    /// Build from an ordered list of block types.
    pub fn new(blocks: Vec<BlockTypeInfo>) -> Self {
        let index = blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.name.clone(), i))
            .collect();
        BlockTypes {
            blocks,
            index,
            base_metadata: OnceLock::new(),
        }
    }

    /// `WP_Block_Type_Registry::get_registered( $name )`.
    pub fn get(&self, name: &str) -> Option<&BlockTypeInfo> {
        self.index.get(name).map(|i| &self.blocks[*i])
    }

    /// Load core blocks from `<includes>/blocks/blocks-json.php`, ordered the way WordPress
    /// registers them (widgets blocks, dynamic blocks, static blocks, legacy post-comments).
    pub fn load_core(includes_dir: &Path) -> Self {
        let blocks_dir = includes_dir.join("blocks");
        let data = rf_core::phpdata::read_php_data_file(&blocks_dir.join("blocks-json.php"))
            .unwrap_or(Value::Null);
        let mut by_folder: IndexMap<String, Value> = IndexMap::new();
        for (folder, meta) in crate::arr::entries(&data) {
            by_folder.insert(folder, meta.clone());
        }
        let mut order: Vec<String> = Vec::new();
        let push = |f: &str, order: &mut Vec<String>| {
            if by_folder.contains_key(f) && !order.iter().any(|o| o == f) {
                order.push(f.to_string());
            }
        };
        // Widget blocks register first (on 'init' via wp-includes/widgets.php).
        push("legacy-widget", &mut order);
        push("widget-group", &mut order);
        // Dynamic blocks, in require-dynamic-blocks.php order.
        if let Ok(src) = std::fs::read_to_string(blocks_dir.join("require-dynamic-blocks.php")) {
            static RE: Lazy<regex::Regex> =
                Lazy::new(|| regex::Regex::new(r"/blocks/([a-z0-9-]+)\.php").unwrap());
            for c in RE.captures_iter(&src) {
                push(&c[1], &mut order);
            }
        }
        // Static blocks, in require-static-blocks.php order.
        if let Ok(v) =
            rf_core::phpdata::read_php_data_file(&blocks_dir.join("require-static-blocks.php"))
        {
            for f in crate::arr::values(&v) {
                if let Some(f) = f.as_str() {
                    push(f, &mut order);
                }
            }
        }
        // Anything else in blocks-json.php.
        let rest: Vec<String> = by_folder.keys().cloned().collect();
        for f in rest {
            push(&f, &mut order);
        }
        let mut blocks: Vec<BlockTypeInfo> = order
            .iter()
            .filter_map(|f| by_folder.get(f).and_then(BlockTypeInfo::from_metadata))
            .collect();
        // register_legacy_post_comments_block() (init, priority 21).
        blocks.push(BlockTypeInfo {
            name: "core/post-comments".into(),
            supports: rf_core::json!({
                "html": false,
                "align": ["wide", "full"],
                "typography": {
                    "fontSize": true, "lineHeight": true, "__experimentalFontStyle": true, "__experimentalFontWeight": true,
                    "__experimentalLetterSpacing": true, "__experimentalTextTransform": true,
                    "__experimentalDefaultControls": {"fontSize": true}
                },
                "color": {"gradients": true, "link": true, "__experimentalDefaultControls": {"background": true, "text": true}},
                "inserter": false
            }),
            selectors: Value::Array(vec![]),
            styles: Value::Array(vec![]),
        });
        BlockTypes::new(blocks)
    }
}

static CORE_CACHE: Lazy<Mutex<HashMap<PathBuf, Arc<BlockTypes>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Boot-time registry slot holding the block types used by theme.json processing.
#[derive(Default)]
pub struct BlockTypesRegistry {
    pub types: Option<Arc<BlockTypes>>,
}

/// Install a block types list at boot (replaces the default core list).
pub fn register_block_types(b: &mut AppBuilder, types: BlockTypes) {
    b.registry::<BlockTypesRegistry>().types = Some(Arc::new(types));
}

/// The block types for this request: the boot-installed list, or core blocks read from
/// `blocks-json.php` (cached per includes directory).
pub fn block_types(ctx: &Ctx) -> Arc<BlockTypes> {
    if let Some(t) = ctx
        .reg::<BlockTypesRegistry>()
        .and_then(|r| r.types.clone())
    {
        return t;
    }
    let dir = ctx.cfg().includes_dir();
    let mut cache = CORE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .entry(dir.clone())
        .or_insert_with(|| Arc::new(BlockTypes::load_core(&dir)))
        .clone()
}

/// Boot-time block style registrations made through [`register_block_style_at_boot`]
/// (kept for compatibility; they are also registered in rf-blocks' boot
/// `WP_Block_Styles_Registry`, which seeds every request's registry).
#[derive(Default)]
pub struct BootBlockStyles {
    pub styles: Vec<(String, Value)>,
}

/// `register_block_style()` at boot: registers the style in rf-blocks' boot
/// [`rf_blocks::BlockStylesRegistry`] (the single block styles registry).
pub fn register_block_style_at_boot(b: &mut AppBuilder, block_name: &str, style_properties: Value) {
    if let Value::Object(m) = &style_properties {
        rf_blocks::register_block_style(b, &[block_name], m.clone());
    }
    b.registry::<BootBlockStyles>()
        .styles
        .push((block_name.to_string(), style_properties));
}

/// `WP_Block_Styles_Registry` (per request): the same registry as rf-blocks'
/// [`rf_blocks::RequestBlockStyles`] (one registry for theme.json, block supports and the
/// script loader).
pub use rf_blocks::RequestBlockStyles as BlockStylesRegistry;

/// The request's block styles registry (seeded from the boot registry) — same as
/// [`rf_blocks::block_styles_registry`].
pub fn block_styles_registry(ctx: &Ctx) -> Rc<RefCell<BlockStylesRegistry>> {
    rf_blocks::block_styles_registry(ctx)
}

/// `register_block_style( $block_name, $style_properties )`.
pub fn register_block_style(ctx: &Ctx, block_name: &str, style_properties: Value) -> bool {
    rf_blocks::register_block_style_at_request(ctx, &[block_name], &style_properties)
}

/// `unregister_block_style( $block_name, $block_style_name )`.
pub fn unregister_block_style(ctx: &Ctx, block_name: &str, style_name: &str) -> bool {
    rf_blocks::unregister_block_style_at_request(ctx, block_name, style_name)
}

/// `block_has_support( $block_type, $feature, $default_value )`.
pub fn block_has_support(
    block_type: Option<&BlockTypeInfo>,
    feature: &[&str],
    default_value: bool,
) -> bool {
    let mut support = Value::Bool(default_value);
    if let Some(bt) = block_type {
        if feature.len() == 1 {
            if let Some(v) = aget(&bt.supports, feature[0]).filter(|v| !v.is_null()) {
                support = v.clone();
            }
        } else if let Some(v) = wp_array_get_ref(&bt.supports, feature) {
            support = v.clone();
        }
    }
    support == Value::Bool(true) || is_arr(&support)
}

/// `wp_get_block_css_selector( $block_type, $target, $fallback )`.
///
/// `target` is `root` or a dot path (`filter.duotone`, `typography.fontSize`).
pub fn wp_get_block_css_selector(
    block_type: &BlockTypeInfo,
    target: &str,
    fallback: bool,
) -> Option<String> {
    // empty( $target ).
    if target.is_empty() || target == "0" {
        return None;
    }
    let path: Vec<&str> = if target == "root" {
        vec!["root"]
    } else {
        target.split('.').collect()
    };
    wp_get_block_css_selector_path(block_type, &path, fallback, target == "root")
}

fn wp_get_block_css_selector_path(
    block_type: &BlockTypeInfo,
    target: &[&str],
    fallback: bool,
    is_root: bool,
) -> Option<String> {
    let has_selectors = !php_empty(&block_type.selectors);
    let root_selector = if let Some(r) =
        aget(&block_type.selectors, "root").filter(|v| has_selectors && !v.is_null())
    {
        crate::arr::to_str(r)
    } else if let Some(Value::String(s)) = aget(&block_type.supports, "__experimentalSelector") {
        s.clone()
    } else {
        let name = block_type.name.replace("core/", "").replace('/', "-");
        format!(".wp-block-{name}")
    };
    if is_root {
        return Some(root_selector);
    }
    if target.len() == 1 {
        let fallback_selector = if fallback {
            Some(root_selector.clone())
        } else {
            None
        };
        if has_selectors {
            if let Some(fs) = wp_array_get_ref(&block_type.selectors, &[target[0], "root"])
                && !php_empty(fs)
            {
                return Some(crate::arr::to_str(fs));
            }
            let fs = wp_array_get_ref(&block_type.selectors, target);
            return match fs {
                Some(Value::String(s)) => Some(s.clone()),
                _ => fallback_selector,
            };
        }
        let fs = wp_array_get_ref(&block_type.supports, &[target[0], "__experimentalSelector"])
            .filter(|v| !v.is_null());
        let Some(fs) = fs else {
            return fallback_selector;
        };
        return Some(crate::theme_json::ThemeJson::scope_selector(
            &root_selector,
            &crate::arr::to_str(fs),
        ));
    }
    let mut sub = None;
    if has_selectors {
        sub = wp_array_get_ref(&block_type.selectors, target).cloned();
    }
    if let Some(s) = sub.filter(|s| !php_empty(s)) {
        return Some(crate::arr::to_str(&s));
    }
    if fallback {
        // wp_get_block_css_selector( $block_type, $target[0], $fallback ).
        return wp_get_block_css_selector(block_type, target[0], fallback);
    }
    None
}

/// `get_block_metadata_i18n_schema`-free helper: block names of all registered blocks.
pub fn registered_block_names(ctx: &Ctx) -> Vec<String> {
    block_types(ctx)
        .blocks
        .iter()
        .map(|b| b.name.clone())
        .collect()
}

/// A block style's PHP array representation helper (`array( 'name' => ..., 'label' => ... )`).
pub fn style_props(name: &str, label: &str) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), Value::String(name.into()));
    m.insert("label".into(), Value::String(label.into()));
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_blocks_load_in_registry_order() {
        let t = BlockTypes::load_core(&rf_core::testing::web_root().join("wp-includes"));
        assert_eq!(t.blocks.len(), 116);
        assert_eq!(t.blocks[0].name, "core/legacy-widget");
        assert_eq!(t.blocks[2].name, "core/accordion");
        assert_eq!(t.blocks.last().unwrap().name, "core/post-comments");
        let p = t.get("core/paragraph").unwrap();
        assert_eq!(
            wp_get_block_css_selector(p, "root", false).as_deref(),
            Some("p")
        );
        let img = t.get("core/image").unwrap();
        assert_eq!(
            wp_get_block_css_selector(img, "filter.duotone", false).as_deref(),
            Some(".wp-block-image img, .wp-block-image .components-placeholder")
        );
        assert!(block_has_support(t.get("core/group"), &["layout"], false));
    }
}
