//! Port of `WP_Theme_JSON` (wp-includes/class-wp-theme-json.php).
//!
//! The theme.json tree is kept as a [`Value`] with PHP-array semantics (see [`crate::arr`]).
//! Stylesheet generation lives in [`css`]; selector helpers in [`selectors`]; the class
//! constants in [`consts`].

pub mod consts;
pub mod css;
pub mod selectors;

use crate::arr::{
    aget, aget_mut, aset, aunset, entries, is_arr, is_numeric, isset, keys, php_empty, to_f64,
    to_str, values, wp_array_get, wp_array_get_ref, wp_array_set, wp_is_numeric_array,
};
use crate::blocks::{
    BlockTypeInfo, BlockTypes, block_styles_registry, block_types, wp_get_block_css_selector,
};
use consts::*;
use indexmap::IndexMap;
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub use selectors::{
    append_to_selector, get_block_style_variation_feature_selector,
    get_block_style_variation_selector, get_viewport_media_queries, prepend_to_selector,
    sanitize_viewport_settings, scope_selector, split_selector_list,
};

/// A CSS declaration (`array( 'name' => ..., 'value' => ... )`).
#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: Value,
}

impl Decl {
    pub fn new(name: impl Into<String>, value: impl Into<Value>) -> Self {
        Decl {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// `WP_Theme_JSON` — a theme.json tree for one origin (or the merge of several).
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeJson {
    pub(crate) theme_json: Value,
}

/// Signature of an installed `current_user_can()` checker.
pub type CurrentUserCanFn = Arc<dyn Fn(&Ctx, &str) -> bool + Send + Sync>;

/// Capability check hook (`current_user_can()` lives in a later crate). Install a checker at
/// boot with [`set_current_user_can`]; without one every check fails.
#[derive(Default)]
pub struct CurrentUserCanHook {
    pub f: Option<CurrentUserCanFn>,
}

/// Installs the `current_user_can()` implementation used by theme.json code.
pub fn set_current_user_can(
    b: &mut AppBuilder,
    f: impl Fn(&Ctx, &str) -> bool + Send + Sync + 'static,
) {
    b.registry::<CurrentUserCanHook>().f = Some(Arc::new(f));
}

/// `current_user_can( $capability )` via [`CurrentUserCanHook`].
pub fn current_user_can(ctx: &Ctx, cap: &str) -> bool {
    ctx.reg::<CurrentUserCanHook>()
        .and_then(|h| h.f.clone())
        .is_some_and(|f| f(ctx, cap))
}

// ---------------------------------------------------------------------------------------
// Blocks metadata
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct BlocksMetadataCache {
    key: Option<(usize, u64)>,
    value: Option<Rc<Value>>,
}

/// `WP_Theme_JSON::get_block_selectors( $block_type, $root_selector )`.
pub fn get_block_selectors(block_type: &BlockTypeInfo, root_selector: &str) -> Value {
    if !php_empty(&block_type.selectors) {
        return block_type.selectors.clone();
    }
    let mut m = Map::new();
    m.insert("root".into(), Value::String(root_selector.to_string()));
    for (key, feature) in BLOCK_SUPPORT_FEATURE_LEVEL_SELECTORS {
        if let Some(fs) = wp_get_block_css_selector(block_type, key, false) {
            m.insert((*feature).into(), json!({ "root": fs }));
        }
    }
    Value::Object(m)
}

/// `WP_Theme_JSON::get_block_element_selectors( $root_selector )`.
pub fn get_block_element_selectors(root_selector: &str) -> Value {
    let block_selectors: Vec<&str> = root_selector.split(',').collect();
    let mut m = Map::new();
    for (el_name, el_selector) in ELEMENTS {
        let mut sel: Vec<String> = Vec::new();
        for s in &block_selectors {
            if s == el_selector {
                sel = vec![el_selector.to_string()];
                break;
            }
            sel.push(prepend_to_selector(el_selector, &format!("{s} ")));
        }
        m.insert((*el_name).into(), Value::String(sel.join(",")));
    }
    Value::Object(m)
}

fn base_blocks_metadata(types: &BlockTypes) -> &Value {
    types.base_metadata.get_or_init(|| {
        let mut all = Map::new();
        for bt in &types.blocks {
            let root = wp_get_block_css_selector(bt, "root", false).unwrap_or_default();
            let mut m = Map::new();
            m.insert("selector".into(), Value::String(root.clone()));
            m.insert("selectors".into(), get_block_selectors(bt, &root));
            let elements = get_block_element_selectors(&root);
            if !php_empty(&elements) {
                m.insert("elements".into(), elements);
            }
            let mut duotone = wp_get_block_css_selector(bt, "filter.duotone", false);
            if duotone.is_none()
                && let Some(support) =
                    wp_array_get_ref(&bt.supports, &["color", "__experimentalDuotone"])
                        .filter(|v| !php_empty(v))
            {
                duotone = Some(scope_selector(&root, &to_str(support)));
            }
            if let Some(d) = duotone {
                m.insert("duotone".into(), Value::String(d));
            }
            let mut sv = Map::new();
            for style in values(&bt.styles) {
                let name = aget(style, "name").map(to_str).unwrap_or_default();
                sv.insert(
                    name.clone(),
                    Value::String(get_block_style_variation_selector(&name, &root)),
                );
            }
            if !sv.is_empty() {
                m.insert("styleVariations".into(), Value::Object(sv));
            }
            if let Some(states) =
                aget(&bt.selectors, "states").filter(|s| !php_empty(s) && is_arr(s))
            {
                m.insert("states".into(), states.clone());
            }
            all.insert(bt.name.clone(), Value::Object(m));
        }
        Value::Object(all)
    })
}

/// `WP_Theme_JSON::get_blocks_metadata()`: selectors, feature selectors, element selectors,
/// duotone selectors, style variation selectors and custom states for every block type.
pub fn get_blocks_metadata(ctx: &Ctx) -> Rc<Value> {
    let types = block_types(ctx);
    let reg = block_styles_registry(ctx);
    let key = (Arc::as_ptr(&types) as usize, reg.borrow().generation());
    let st = ctx.st::<BlocksMetadataCache>();
    if st.borrow().key == Some(key)
        && let Some(v) = st.borrow().value.clone()
    {
        return v;
    }
    let mut meta = base_blocks_metadata(&types).clone();
    {
        let reg = reg.borrow();
        for (block_name, styles) in reg.get_all_registered() {
            if styles.is_empty() {
                continue;
            }
            let Some(bm) = aget_mut(&mut meta, block_name) else {
                continue;
            };
            let selector = aget(bm, "selector").map(to_str).unwrap_or_default();
            let mut sv = aget(bm, "styleVariations")
                .cloned()
                .unwrap_or(Value::Object(Map::new()));
            for style in styles.values() {
                let name = aget(style, "name").map(to_str).unwrap_or_default();
                aset(
                    &mut sv,
                    &name,
                    Value::String(get_block_style_variation_selector(&name, &selector)),
                );
            }
            // Keep PHP key order: styleVariations comes before states.
            let states = aget(bm, "states").cloned();
            aunset(bm, "states");
            aset(bm, "styleVariations", sv);
            if let Some(s) = states {
                aset(bm, "states", s);
            }
        }
    }
    let rc = Rc::new(meta);
    let mut s = st.borrow_mut();
    s.key = Some(key);
    s.value = Some(rc.clone());
    rc
}

/// `WP_Theme_JSON::get_valid_block_style_variations( $blocks_metadata )`.
pub fn get_valid_block_style_variations(blocks_metadata: &Value) -> IndexMap<String, Vec<String>> {
    let mut out = IndexMap::new();
    for (name, meta) in entries(blocks_metadata) {
        if let Some(sv) = aget(meta, "styleVariations").filter(|v| !v.is_null()) {
            out.insert(name, keys(sv));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Sanitization schema (evaluated lazily instead of materialising PHP's giant array)
// ---------------------------------------------------------------------------------------

struct SchemaCtx {
    block_index: HashMap<String, usize>,
    breakpoints: Vec<String>,
    variation_names: HashMap<usize, Vec<String>>,
}

#[derive(Clone, Copy)]
enum Sn {
    Static(&'static Value),
    FontFamilies,
    Settings,
    SettingsTypography,
    SettingsBlocks,
    SettingsBlock,
    Styles,
    Elements,
    Element(usize),
    Blocks(Option<usize>),
    Block(usize, bool),
    BlockBreakpoint(usize),
    CustomState(usize),
    Variations(usize),
    Variation(usize),
    VariationBreakpoint(usize),
}

enum SnKind {
    Null,
    Bool,
    Arr,
}

fn element_index(name: &str) -> Option<usize> {
    ELEMENTS.iter().position(|(n, _)| *n == name)
}

impl Sn {
    fn kind(&self) -> SnKind {
        match self {
            Sn::Static(v) => match v {
                Value::Bool(_) => SnKind::Bool,
                Value::Array(_) | Value::Object(_) => SnKind::Arr,
                _ => SnKind::Null,
            },
            _ => SnKind::Arr,
        }
    }

    fn index0(&self) -> Option<Sn> {
        match self {
            Sn::Static(v) => aget(v, "0").filter(|x| is_arr(x)).map(Sn::Static),
            Sn::FontFamilies => aget(&FONT_FAMILY_SCHEMA, "0").map(Sn::Static),
            _ => None,
        }
    }

    fn styles_child(key: &str) -> Option<Sn> {
        aget(&VALID_STYLES, key).map(Sn::Static)
    }

    fn child(&self, sc: &SchemaCtx, key: &str) -> Option<Sn> {
        let block_name = |i: usize| -> &str {
            sc.block_index
                .iter()
                .find(|(_, v)| **v == i)
                .map(|(k, _)| k.as_str())
                .unwrap_or("")
        };
        let is_bp = |k: &str| sc.breakpoints.iter().any(|b| b == k);
        match *self {
            Sn::Static(v) => aget(v, key).map(Sn::Static),
            Sn::FontFamilies => {
                if key == "0" {
                    aget(&FONT_FAMILY_SCHEMA, "0").map(Sn::Static)
                } else if VALID_ORIGINS.contains(&key) {
                    Some(Sn::Static(&FONT_FAMILY_SCHEMA))
                } else {
                    None
                }
            }
            Sn::Settings => match key {
                "blocks" => Some(Sn::SettingsBlocks),
                "typography" => Some(Sn::SettingsTypography),
                _ => aget(&VALID_SETTINGS, key).map(Sn::Static),
            },
            Sn::SettingsTypography => {
                if key == "fontFamilies" {
                    Some(Sn::FontFamilies)
                } else {
                    wp_array_get_ref(&VALID_SETTINGS, &["typography", key]).map(Sn::Static)
                }
            }
            Sn::SettingsBlocks => sc
                .block_index
                .contains_key(key)
                .then_some(Sn::SettingsBlock),
            Sn::SettingsBlock => {
                if key == "viewport" || key == "blockVisibility" {
                    None
                } else {
                    aget(&VALID_SETTINGS, key).map(Sn::Static)
                }
            }
            Sn::Styles => match key {
                "blocks" => Some(Sn::Blocks(None)),
                "elements" => Some(Sn::Elements),
                _ => Sn::styles_child(key),
            },
            Sn::Elements => element_index(key).map(Sn::Element),
            Sn::Element(i) => {
                let el = ELEMENTS[i].0;
                if valid_element_pseudo_selectors(el).is_some_and(|p| p.contains(&key))
                    || is_bp(key)
                {
                    Some(Sn::Static(&VALID_STYLES))
                } else {
                    Sn::styles_child(key)
                }
            }
            Sn::Blocks(upto) => sc
                .block_index
                .get(key)
                .map(|&i| Sn::Block(i, upto.is_none_or(|u| i < u))),
            Sn::Block(i, with_variations) => {
                let name = block_name(i);
                if key == "elements" {
                    Some(Sn::Elements)
                } else if is_bp(key) {
                    Some(Sn::BlockBreakpoint(i))
                } else if valid_block_pseudo_selectors(name).is_some_and(|p| p.contains(&key)) {
                    Some(Sn::Static(&VALID_STYLES))
                } else if valid_block_custom_states(name).is_some_and(|p| p.contains(&key)) {
                    Some(Sn::CustomState(i))
                } else if key == "variations" && with_variations {
                    Some(Sn::Variations(i))
                } else {
                    Sn::styles_child(key)
                }
            }
            Sn::BlockBreakpoint(i) => {
                if key == "elements" {
                    Some(Sn::Elements)
                } else if valid_block_pseudo_selectors(block_name(i))
                    .is_some_and(|p| p.contains(&key))
                {
                    Some(Sn::Static(&VALID_STYLES))
                } else {
                    Sn::styles_child(key)
                }
            }
            Sn::CustomState(i) => {
                if valid_block_pseudo_selectors(block_name(i)).is_some_and(|p| p.contains(&key)) {
                    Some(Sn::Static(&VALID_STYLES))
                } else {
                    Sn::styles_child(key)
                }
            }
            Sn::Variations(i) => sc
                .variation_names
                .get(&i)
                .filter(|v| v.iter().any(|n| n == key))
                .map(|_| Sn::Variation(i)),
            Sn::Variation(i) => match key {
                "blocks" => Some(Sn::Blocks(Some(0))),
                "elements" => Some(Sn::Elements),
                _ if is_bp(key) => Some(Sn::VariationBreakpoint(i)),
                _ if valid_block_pseudo_selectors(block_name(i))
                    .is_some_and(|p| p.contains(&key)) =>
                {
                    Some(Sn::Static(&VALID_STYLES))
                }
                _ => Sn::styles_child(key),
            },
            Sn::VariationBreakpoint(i) => match key {
                "elements" => Some(Sn::Elements),
                "blocks" => Some(Sn::Blocks(Some(i))),
                _ if valid_block_pseudo_selectors(block_name(i))
                    .is_some_and(|p| p.contains(&key)) =>
                {
                    Some(Sn::Static(&VALID_STYLES))
                }
                _ => Sn::styles_child(key),
            },
        }
    }
}

/// Rebuilds a PHP array from kept entries (lists stay lists while keys stay sequential).
fn rebuild(was_list: bool, items: Vec<(String, Value)>) -> Value {
    if was_list
        && items
            .iter()
            .enumerate()
            .all(|(i, (k, _))| *k == i.to_string())
    {
        return Value::Array(items.into_iter().map(|(_, v)| v).collect());
    }
    let mut m = Map::new();
    for (k, v) in items {
        m.insert(k, v);
    }
    Value::Object(m)
}

/// `WP_Theme_JSON::remove_keys_not_in_schema( $tree, $schema )`.
fn remove_keys_not_in_schema(sc: &SchemaCtx, tree: &Value, schema: Sn) -> Value {
    if !is_arr(tree) {
        return tree.clone();
    }
    let was_list = matches!(tree, Value::Array(_));
    let mut items = Vec::new();
    for (key, value) in entries(tree) {
        let Some(child) = schema.child(sc, &key) else {
            continue;
        };
        match child.kind() {
            SnKind::Bool => {
                if value.is_boolean() {
                    items.push((key, value.clone()));
                }
            }
            SnKind::Null => items.push((key, value.clone())),
            SnKind::Arr => {
                if !is_arr(value) {
                    continue;
                }
                if wp_is_numeric_array(value) {
                    match child.index0() {
                        Some(item_schema) => {
                            let wl = matches!(value, Value::Array(_));
                            let new_items = entries(value)
                                .into_iter()
                                .map(|(k, v)| (k, remove_keys_not_in_schema(sc, v, item_schema)))
                                .collect();
                            items.push((key, rebuild(wl, new_items)));
                        }
                        None => items.push((key, value.clone())),
                    }
                } else {
                    let nv = remove_keys_not_in_schema(sc, value, child);
                    if !php_empty(&nv) {
                        items.push((key, nv));
                    }
                }
            }
        }
    }
    rebuild(was_list, items)
}

/// `WP_Theme_JSON::convert_custom_properties()`.
fn convert_custom_properties(value: &str) -> String {
    match value.strip_prefix("var:") {
        Some(rest) => format!("var(--wp--{})", rest.replace('|', "--")),
        None => value.to_string(),
    }
}

/// `WP_Theme_JSON::resolve_custom_css_format( $tree )`.
fn resolve_custom_css_format(tree: &Value) -> Value {
    match tree {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), resolve_custom_css_value(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(resolve_custom_css_value).collect()),
        other => other.clone(),
    }
}

fn resolve_custom_css_value(v: &Value) -> Value {
    match v {
        Value::String(s) if s.starts_with("var:") => Value::String(convert_custom_properties(s)),
        Value::Array(_) | Value::Object(_) => resolve_custom_css_format(v),
        other => other.clone(),
    }
}

/// `WP_Theme_JSON::sanitize( $input, $valid_block_names, $valid_element_names, $valid_variations )`.
pub fn sanitize(
    input: &Value,
    valid_block_names: &[String],
    valid_variations: &IndexMap<String, Vec<String>>,
) -> Value {
    if !is_arr(input) {
        return Value::Array(vec![]);
    }
    let mut output: Vec<(String, Value)> = entries(input)
        .into_iter()
        .filter(|(k, _)| VALID_TOP_LEVEL_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k, v.clone()))
        .collect();
    let viewport = wp_array_get_ref(input, &["settings", "viewport"]);
    let breakpoints: Vec<String> = get_viewport_media_queries(viewport, false)
        .keys()
        .cloned()
        .collect();
    let block_index: HashMap<String, usize> = valid_block_names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.clone(), i))
        .collect();
    let mut variation_names = HashMap::new();
    for (i, block) in valid_block_names.iter().enumerate() {
        let vars = wp_array_get_ref(input, &["styles", "blocks", block, "variations"]);
        if let (Some(vars), Some(valid)) = (
            vars.filter(|v| !php_empty(v) && is_arr(v)),
            valid_variations.get(block),
        ) {
            let names: Vec<String> = keys(vars)
                .into_iter()
                .filter(|k| valid.contains(k))
                .collect();
            if !names.is_empty() {
                variation_names.insert(i, names);
            }
        }
    }
    let sc = SchemaCtx {
        block_index,
        breakpoints,
        variation_names,
    };
    for (subtree, schema) in [("styles", Sn::Styles), ("settings", Sn::Settings)] {
        let Some(sub) = aget(input, subtree).filter(|v| !v.is_null()) else {
            continue;
        };
        let pos = output.iter().position(|(k, _)| k == subtree);
        if !is_arr(sub) {
            if let Some(p) = pos {
                output.remove(p);
            }
            continue;
        }
        let mut result = remove_keys_not_in_schema(&sc, sub, schema);
        if subtree == "settings"
            && let Some(vp) = aget(sub, "viewport")
        {
            aset(
                &mut result,
                "viewport",
                selectors::sanitize_viewport_settings_value(Some(vp)),
            );
        }
        if php_empty(&result) {
            if let Some(p) = pos {
                output.remove(p);
            }
        } else {
            let v = resolve_custom_css_format(&result);
            match pos {
                Some(p) => output[p].1 = v,
                None => output.push((subtree.to_string(), v)),
            }
        }
    }
    rebuild(false, output)
}

/// `WP_Theme_JSON::unwrap_shared_block_style_variations()`.
fn unwrap_shared_block_style_variations(
    theme_json: &Value,
    valid_variations: &IndexMap<String, Vec<String>>,
) -> Value {
    let vars = wp_array_get_ref(theme_json, &["styles", "variations"]);
    if vars.is_none_or(php_empty) || valid_variations.is_empty() {
        return theme_json.clone();
    }
    let variations = vars.cloned().unwrap_or(Value::Null);
    let mut new = theme_json.clone();
    for (block_type, registered) in valid_variations {
        for variation_name in registered {
            let block_level = wp_array_get(
                &new,
                &["styles", "blocks", block_type, "variations", variation_name],
                Value::Array(vec![]),
            );
            let block_level = if block_level.is_null() {
                Value::Array(vec![])
            } else {
                block_level
            };
            let top_level = aget(&variations, variation_name)
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(Value::Array(vec![]));
            let merged = crate::arr::array_replace_recursive(&top_level, &block_level);
            if !php_empty(&merged) {
                wp_array_set(
                    &mut new,
                    &["styles", "blocks", block_type, "variations", variation_name],
                    merged,
                );
            }
        }
    }
    if let Some(styles) = aget_mut(&mut new, "styles") {
        aunset(styles, "variations");
    }
    new
}

/// `WP_Theme_JSON::do_opt_in_into_settings( &$context )`.
fn do_opt_in_into_settings(context: &mut Value) {
    for path in APPEARANCE_TOOLS_OPT_INS {
        if wp_array_get_ref(context, path).is_none() {
            wp_array_set(context, path, Value::Bool(true));
        }
    }
    aunset(context, "appearanceTools");
}

/// `WP_Theme_JSON::maybe_opt_in_into_settings( $theme_json )`.
fn maybe_opt_in_into_settings(theme_json: &Value) -> Value {
    let mut new = theme_json.clone();
    if wp_array_get_ref(&new, &["settings", "appearanceTools"]) == Some(&Value::Bool(true))
        && let Some(s) = aget_mut(&mut new, "settings")
    {
        do_opt_in_into_settings(s);
    }
    if let Some(blocks) = aget_mut(&mut new, "settings")
        .and_then(|s| aget_mut(s, "blocks"))
        .filter(|b| is_arr(b))
    {
        for k in keys(blocks) {
            if let Some(block) = aget_mut(blocks, &k)
                && aget(block, "appearanceTools") == Some(&Value::Bool(true))
            {
                do_opt_in_into_settings(block);
            }
        }
    }
    new
}

/// Node path helper: `$node['path']` as strings.
pub fn node_path(node: &Value) -> Vec<String> {
    aget(node, "path")
        .map(|p| values(p).into_iter().map(to_str).collect())
        .unwrap_or_default()
}

/// `WP_Theme_JSON::get_setting_nodes( $theme_json, $selectors )`.
pub fn get_setting_nodes(theme_json: &Value, selectors: Option<&Value>) -> Vec<Value> {
    let mut nodes = Vec::new();
    if !isset(aget(theme_json, "settings")) {
        return nodes;
    }
    nodes.push(json!({"path": ["settings"], "selector": ROOT_CSS_PROPERTIES_SELECTOR}));
    let Some(blocks) =
        wp_array_get_ref(theme_json, &["settings", "blocks"]).filter(|v| !v.is_null())
    else {
        return nodes;
    };
    let empty = Value::Array(vec![]);
    let selectors = selectors.unwrap_or(&empty);
    for name in keys(blocks) {
        let selector = wp_array_get_ref(selectors, &[name.as_str(), "selector"])
            .cloned()
            .unwrap_or(Value::Null);
        let feature = wp_array_get_ref(selectors, &[name.as_str(), "selectors"])
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        nodes.push(json!({"path": ["settings", "blocks", name], "selector": selector, "selectors": feature}));
    }
    nodes
}

fn preset_path(node_path: &[String], preset: &PresetMetadata) -> Vec<String> {
    let mut p = node_path.to_vec();
    p.extend(preset.path.iter().map(|s| s.to_string()));
    p
}

// ---------------------------------------------------------------------------------------
// Spacing sizes
// ---------------------------------------------------------------------------------------

fn is_int_zero(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.as_i64() == Some(0))
}

/// `WP_Theme_JSON::compute_spacing_sizes( $spacing_scale )`.
pub fn compute_spacing_sizes(scale: &Value) -> Value {
    let g = |k: &str| aget(scale, k).filter(|v| !v.is_null());
    let (Some(steps), Some(medium), Some(unit), Some(operator), Some(increment)) = (
        g("steps"),
        g("mediumStep"),
        g("unit"),
        g("operator"),
        g("increment"),
    ) else {
        return Value::Array(vec![]);
    };
    let op = operator.as_str().unwrap_or("");
    if !is_numeric(steps)
        || is_int_zero(steps)
        || !is_numeric(medium)
        || (op != "+" && op != "*")
        || !is_numeric(increment)
    {
        return Value::Array(vec![]);
    }
    let unit_s = to_str(unit);
    let unit = if unit_s == "%" {
        "%".to_string()
    } else {
        crate::util::sanitize_title(&unit_s)
    };
    let steps = to_f64(steps);
    let increment = to_f64(increment);
    let medium_f = to_f64(medium);
    let mut current = medium_f;
    let mid = crate::arr::php_round(steps / 2.0, 0);
    let mut x_small: Option<i64> = None;
    let mut below: Vec<Value> = Vec::new();
    let mut slug: i64 = 40;
    let mut remainder = 0.0;
    let fmt = |v: f64| crate::arr::php_float_to_string(crate::arr::php_round(v, 2));
    let mut b = mid - 1.0;
    while steps > 1.0 && slug > 0 && b > 0.0 {
        if op == "+" {
            current -= increment;
        } else if increment > 1.0 {
            current /= increment;
        } else {
            current *= increment;
        }
        if current <= 0.0 {
            remainder = b;
            break;
        }
        let name = if b == mid - 1.0 {
            "Small".to_string()
        } else {
            format!(
                "{}X-Small",
                x_small.map(|n| n.to_string()).unwrap_or_default()
            )
        };
        below.push(json!({"name": name, "slug": slug.to_string(), "size": format!("{}{unit}", fmt(current))}));
        if b == mid - 2.0 {
            x_small = Some(2);
        }
        if b < mid - 2.0 {
            x_small = Some(x_small.unwrap_or(0) + 1);
        }
        slug -= 10;
        b -= 1.0;
    }
    below.reverse();
    below
        .push(json!({"name": "Medium", "slug": "50", "size": format!("{}{unit}", to_str(medium))}));
    let mut current = medium_f;
    let mut x_large: Option<i64> = None;
    let mut slug: i64 = 60;
    let steps_above = (steps - mid) + remainder;
    let mut i = 0.0;
    while i < steps_above {
        current = if op == "+" {
            current + increment
        } else if increment >= 1.0 {
            current * increment
        } else {
            current / increment
        };
        let name = if i == 0.0 {
            "Large".to_string()
        } else {
            format!(
                "{}X-Large",
                x_large.map(|n| n.to_string()).unwrap_or_default()
            )
        };
        below.push(json!({"name": name, "slug": slug.to_string(), "size": format!("{}{unit}", fmt(current))}));
        if i == 1.0 {
            x_large = Some(2);
        }
        if i > 1.0 {
            x_large = Some(x_large.unwrap_or(0) + 1);
        }
        slug += 10;
        i += 1.0;
    }
    Value::Array(below)
}

/// `WP_Theme_JSON::merge_spacing_sizes( $base, $incoming )`.
fn merge_spacing_sizes(base: &Value, incoming: &Value) -> Value {
    if php_empty(base) {
        return incoming.clone();
    }
    let mut merged: IndexMap<String, Value> = IndexMap::new();
    for item in values(base).into_iter().chain(values(incoming)) {
        let slug = aget(item, "slug").map(to_str).unwrap_or_default();
        merged.insert(slug, item.clone());
    }
    let mut items: Vec<(String, Value)> = merged.into_iter().collect();
    items.sort_by(|(a, _), (b, _)| {
        rf_core::php::floatval(a)
            .partial_cmp(&rf_core::php::floatval(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Value::Array(items.into_iter().map(|(_, v)| v).collect())
}

// ---------------------------------------------------------------------------------------
// The class
// ---------------------------------------------------------------------------------------

impl Default for ThemeJson {
    fn default() -> Self {
        ThemeJson {
            theme_json: json!({"version": LATEST_SCHEMA}),
        }
    }
}

impl ThemeJson {
    /// `new WP_Theme_JSON( $theme_json, $origin )`.
    pub fn new(ctx: &Ctx, theme_json: &Value, origin: &str) -> Self {
        let origin = if VALID_ORIGINS.contains(&origin) {
            origin
        } else {
            "theme"
        };
        let mut tj = crate::schema::migrate(theme_json, origin);
        let meta = get_blocks_metadata(ctx);
        let valid_block_names = keys(&meta);
        let valid_variations = get_valid_block_style_variations(&meta);
        tj = unwrap_shared_block_style_variations(&tj, &valid_variations);
        tj = sanitize(&tj, &valid_block_names, &valid_variations);
        tj = maybe_opt_in_into_settings(&tj);

        for node in get_setting_nodes(&tj, None) {
            let np = node_path(&node);
            for pm in PRESETS_METADATA {
                let path = preset_path(&np, pm);
                if let Some(preset) = wp_array_get_ref(&tj, &path)
                    .filter(|v| !v.is_null())
                    .cloned()
                    && (isset(aget(&preset, "0")) || php_empty(&preset))
                {
                    let mut m = Map::new();
                    m.insert(origin.to_string(), preset);
                    wp_array_set(&mut tj, &path, Value::Object(m));
                }
            }
        }
        let scale_path = ["settings", "spacing", "spacingScale"];
        if let Some(scale) = wp_array_get_ref(&tj, &scale_path)
            .filter(|v| !v.is_null())
            .cloned()
            && !keys(&scale)
                .iter()
                .any(|k| VALID_ORIGINS.contains(&k.as_str()))
        {
            let mut m = Map::new();
            m.insert(origin.to_string(), scale);
            wp_array_set(&mut tj, &scale_path, Value::Object(m));
        }
        if let Some(scale) = wp_array_get_ref(&tj, &["settings", "spacing", "spacingScale", origin])
            .filter(|v| !v.is_null())
            .cloned()
        {
            let sizes_path = ["settings", "spacing", "spacingSizes", origin];
            let sizes = wp_array_get(&tj, &sizes_path, Value::Array(vec![]));
            let merged = merge_spacing_sizes(&compute_spacing_sizes(&scale), &sizes);
            wp_array_set(&mut tj, &sizes_path, merged);
        }
        ThemeJson { theme_json: tj }
    }

    /// Wraps an already-processed tree without sanitizing it (internal use, e.g.
    /// `WP_Theme_JSON_Data::get_theme_json()` round-trips).
    pub fn from_raw(theme_json: Value) -> Self {
        ThemeJson { theme_json }
    }

    /// `WP_Theme_JSON::get_raw_data()`.
    pub fn get_raw_data(&self) -> &Value {
        &self.theme_json
    }

    /// Mutable access to the raw tree (used by the resolver).
    pub fn raw_mut(&mut self) -> &mut Value {
        &mut self.theme_json
    }

    /// `WP_Theme_JSON::get_settings()`.
    pub fn get_settings(&self) -> Value {
        match aget(&self.theme_json, "settings") {
            Some(v) if !v.is_null() => v.clone(),
            _ => Value::Array(vec![]),
        }
    }

    /// `WP_Theme_JSON::get_patterns()`.
    pub fn get_patterns(&self) -> Value {
        match aget(&self.theme_json, "patterns") {
            Some(v) if is_arr(v) => v.clone(),
            _ => Value::Array(vec![]),
        }
    }

    /// `WP_Theme_JSON::get_custom_templates()`.
    pub fn get_custom_templates(&self) -> IndexMap<String, Value> {
        let mut out = IndexMap::new();
        let Some(items) = aget(&self.theme_json, "customTemplates").filter(|v| is_arr(v)) else {
            return out;
        };
        for item in values(items) {
            if let Some(name) = aget(item, "name").filter(|v| !v.is_null()) {
                let title = aget(item, "title")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or(json!(""));
                let post_types = aget(item, "postTypes")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or(json!(["page"]));
                out.insert(
                    to_str(name),
                    json!({"title": title, "postTypes": post_types}),
                );
            }
        }
        out
    }

    /// `WP_Theme_JSON::get_template_parts()`.
    pub fn get_template_parts(&self) -> IndexMap<String, Value> {
        let mut out = IndexMap::new();
        let Some(items) = aget(&self.theme_json, "templateParts").filter(|v| is_arr(v)) else {
            return out;
        };
        for item in values(items) {
            if let Some(name) = aget(item, "name").filter(|v| !v.is_null()) {
                let title = aget(item, "title")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or(json!(""));
                let area = aget(item, "area")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or(json!(""));
                out.insert(to_str(name), json!({"title": title, "area": area}));
            }
        }
        out
    }

    /// `WP_Theme_JSON::merge( $incoming )`.
    pub fn merge(&mut self, incoming: &ThemeJson) {
        let mut incoming_data = incoming.theme_json.clone();
        self.theme_json = crate::arr::array_replace_recursive(&self.theme_json, &incoming_data);

        // Recompute spacing sizes from the flattened spacing scale per origin.
        let mut flattened = Value::Array(vec![]);
        for origin in VALID_ORIGINS {
            let scale_path = ["settings", "spacing", "spacingScale", origin];
            let base_scale = wp_array_get(&self.theme_json, &scale_path, Value::Array(vec![]));
            flattened = crate::arr::array_replace(&flattened, &base_scale);
            let Some(scale) = wp_array_get_ref(&incoming_data, &scale_path)
                .filter(|v| !v.is_null())
                .cloned()
            else {
                continue;
            };
            flattened = crate::arr::array_replace(&flattened, &scale);
            let sizes_path = ["settings", "spacing", "spacingSizes", origin];
            let sizes = wp_array_get(&incoming_data, &sizes_path, Value::Array(vec![]));
            let merged = merge_spacing_sizes(&compute_spacing_sizes(&flattened), &sizes);
            wp_array_set(&mut incoming_data, &sizes_path, merged);
        }

        let nodes = get_setting_nodes(&incoming_data, None);
        let slugs_global = get_default_slugs(&self.theme_json, &["settings".to_string()]);
        for node in &nodes {
            let np = node_path(node);
            let mut units_path = np.clone();
            units_path.push("spacing".into());
            units_path.push("units".into());
            if let Some(content) = wp_array_get_ref(&incoming_data, &units_path)
                .filter(|v| !v.is_null())
                .cloned()
            {
                wp_array_set(&mut self.theme_json, &units_path, content);
            }
            for pm in PRESETS_METADATA {
                let prevent_override = match pm.prevent_override {
                    PreventOverride::Bool(b) => Value::Bool(b),
                    PreventOverride::Path(p) => {
                        let mut gp = vec!["settings".to_string()];
                        gp.extend(p.iter().map(|s| s.to_string()));
                        let global_value = wp_array_get(&self.theme_json, &gp, Value::Null);
                        let mut lp = np.clone();
                        lp.extend(p.iter().map(|s| s.to_string()));
                        wp_array_get(&self.theme_json, &lp, global_value)
                    }
                };
                let base_path = preset_path(&np, pm);
                for origin in VALID_ORIGINS {
                    let mut path = base_path.clone();
                    path.push(origin.to_string());
                    let Some(mut content) = wp_array_get_ref(&incoming_data, &path)
                        .filter(|v| !v.is_null())
                        .cloned()
                    else {
                        continue;
                    };
                    if *origin == "theme" && pm.use_default_names {
                        for (key, item) in entries(&content.clone()) {
                            if !isset(aget(item, "name")) {
                                let slug = aget(item, "slug").cloned().unwrap_or(Value::Null);
                                if let Some(name) = self.get_name_from_defaults(&slug, &base_path)
                                    && let Some(it) = aget_mut(&mut content, &key)
                                {
                                    aset(it, "name", name);
                                }
                            }
                        }
                    }
                    if *origin == "theme" && rf_core::php::truthy(&prevent_override) {
                        let slugs_node = get_default_slugs(&self.theme_json, &np);
                        let pg = wp_array_get(&slugs_global, pm.path, Value::Array(vec![]));
                        let pn = wp_array_get(&slugs_node, pm.path, Value::Array(vec![]));
                        let preset_slugs: Vec<Value> = values(&pg)
                            .into_iter()
                            .chain(values(&pn))
                            .cloned()
                            .collect();
                        content = filter_slugs(&content, &preset_slugs);
                    }
                    wp_array_set(&mut self.theme_json, &path, content);
                }
            }
        }

        let mut style_paths: Vec<Vec<String>> = css::get_block_node_paths(&self.theme_json);
        style_paths.push(vec!["styles".to_string()]);
        let bg = property_path("background-image").unwrap_or(&[]);
        for p in style_paths {
            let mut path = p.clone();
            path.extend(bg.iter().map(|s| s.to_string()));
            if let Some(content) = wp_array_get_ref(&incoming_data, &path)
                .filter(|v| !v.is_null())
                .cloned()
            {
                wp_array_set(&mut self.theme_json, &path, content);
            }
        }
    }

    /// `WP_Theme_JSON::get_name_from_defaults( $slug, $base_path )`.
    fn get_name_from_defaults(&self, slug: &Value, base_path: &[String]) -> Option<Value> {
        let mut path = base_path.to_vec();
        path.push("default".into());
        let default_content = wp_array_get(&self.theme_json, &path, Value::Null);
        if !rf_core::php::truthy(&default_content) {
            return None;
        }
        for item in values(&default_content) {
            if aget(item, "slug") == Some(slug) {
                return Some(aget(item, "name").cloned().unwrap_or(Value::Null));
            }
        }
        None
    }

    /// `WP_Theme_JSON::get_data()`: the tree as a theme.json file would contain it.
    pub fn get_data(&self) -> Value {
        let mut output = self.theme_json.clone();
        let nodes = get_setting_nodes(&output, None);
        for node in &nodes {
            let np = node_path(node);
            for pm in PRESETS_METADATA {
                let path = preset_path(&np, pm);
                let Some(preset) = wp_array_get_ref(&output, &path)
                    .filter(|v| !v.is_null())
                    .cloned()
                else {
                    continue;
                };
                let mut items: IndexMap<String, Value> = IndexMap::new();
                for origin in ["theme", "custom"] {
                    if let Some(list) = aget(&preset, origin).filter(|v| !v.is_null()) {
                        for item in values(list) {
                            let slug = aget(item, "slug").map(to_str).unwrap_or_default();
                            let mut it = item.clone();
                            aunset(&mut it, "slug");
                            items.insert(slug, it);
                        }
                    }
                }
                let flattened: Vec<Value> = items
                    .into_iter()
                    .map(|(slug, value)| {
                        let mut m = Map::new();
                        m.insert("slug".into(), Value::String(slug));
                        for (k, v) in entries(&value) {
                            m.insert(k, v.clone());
                        }
                        Value::Object(m)
                    })
                    .collect();
                wp_array_set(&mut output, &path, Value::Array(flattened));
            }
        }
        for node in &nodes {
            let np = node_path(node);
            let all_set = APPEARANCE_TOOLS_OPT_INS.iter().all(|opt| {
                let mut fp = np.clone();
                fp.extend(opt.iter().map(|s| s.to_string()));
                wp_array_get_ref(&output, &fp).is_some()
            });
            if !all_set {
                continue;
            }
            let mut at = np.clone();
            at.push("appearanceTools".into());
            wp_array_set(&mut output, &at, Value::Bool(true));
            for opt in APPEARANCE_TOOLS_OPT_INS {
                let mut fp = np.clone();
                fp.extend(opt.iter().map(|s| s.to_string()));
                if wp_array_get_ref(&output, &fp) != Some(&Value::Bool(true)) {
                    continue;
                }
                let parent: Vec<String> = if np.len() == 1 && np[0] == "settings" {
                    vec!["settings".into(), opt[0].into()]
                } else if np.len() == 3 && np[0] == "settings" && np[1] == "blocks" {
                    vec![
                        "settings".into(),
                        "blocks".into(),
                        np[2].clone(),
                        opt[0].into(),
                    ]
                } else {
                    continue;
                };
                let mut full = parent.clone();
                full.push(opt[1].into());
                let refs: Vec<&str> = full.iter().map(String::as_str).collect();
                crate::arr::path_unset(&mut output, &refs);
                if wp_array_get_ref(&output, &parent).is_none_or(php_empty) {
                    let refs: Vec<&str> = parent.iter().map(String::as_str).collect();
                    crate::arr::path_unset(&mut output, &refs);
                }
            }
        }
        crate::arr::wp_recursive_ksort(&mut output);
        output
    }

    /// `WP_Theme_JSON::get_from_editor_settings( $settings )`.
    pub fn get_from_editor_settings(settings: &Value) -> Value {
        let mut ts = json!({"version": LATEST_SCHEMA, "settings": []});
        let s = |k: &str| aget(settings, k).filter(|v| !v.is_null());
        let not = |v: &Value| Value::Bool(!rf_core::php::truthy(v));
        if let Some(v) = s("disableCustomColors") {
            wp_array_set(&mut ts, &["settings", "color", "custom"], not(v));
        }
        if let Some(v) = s("disableCustomGradients") {
            wp_array_set(&mut ts, &["settings", "color", "customGradient"], not(v));
        }
        if let Some(v) = s("disableCustomFontSizes") {
            wp_array_set(
                &mut ts,
                &["settings", "typography", "customFontSize"],
                not(v),
            );
        }
        if let Some(v) = s("enableCustomLineHeight") {
            wp_array_set(
                &mut ts,
                &["settings", "typography", "lineHeight"],
                v.clone(),
            );
        }
        if let Some(v) = s("enableCustomUnits") {
            let units = if *v == Value::Bool(true) {
                json!(["px", "em", "rem", "vh", "vw", "%"])
            } else {
                v.clone()
            };
            wp_array_set(&mut ts, &["settings", "spacing", "units"], units);
        }
        if let Some(v) = s("colors") {
            wp_array_set(&mut ts, &["settings", "color", "palette"], v.clone());
        }
        if let Some(v) = s("gradients") {
            wp_array_set(&mut ts, &["settings", "color", "gradients"], v.clone());
        }
        if let Some(v) = s("fontSizes") {
            let mut fs = v.clone();
            for (k, item) in entries(v) {
                if let Some(size) = aget(item, "size").filter(|x| is_numeric(x)) {
                    let px = format!("{}px", to_str(size));
                    if let Some(it) = aget_mut(&mut fs, &k) {
                        aset(it, "size", Value::String(px));
                    }
                }
            }
            wp_array_set(&mut ts, &["settings", "typography", "fontSizes"], fs);
        }
        if let Some(v) = s("enableCustomSpacing") {
            wp_array_set(&mut ts, &["settings", "spacing", "padding"], v.clone());
        }
        if let Some(v) = s("spacingSizes") {
            wp_array_set(&mut ts, &["settings", "spacing", "spacingSizes"], v.clone());
        }
        ts
    }

    /// `WP_Theme_JSON::get_element_class_name( $element )`.
    pub fn get_element_class_name(element: &str) -> &'static str {
        EXPERIMENTAL_ELEMENT_CLASS_NAMES
            .iter()
            .find(|(e, _)| *e == element)
            .map(|(_, c)| *c)
            .unwrap_or("")
    }

    /// `WP_Theme_JSON::scope_selector( $scope, $selector )`.
    pub fn scope_selector(scope: &str, selector: &str) -> String {
        scope_selector(scope, selector)
    }

    /// `WP_Theme_JSON::resolve_variables( $theme_json )`: replaces preset/custom CSS
    /// variables in styles with their values.
    pub fn resolve_variables(ctx: &Ctx, mut theme_json: ThemeJson) -> ThemeJson {
        let settings = theme_json.get_settings();
        let styles = aget(&theme_json.theme_json, "styles")
            .cloned()
            .unwrap_or(Value::Null);
        let mut vars: HashMap<String, Value> = HashMap::new();
        for d in css::compute_preset_vars(ctx, &settings, VALID_ORIGINS)
            .into_iter()
            .chain(css::compute_theme_vars(&settings))
        {
            vars.insert(format!("var({})", d.name), d.value);
        }
        let resolved = if is_arr(&styles) {
            convert_variables_to_value(&styles, &vars)
        } else {
            Value::Null
        };
        aset(&mut theme_json.theme_json, "styles", resolved);
        theme_json
    }

    /// `WP_Theme_JSON::get_svg_filters( $origins )`.
    pub fn get_svg_filters(&self, ctx: &Ctx, origins: &[&str]) -> String {
        let meta = get_blocks_metadata(ctx);
        let mut filters = String::new();
        for node in get_setting_nodes(&self.theme_json, Some(&meta)) {
            let n = wp_array_get(&self.theme_json, &node_path(&node), Value::Array(vec![]));
            let Some(duotone) =
                wp_array_get_ref(&n, &["color", "duotone"]).filter(|v| !php_empty(v))
            else {
                continue;
            };
            for origin in origins {
                if let Some(list) = aget(duotone, origin).filter(|v| !v.is_null()) {
                    for preset in values(list) {
                        filters.push_str(&crate::duotone::get_filter_svg_from_preset(preset));
                    }
                }
            }
        }
        filters
    }

    /// `WP_Theme_JSON::remove_insecure_properties( $theme_json, $origin )`.
    pub fn remove_insecure_properties(ctx: &Ctx, theme_json: &Value, origin: &str) -> Value {
        let origin = if VALID_ORIGINS.contains(&origin) {
            origin
        } else {
            "theme"
        };
        let mut sanitized = Value::Array(vec![]);
        let tj = crate::schema::migrate(theme_json, origin);
        let meta = get_blocks_metadata(ctx);
        let valid_block_names = keys(&meta);
        let valid_variations = get_valid_block_style_variations(&meta);
        let mut tj = sanitize(&tj, &valid_block_names, &valid_variations);
        let style_nodes = css::get_style_nodes(
            ctx,
            &tj,
            &meta,
            &css::StyleNodeOptions {
                include_block_style_variations: true,
                ..Default::default()
            },
        );
        let rmq =
            get_viewport_media_queries(wp_array_get_ref(&tj, &["settings", "viewport"]), false);
        let bps: Vec<String> = rmq.keys().cloned().collect();
        let can_edit_css = || current_user_can(ctx, "edit_css");
        for metadata in &style_nodes {
            let path = node_path(metadata);
            let input = wp_array_get(&tj, &path, Value::Array(vec![]));
            if php_empty(&input) {
                continue;
            }
            let block_name = if path.iter().any(|p| p == "blocks") {
                path.get(2).cloned()
            } else {
                None
            };
            let mut output = if isset(aget(&input, "css")) && can_edit_css() {
                input.clone()
            } else {
                remove_insecure_styles(ctx, &input)
            };
            let current_element = path.last().cloned().unwrap_or_default();
            if let Some(pseudos) = valid_element_pseudo_selectors(&current_element) {
                for ps in pseudos {
                    if let Some(pi) = aget(&input, ps).filter(|v| !v.is_null()) {
                        aset(&mut output, ps, remove_insecure_styles(ctx, pi));
                    }
                }
            }
            for bp in &bps {
                let Some(bi) = aget(&input, bp).filter(|v| !v.is_null()) else {
                    continue;
                };
                let mut bo = remove_insecure_styles(ctx, bi);
                if let Some(e) = aget(bi, "elements").filter(|v| !v.is_null()) {
                    aset(
                        &mut bo,
                        "elements",
                        remove_insecure_element_styles(ctx, e, Some(&bps)),
                    );
                }
                if let Some(b) = aget(bi, "blocks").filter(|v| !v.is_null()) {
                    aset(
                        &mut bo,
                        "blocks",
                        remove_insecure_inner_block_styles(ctx, b, Some(&bps)),
                    );
                }
                if let Some(pseudos) = block_name.as_deref().and_then(valid_block_pseudo_selectors)
                {
                    for ps in pseudos {
                        if let Some(pi) = aget(bi, ps).filter(|v| !v.is_null()) {
                            aset(&mut bo, ps, remove_insecure_styles(ctx, pi));
                        }
                    }
                }
                if let Some(c) = aget(bi, "css").filter(|v| !v.is_null())
                    && can_edit_css()
                {
                    aset(&mut bo, "css", c.clone());
                }
                aset(&mut output, bp, bo);
            }
            if !php_empty(&output) {
                wp_array_set(&mut sanitized, &path, output);
            }
            if let Some(vars) = aget(metadata, "variations").filter(|v| !v.is_null()) {
                for variation in values(vars) {
                    let vpath = node_path(variation);
                    let vi = wp_array_get(&tj, &vpath, Value::Array(vec![]));
                    if php_empty(&vi) {
                        continue;
                    }
                    let mut vo = remove_insecure_styles(ctx, &vi);
                    if let Some(b) = aget(&vi, "blocks").filter(|v| !v.is_null()) {
                        aset(
                            &mut vo,
                            "blocks",
                            remove_insecure_inner_block_styles(ctx, b, Some(&bps)),
                        );
                    }
                    if let Some(e) = aget(&vi, "elements").filter(|v| !v.is_null()) {
                        aset(
                            &mut vo,
                            "elements",
                            remove_insecure_element_styles(ctx, e, Some(&bps)),
                        );
                    }
                    for bp in &bps {
                        let Some(bi) = aget(&vi, bp).filter(|v| !v.is_null()) else {
                            continue;
                        };
                        let mut bo = remove_insecure_styles(ctx, bi);
                        if let Some(e) = aget(bi, "elements").filter(|v| !v.is_null()) {
                            aset(
                                &mut bo,
                                "elements",
                                remove_insecure_element_styles(ctx, e, Some(&bps)),
                            );
                        }
                        if let Some(b) = aget(bi, "blocks").filter(|v| !v.is_null()) {
                            aset(
                                &mut bo,
                                "blocks",
                                remove_insecure_inner_block_styles(ctx, b, Some(&bps)),
                            );
                        }
                        if let Some(pseudos) =
                            block_name.as_deref().and_then(valid_block_pseudo_selectors)
                        {
                            for ps in pseudos {
                                if let Some(pi) = aget(bi, ps).filter(|v| !v.is_null()) {
                                    aset(&mut bo, ps, remove_insecure_styles(ctx, pi));
                                }
                            }
                        }
                        if let Some(c) = aget(bi, "css").filter(|v| !v.is_null())
                            && can_edit_css()
                        {
                            aset(&mut bo, "css", c.clone());
                        }
                        aset(&mut vo, bp, bo);
                    }
                    if !php_empty(&vo) {
                        wp_array_set(&mut sanitized, &vpath, vo);
                    }
                }
            }
        }
        for metadata in get_setting_nodes(&tj, None) {
            let path = node_path(&metadata);
            let input = wp_array_get(&tj, &path, Value::Array(vec![]));
            if php_empty(&input) {
                continue;
            }
            let output =
                remove_insecure_settings(ctx, &input, path.len() == 1 && path[0] == "settings");
            if !php_empty(&output) {
                wp_array_set(&mut sanitized, &path, output);
            }
        }
        for key in ["styles", "settings"] {
            match aget(&sanitized, key).filter(|v| !php_empty(v)).cloned() {
                Some(v) => aset(&mut tj, key, v),
                None => aunset(&mut tj, key),
            }
        }
        tj
    }
}

/// `WP_Theme_JSON::get_default_slugs( $data, $node_path )`.
fn get_default_slugs(data: &Value, node_path: &[String]) -> Value {
    let mut slugs = Value::Array(vec![]);
    for pm in PRESETS_METADATA {
        let mut path = preset_path(node_path, pm);
        path.push("default".into());
        let Some(preset) = wp_array_get_ref(data, &path).filter(|v| !v.is_null()) else {
            continue;
        };
        let list: Vec<Value> = values(preset)
            .into_iter()
            .filter_map(|item| aget(item, "slug").filter(|v| !v.is_null()).cloned())
            .collect();
        wp_array_set(&mut slugs, pm.path, Value::Array(list));
    }
    slugs
}

/// `WP_Theme_JSON::filter_slugs( $node, $slugs )`.
fn filter_slugs(node: &Value, slugs: &[Value]) -> Value {
    if slugs.is_empty() {
        return node.clone();
    }
    Value::Array(
        values(node)
            .into_iter()
            .filter(|v| {
                aget(v, "slug")
                    .filter(|s| !s.is_null())
                    .is_some_and(|s| !slugs.contains(s))
            })
            .cloned()
            .collect(),
    )
}

/// `WP_Theme_JSON::remove_insecure_element_styles( $elements, $responsive_media_queries )`.
fn remove_insecure_element_styles(ctx: &Ctx, elements: &Value, bps: Option<&[String]>) -> Value {
    let mut out = Map::new();
    for (name, _) in ELEMENTS {
        let Some(input) = aget(elements, name).filter(|v| rf_core::php::truthy(v)) else {
            continue;
        };
        let mut eo = remove_insecure_styles(ctx, input);
        if let Some(pseudos) = valid_element_pseudo_selectors(name) {
            for ps in pseudos {
                if let Some(pi) = aget(input, ps).filter(|v| !v.is_null()) {
                    aset(&mut eo, ps, remove_insecure_styles(ctx, pi));
                }
            }
        }
        if let Some(bps) = bps {
            for bp in bps {
                let Some(bi) = aget(input, bp).filter(|v| !v.is_null()) else {
                    continue;
                };
                let mut bo = remove_insecure_styles(ctx, bi);
                if let Some(pseudos) = valid_element_pseudo_selectors(name) {
                    for ps in pseudos {
                        if let Some(pi) = aget(bi, ps).filter(|v| !v.is_null()) {
                            aset(&mut bo, ps, remove_insecure_styles(ctx, pi));
                        }
                    }
                }
                aset(&mut eo, bp, bo);
            }
        }
        out.insert(name.to_string(), eo);
    }
    Value::Object(out)
}

/// `WP_Theme_JSON::remove_insecure_inner_block_styles( $blocks, $responsive_media_queries )`.
fn remove_insecure_inner_block_styles(ctx: &Ctx, blocks: &Value, bps: Option<&[String]>) -> Value {
    let mut out = Map::new();
    for (block_type, input) in entries(blocks) {
        let mut bo = remove_insecure_styles(ctx, input);
        if let Some(e) = aget(input, "elements").filter(|v| !v.is_null()) {
            aset(
                &mut bo,
                "elements",
                remove_insecure_element_styles(ctx, e, bps),
            );
        }
        if let Some(bps) = bps {
            for bp in bps {
                let Some(bi) = aget(input, bp).filter(|v| !v.is_null()) else {
                    continue;
                };
                let mut bpo = remove_insecure_styles(ctx, bi);
                if let Some(pseudos) = valid_block_pseudo_selectors(&block_type) {
                    for ps in pseudos {
                        if let Some(pi) = aget(bi, ps).filter(|v| !v.is_null()) {
                            aset(&mut bpo, ps, remove_insecure_styles(ctx, pi));
                        }
                    }
                }
                aset(&mut bo, bp, bpo);
            }
        }
        out.insert(block_type, bo);
    }
    Value::Object(out)
}

/// `WP_Theme_JSON::preserve_valid_typed_settings()`.
fn preserve_valid_typed_settings(
    input: &Value,
    output: &mut Value,
    schema: &Value,
    path: &[String],
) {
    for (key, sv) in entries(schema) {
        let mut cp = path.to_vec();
        cp.push(key);
        if sv.is_boolean() {
            if let Some(v) = wp_array_get_ref(input, &cp).filter(|v| v.is_boolean()) {
                wp_array_set(output, &cp, v.clone());
            }
        } else if is_arr(sv) {
            preserve_valid_typed_settings(input, output, sv, &cp);
        }
    }
}

/// `WP_Theme_JSON::remove_insecure_settings( $input, $is_root )`.
fn remove_insecure_settings(ctx: &Ctx, input: &Value, is_root: bool) -> Value {
    let mut output = Value::Array(vec![]);
    for pm in PRESETS_METADATA {
        for origin in VALID_ORIGINS {
            let mut path: Vec<String> = pm.path.iter().map(|s| s.to_string()).collect();
            path.push(origin.to_string());
            let Some(presets) = wp_array_get_ref(input, &path).filter(|v| !v.is_null()) else {
                continue;
            };
            let mut escaped = Vec::new();
            for preset in values(presets) {
                let name_ok = match aget(preset, "name") {
                    Some(Value::String(n)) => {
                        rf_core::escape::esc_attr(&rf_core::escape::esc_html(n)) == *n
                    }
                    _ => false,
                };
                let slug_ok = match aget(preset, "slug") {
                    Some(Value::String(s)) => {
                        crate::util::sanitize_html_class(Some(ctx), s, "") == *s
                    }
                    _ => false,
                };
                if !(name_ok && slug_ok) {
                    continue;
                }
                let value = if let Some(v) = pm
                    .value_key
                    .and_then(|k| aget(preset, k))
                    .filter(|v| !v.is_null())
                {
                    v.clone()
                } else if pm.value_func == Some(PresetValueFunc::FontSize) {
                    crate::typography::wp_get_typography_font_size_value(
                        ctx,
                        preset,
                        &Value::Array(vec![]),
                    )
                } else {
                    Value::Null
                };
                if pm
                    .properties
                    .iter()
                    .all(|p| is_safe_css_declaration(ctx, p, &value))
                {
                    escaped.push(preset.clone());
                }
            }
            if !escaped.is_empty() {
                wp_array_set(&mut output, &path, Value::Array(escaped));
            }
        }
    }
    remove_indirect_properties(ctx, input, &mut output);
    preserve_valid_typed_settings(input, &mut output, &VALID_SETTINGS, &[]);
    if is_root && let Some(vp) = aget(input, "viewport") {
        aset(
            &mut output,
            "viewport",
            selectors::sanitize_viewport_settings_value(Some(vp)),
        );
    }
    output
}

/// `WP_Theme_JSON::remove_insecure_styles( $input )`.
fn remove_insecure_styles(ctx: &Ctx, input: &Value) -> Value {
    let mut output = Value::Array(vec![]);
    let decls = css::compute_style_properties(ctx, input, &Value::Array(vec![]), None, None, false);
    for d in decls {
        if is_safe_css_declaration(ctx, &d.name, &d.value)
            && let Some(path) = property_path(&d.name)
        {
            let v = wp_array_get(input, path, Value::Array(vec![]));
            if !is_arr(&v) {
                wp_array_set(&mut output, path, v);
            }
        }
    }
    remove_indirect_properties(ctx, input, &mut output);
    output
}

/// `WP_Theme_JSON::is_safe_css_declaration( $property_name, $property_value )`.
pub fn is_safe_css_declaration(ctx: &Ctx, property_name: &str, property_value: &Value) -> bool {
    let style = format!("{property_name}: {}", to_str(property_value));
    let filtered = rf_core::escape::esc_html(&crate::kses::safecss_filter_attr(Some(ctx), &style));
    !php_empty(&Value::String(crate::util::php_trim(&filtered).to_string()))
}

/// `WP_Theme_JSON::remove_indirect_properties( $input, &$output )`.
fn remove_indirect_properties(ctx: &Ctx, input: &Value, output: &mut Value) {
    for (property, paths) in INDIRECT_PROPERTIES_METADATA {
        for path in *paths {
            if let Some(Value::String(s)) = wp_array_get_ref(input, path)
                && is_safe_css_declaration(ctx, property, &Value::String(s.clone()))
            {
                wp_array_set(output, path, Value::String(s.clone()));
            }
        }
    }
}

static VAR_RE: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"var\(([^),]+)?,?\s?(\S+)?\)").unwrap());

/// `WP_Theme_JSON::convert_variables_to_value( $styles, $values )`.
fn convert_variables_to_value(styles: &Value, vars: &HashMap<String, Value>) -> Value {
    let mut out = styles.clone();
    for (key, style) in entries(styles) {
        if php_empty(style) {
            continue;
        }
        if is_arr(style) {
            aset(&mut out, &key, convert_variables_to_value(style, vars));
            continue;
        }
        let s = to_str(style);
        let caps: Vec<(String, String, String)> = VAR_RE
            .captures_iter(&s)
            .map(|c| {
                (
                    c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default(),
                    c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default(),
                    c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default(),
                )
            })
            .collect();
        if caps.is_empty() {
            continue;
        }
        let mut resolved = s.clone();
        for (rule, var_part, fallback) in caps {
            let key_in_values = format!("var({var_part})");
            let r1 = vars
                .get(&key_in_values)
                .filter(|v| !v.is_null())
                .map(to_str)
                .unwrap_or_else(|| rule.clone());
            if !rule.is_empty() {
                resolved = resolved.replace(&rule, &r1);
            }
            if !fallback.is_empty() {
                let r2 = vars
                    .get(&fallback)
                    .filter(|v| !v.is_null())
                    .map(to_str)
                    .unwrap_or_else(|| fallback.clone());
                resolved = resolved.replace(&fallback, &r2);
            }
        }
        aset(&mut out, &key, Value::String(resolved));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_sizes() {
        let s = compute_spacing_sizes(
            &json!({"steps": 7, "mediumStep": 1.5, "unit": "rem", "operator": "*", "increment": 1.5}),
        );
        let names: Vec<String> = values(&s)
            .iter()
            .map(|v| to_str(aget(v, "name").unwrap()))
            .collect();
        assert_eq!(
            names,
            vec![
                "2X-Small", "X-Small", "Small", "Medium", "Large", "X-Large", "2X-Large"
            ]
        );
        let sizes: Vec<String> = values(&s)
            .iter()
            .map(|v| to_str(aget(v, "size").unwrap()))
            .collect();
        assert_eq!(
            sizes,
            vec![
                "0.44rem", "0.67rem", "1rem", "1.5rem", "2.25rem", "3.38rem", "5.06rem"
            ]
        );
        let slugs: Vec<String> = values(&s)
            .iter()
            .map(|v| to_str(aget(v, "slug").unwrap()))
            .collect();
        assert_eq!(slugs, vec!["20", "30", "40", "50", "60", "70", "80"]);
    }

    #[test]
    fn variables_resolve() {
        let mut vars = HashMap::new();
        vars.insert("var(--wp--preset--color--a)".to_string(), json!("#fff"));
        let out = convert_variables_to_value(
            &json!({"color": {"text": "var(--wp--preset--color--a)"}}),
            &vars,
        );
        assert_eq!(out, json!({"color": {"text": "#fff"}}));
    }
}
