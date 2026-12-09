//! Stylesheet generation of `WP_Theme_JSON`: `get_stylesheet()` and everything it calls.

use super::consts::*;
use super::selectors::{
    append_to_selector, get_block_style_variation_feature_selector, get_viewport_media_queries,
    scope_selector,
};
use super::{
    Decl, ThemeJson, get_blocks_metadata, get_setting_nodes, is_safe_css_declaration, node_path,
};
use crate::arr::{
    aget, aget_mut, aset, aunset, entries, is_arr, is_numeric, isset, keys, php_empty, to_str,
    values, wp_array_get, wp_array_get_ref,
};
use crate::util::{php_trim, wp_to_kebab_case};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Map, Value, json};

/// Options of `WP_Theme_JSON::get_stylesheet()` (`$options`).
#[derive(Debug, Clone, Default)]
pub struct GetStylesheetOptions {
    /// `scope`: selector to scope every rule to.
    pub scope: Option<String>,
    /// `root_selector`: replaces `body` for the root node.
    pub root_selector: Option<String>,
    /// `skip_root_layout_styles`.
    pub skip_root_layout_styles: bool,
    /// `include_block_style_variations`.
    pub include_block_style_variations: bool,
    /// `base_layout_styles`: only output base layout styles (classic themes).
    pub base_layout_styles: bool,
}

/// Options of `get_style_nodes()` / `get_block_nodes()`.
#[derive(Debug, Clone, Default)]
pub struct StyleNodeOptions {
    pub include_block_style_variations: bool,
    pub include_node_paths_only: bool,
}

/// Options of `get_layout_styles()`.
#[derive(Debug, Clone, Default)]
pub struct LayoutStyleOptions {
    pub node: Option<Value>,
    pub media_query: Option<String>,
    pub base_layout_styles: bool,
}

/// Feature selector → declarations.
pub type FeatureDecls = IndexMap<String, Vec<Decl>>;

// ---------------------------------------------------------------------------------------
// Static helpers
// ---------------------------------------------------------------------------------------

/// `WP_Theme_JSON::to_ruleset( $selector, $declarations )`.
pub fn to_ruleset(selector: &str, declarations: &[Decl]) -> String {
    if declarations.is_empty() {
        return String::new();
    }
    let mut block = String::new();
    for d in declarations {
        let v = match &d.value {
            Value::String(s) => s.clone(),
            Value::Number(_) => to_str(&d.value),
            _ => continue,
        };
        block.push_str(&d.name);
        block.push_str(": ");
        block.push_str(&v);
        block.push(';');
    }
    format!("{selector}{{{block}}}")
}

/// `WP_Theme_JSON::replace_slug_in_string( $input, $slug )`.
fn replace_slug_in_string(input: &str, slug: &str) -> String {
    input.replace("$slug", slug)
}

/// `WP_Theme_JSON::get_settings_values_by_slug( $settings, $preset_metadata, $origins )`.
pub fn get_settings_values_by_slug(
    ctx: &Ctx,
    settings: &Value,
    pm: &PresetMetadata,
    origins: &[&str],
) -> IndexMap<String, Value> {
    let per_origin = wp_array_get(settings, pm.path, Value::Array(vec![]));
    let mut result = IndexMap::new();
    for origin in origins {
        let Some(list) = aget(&per_origin, origin).filter(|v| !v.is_null()) else {
            continue;
        };
        for preset in values(list) {
            let slug = wp_to_kebab_case(&aget(preset, "slug").map(to_str).unwrap_or_default());
            let value = if let Some(v) = pm
                .value_key
                .and_then(|k| aget(preset, k))
                .filter(|v| !v.is_null())
            {
                v.clone()
            } else if pm.value_func == Some(PresetValueFunc::FontSize) {
                crate::typography::wp_get_typography_font_size_value(ctx, preset, settings)
            } else {
                continue;
            };
            result.insert(slug, value);
        }
    }
    result
}

/// `WP_Theme_JSON::get_settings_slugs( $settings, $preset_metadata, $origins )`.
pub fn get_settings_slugs(settings: &Value, pm: &PresetMetadata, origins: &[&str]) -> Vec<String> {
    let per_origin = wp_array_get(settings, pm.path, Value::Array(vec![]));
    let mut result: IndexMap<String, ()> = IndexMap::new();
    for origin in origins {
        let Some(list) = aget(&per_origin, origin).filter(|v| !v.is_null()) else {
            continue;
        };
        for preset in values(list) {
            result.insert(
                wp_to_kebab_case(&aget(preset, "slug").map(to_str).unwrap_or_default()),
                (),
            );
        }
    }
    result.into_keys().collect()
}

/// `WP_Theme_JSON::compute_preset_vars( $settings, $origins )`.
pub fn compute_preset_vars(ctx: &Ctx, settings: &Value, origins: &[&str]) -> Vec<Decl> {
    let mut out = Vec::new();
    for pm in PRESETS_METADATA {
        let Some(css_vars) = pm.css_vars else {
            continue;
        };
        for (slug, value) in get_settings_values_by_slug(ctx, settings, pm, origins) {
            out.push(Decl::new(replace_slug_in_string(css_vars, &slug), value));
        }
    }
    out
}

/// `WP_Theme_JSON::compute_theme_vars( $settings )`.
pub fn compute_theme_vars(settings: &Value) -> Vec<Decl> {
    let custom = aget(settings, "custom")
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    flatten_tree(&custom, "", "--")
        .into_iter()
        .map(|(k, v)| Decl::new(format!("--wp--custom--{k}"), v))
        .collect()
}

/// `WP_Theme_JSON::flatten_tree( $tree, $prefix, $token )`.
pub fn flatten_tree(tree: &Value, prefix: &str, token: &str) -> IndexMap<String, Value> {
    let mut result = IndexMap::new();
    for (property, value) in entries(tree) {
        let new_key = format!(
            "{prefix}{}",
            wp_to_kebab_case(&property).to_lowercase().replace('/', "-")
        );
        if is_arr(value) {
            for (k, v) in flatten_tree(value, &format!("{new_key}{token}"), token) {
                result.insert(k, v);
            }
        } else {
            result.insert(new_key, value.clone());
        }
    }
    result
}

/// `WP_Theme_JSON::compute_preset_classes( $settings, $selector, $origins )`.
pub fn compute_preset_classes(settings: &Value, selector: &str, origins: &[&str]) -> String {
    let selector = if selector == ROOT_BLOCK_SELECTOR || selector == ROOT_CSS_PROPERTIES_SELECTOR {
        ""
    } else {
        selector
    };
    let mut out = String::new();
    for pm in PRESETS_METADATA {
        if pm.classes.is_empty() {
            continue;
        }
        let slugs = get_settings_slugs(settings, pm, origins);
        for (class, property) in pm.classes {
            for slug in &slugs {
                let css_var = replace_slug_in_string(pm.css_vars.unwrap_or(""), slug);
                let class_name = replace_slug_in_string(class, slug);
                let new_selector = if selector.is_empty() {
                    class_name
                } else {
                    format!(":where({selector}){class_name}")
                };
                out.push_str(&to_ruleset(
                    &new_selector,
                    &[Decl::new(*property, format!("var({css_var}) !important"))],
                ));
            }
        }
    }
    out
}

/// `WP_Theme_JSON::get_property_value( $styles, $path, $theme_json )`.
pub fn get_property_value<S: AsRef<str>>(
    styles: &Value,
    path: &[S],
    theme_json: Option<&Value>,
) -> Value {
    let value = wp_array_get(styles, path, Value::String(String::new()));
    if value.is_null() || value == Value::String(String::new()) {
        return Value::String(String::new());
    }
    if is_arr(&value)
        && let Some(r) = aget(&value, "ref").filter(|v| !v.is_null())
    {
        let ref_path: Vec<String> = to_str(r).split('.').map(str::to_string).collect();
        let ref_value = theme_json
            .and_then(|t| wp_array_get_ref(t, &ref_path))
            .cloned()
            .unwrap_or(Value::Null);
        let ref_url = if is_arr(&ref_value) {
            aget(&ref_value, "url").cloned()
        } else {
            None
        };
        if !php_empty(&ref_value)
            && (ref_value.is_string() || matches!(ref_url, Some(Value::String(_))))
        {
            return ref_value;
        }
        if is_arr(&ref_value) && isset(aget(&ref_value, "ref")) {
            tracing::warn!(
                "theme.json uses a dynamic value pointing to another dynamic value, which is not supported"
            );
        }
    }
    value
}

/// `WP_Theme_JSON::compute_style_properties( $styles, $settings, $properties, $theme_json, $selector, $use_root_padding )`.
pub fn compute_style_properties(
    ctx: &Ctx,
    styles: &Value,
    settings: &Value,
    theme_json: Option<&Value>,
    selector: Option<&str>,
    use_root_padding: bool,
) -> Vec<Decl> {
    if php_empty(styles) {
        return Vec::new();
    }
    let mut decls: Vec<Decl> = Vec::new();
    let mut root_dupes: Vec<String> = Vec::new();
    const ROOT_PREFIX: &str = "--wp--style--root--";
    let is_root_selector = selector == Some(ROOT_BLOCK_SELECTOR);
    for (css_property, value_path) in PROPERTIES_METADATA {
        let is_root_style = css_property.starts_with(ROOT_PREFIX);
        if is_root_style && (!is_root_selector || !use_root_padding) {
            continue;
        }
        let mut value = get_property_value(styles, value_path, theme_json);
        if *css_property == "--wp--style--root--padding" && value.is_string() {
            continue;
        }
        if is_root_style && use_root_padding {
            root_dupes.push(css_property[ROOT_PREFIX.len()..].to_string());
        }
        if *css_property == "background-image" {
            let mut input = Map::new();
            if !php_empty(&value) {
                input.insert("backgroundImage".into(), value.clone());
            }
            if let Some(g) =
                wp_array_get_ref(styles, &["background", "gradient"]).filter(|v| !php_empty(v))
            {
                input.insert("gradient".into(), g.clone());
            }
            if !input.is_empty() {
                let out = crate::style_engine::wp_style_engine_get_styles(
                    ctx,
                    &json!({ "background": input }),
                    &Default::default(),
                );
                value = out
                    .declarations
                    .and_then(|d| d.get(*css_property).cloned())
                    .unwrap_or(Value::Null);
            }
        }
        if php_empty(&value)
            && !is_root_selector
            && wp_array_get_ref(styles, &["background", "backgroundImage", "id"])
                .is_some_and(|v| !php_empty(v))
        {
            if *css_property == "background-size" {
                value = json!("cover");
            }
            if *css_property == "background-position" {
                let size = wp_array_get_ref(styles, &["background", "backgroundSize"]);
                value = if size == Some(&json!("contain")) {
                    json!("50% 50%")
                } else {
                    Value::Null
                };
            }
        }
        let missing = php_empty(&value) && !is_numeric(&value);
        if missing || is_arr(&value) {
            continue;
        }
        if *css_property == "font-size" {
            value = crate::typography::wp_get_typography_font_size_value(
                ctx,
                &json!({ "size": value }),
                settings,
            );
        }
        if *css_property == "aspect-ratio" {
            decls.push(Decl::new("min-height", "unset"));
        }
        decls.push(Decl::new(*css_property, value));
    }
    for dupe in root_dupes {
        if let Some(i) = decls.iter().position(|d| d.name == dupe) {
            decls.remove(i);
        }
    }
    decls
}

/// `WP_Theme_JSON::process_blocks_custom_css( $css, $selector )`.
pub fn process_blocks_custom_css(css: &str, selector: &str) -> String {
    static PSEUDO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"([>+~\s]*::[a-zA-Z-]+)").unwrap());
    let mut out = String::new();
    if css.is_empty() || css == "0" {
        return out;
    }
    for part in css.split('&') {
        if part.is_empty() || part == "0" {
            continue;
        }
        if !part.contains('{') {
            out.push_str(&format!(
                ":root :where({}){{{}}}",
                php_trim(selector),
                php_trim(part)
            ));
            continue;
        }
        let stripped = part.replace('}', "");
        let pieces: Vec<&str> = stripped.split('{').collect();
        if pieces.len() != 2 {
            continue;
        }
        let mut nested = pieces[0].to_string();
        let css_value = pieces[1];
        let pseudo_part = PSEUDO_RE
            .captures(&nested)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        if !pseudo_part.is_empty() {
            nested = nested.replace(&pseudo_part, "");
        }
        let part_selector = if nested.starts_with(' ') {
            scope_selector(selector, &nested)
        } else {
            append_to_selector(selector, &nested)
        };
        out.push_str(&format!(
            ":root :where({part_selector}){pseudo_part}{{{}}}",
            php_trim(css_value)
        ));
    }
    out
}

/// `get_feature_selector()` helper of `get_css_variables()`.
fn get_feature_selector(feature_selectors: &Value, feature_key: &str, default: &str) -> String {
    match aget(feature_selectors, feature_key) {
        None | Some(Value::Null) => default.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(f) => match aget(f, "root") {
            Some(Value::String(s)) => s.clone(),
            _ => default.to_string(),
        },
    }
}

fn opt_str(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(v) => Some(to_str(v)),
    }
}

// ---------------------------------------------------------------------------------------
// Node collection
// ---------------------------------------------------------------------------------------

/// Paths returned by `get_block_nodes( ..., array( 'include_node_paths_only' => true ) )`.
pub fn get_block_node_paths(theme_json: &Value) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let Some(blocks) = wp_array_get_ref(theme_json, &["styles", "blocks"]).filter(|v| !v.is_null())
    else {
        return out;
    };
    let rmq = get_viewport_media_queries(
        wp_array_get_ref(theme_json, &["settings", "viewport"]),
        false,
    );
    for (name, block_node) in entries(blocks) {
        out.push(vec!["styles".into(), "blocks".into(), name.clone()]);
        for element in block_element_names(block_node, &rmq) {
            if isset(wp_array_get_ref(
                block_node,
                &["elements", element.as_str()],
            )) {
                out.push(vec![
                    "styles".into(),
                    "blocks".into(),
                    name.clone(),
                    "elements".into(),
                    element,
                ]);
            }
        }
    }
    out
}

fn block_element_names(block_node: &Value, rmq: &IndexMap<String, String>) -> Vec<String> {
    let mut names: Vec<String> = aget(block_node, "elements")
        .filter(|v| !v.is_null())
        .map(keys)
        .unwrap_or_default();
    for bp in rmq.keys() {
        if let Some(e) =
            wp_array_get_ref(block_node, &[bp.as_str(), "elements"]).filter(|v| !v.is_null())
        {
            for k in keys(e) {
                if !names.contains(&k) {
                    names.push(k);
                }
            }
        }
    }
    names
}

/// `WP_Theme_JSON::get_block_nodes( $theme_json, $selectors, $options )` (full mode).
pub fn get_block_nodes(
    ctx: &Ctx,
    theme_json: &Value,
    selectors: Option<&Value>,
    options: &StyleNodeOptions,
) -> Vec<Value> {
    if options.include_node_paths_only {
        // Only paths (with variations when requested).
        let mut nodes = Vec::new();
        let Some(blocks) =
            wp_array_get_ref(theme_json, &["styles", "blocks"]).filter(|v| !v.is_null())
        else {
            return nodes;
        };
        let rmq = get_viewport_media_queries(
            wp_array_get_ref(theme_json, &["settings", "viewport"]),
            false,
        );
        for (name, node) in entries(blocks) {
            let mut n = json!({"path": ["styles", "blocks", name]});
            if options.include_block_style_variations
                && let Some(vars) = aget(node, "variations").filter(|v| !v.is_null())
            {
                let vp: Vec<Value> = keys(vars)
                    .into_iter()
                    .map(|v| json!({"path": ["styles", "blocks", name, "variations", v]}))
                    .collect();
                if !vp.is_empty() {
                    aset(&mut n, "variations", Value::Array(vp));
                }
            }
            nodes.push(n);
            for element in block_element_names(node, &rmq) {
                if isset(wp_array_get_ref(node, &["elements", element.as_str()])) {
                    nodes.push(json!({"path": ["styles", "blocks", name, "elements", element]}));
                }
            }
        }
        return nodes;
    }
    let mut nodes = Vec::new();
    let Some(blocks) = wp_array_get_ref(theme_json, &["styles", "blocks"]).filter(|v| !v.is_null())
    else {
        return nodes;
    };
    let rmq = get_viewport_media_queries(
        wp_array_get_ref(theme_json, &["settings", "viewport"]),
        false,
    );
    let meta_holder;
    let selectors = match selectors.filter(|s| !php_empty(s)) {
        Some(s) => s,
        None => {
            meta_holder = get_blocks_metadata(ctx);
            &*meta_holder
        }
    };
    for (name, node) in entries(blocks) {
        let sel_meta = aget(selectors, &name).cloned().unwrap_or(Value::Null);
        let selector = aget(&sel_meta, "selector")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Null);
        let duotone = aget(&sel_meta, "duotone")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Null);
        let feature_selectors = aget(&sel_meta, "selectors")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Null);
        let elements = aget(&sel_meta, "elements")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        let mut variation_selectors = Vec::new();
        if options.include_block_style_variations
            && let Some(vars) = aget(node, "variations").filter(|v| !v.is_null())
        {
            for variation in keys(vars) {
                let vsel = wp_array_get_ref(&sel_meta, &["styleVariations", variation.as_str()])
                    .cloned()
                    .unwrap_or(Value::Null);
                variation_selectors.push(json!({"name": variation, "path": ["styles", "blocks", name, "variations", variation], "selector": vsel}));
            }
        }
        let variations = Value::Array(variation_selectors);
        let sel_str = opt_str(Some(&selector)).unwrap_or_default();
        nodes.push(json!({
            "name": name, "path": ["styles", "blocks", name], "selector": selector, "selectors": feature_selectors,
            "elements": elements, "duotone": duotone, "variations": variations, "css": selector
        }));
        for (bp, mq) in &rmq {
            if isset(aget(node, bp)) {
                nodes.push(json!({
                    "name": name, "path": ["styles", "blocks", name, bp], "media_query": mq, "selector": selector,
                    "selectors": feature_selectors, "elements": elements, "variations": variations, "css": selector
                }));
            }
        }
        if let Some(pseudos) = valid_block_pseudo_selectors(&name) {
            for pseudo in pseudos {
                let has_pseudo = isset(aget(node, pseudo));
                let has_responsive = rmq
                    .keys()
                    .any(|bp| isset(wp_array_get_ref(node, &[bp.as_str(), pseudo])));
                if !has_pseudo && !has_responsive {
                    continue;
                }
                let mut pfs = Map::new();
                for (feature, fsel) in entries(&feature_selectors) {
                    if is_arr(fsel) {
                        let mut sub = Map::new();
                        for (sf, ss) in entries(fsel) {
                            sub.insert(sf, Value::String(append_to_selector(&to_str(ss), pseudo)));
                        }
                        pfs.insert(feature, Value::Object(sub));
                    } else {
                        pfs.insert(
                            feature,
                            Value::String(append_to_selector(&to_str(fsel), pseudo)),
                        );
                    }
                }
                let pfs = if pfs.is_empty() {
                    Value::Array(vec![])
                } else {
                    Value::Object(pfs)
                };
                let psel = append_to_selector(&sel_str, pseudo);
                if has_pseudo {
                    nodes.push(json!({
                        "name": name, "path": ["styles", "blocks", name, pseudo], "selector": psel, "selectors": pfs,
                        "elements": elements, "duotone": duotone, "variations": variations, "css": psel
                    }));
                }
                for (bp, mq) in &rmq {
                    if isset(wp_array_get_ref(node, &[bp.as_str(), pseudo])) {
                        nodes.push(json!({
                            "name": name, "path": ["styles", "blocks", name, bp, pseudo], "media_query": mq, "selector": psel,
                            "selectors": pfs, "elements": elements, "variations": variations, "css": psel
                        }));
                    }
                }
            }
        }
        if let Some(states) = valid_block_custom_states(&name) {
            for state in states {
                let Some(state_sel) = wp_array_get_ref(&sel_meta, &["states", state])
                    .filter(|v| !v.is_null())
                    .cloned()
                else {
                    continue;
                };
                if !isset(aget(node, state)) {
                    continue;
                }
                nodes.push(json!({
                    "name": name, "path": ["styles", "blocks", name, state], "selector": state_sel, "selectors": feature_selectors,
                    "elements": elements, "duotone": duotone, "variations": variations, "css": state_sel
                }));
                if let Some(pseudos) = valid_block_pseudo_selectors(&name) {
                    for pseudo in pseudos {
                        if isset(wp_array_get_ref(node, &[state, pseudo])) {
                            let compound = append_to_selector(&to_str(&state_sel), pseudo);
                            nodes.push(json!({
                                "name": name, "path": ["styles", "blocks", name, state, pseudo], "selector": compound,
                                "selectors": feature_selectors, "elements": elements, "duotone": duotone, "variations": variations, "css": compound
                            }));
                        }
                    }
                }
            }
        }
        for element in block_element_names(node, &rmq) {
            let Some(esel) = wp_array_get_ref(&sel_meta, &["elements", element.as_str()])
                .filter(|v| !v.is_null())
                .map(to_str)
            else {
                continue;
            };
            if isset(wp_array_get_ref(node, &["elements", element.as_str()])) {
                nodes.push(json!({"path": ["styles", "blocks", name, "elements", element], "selector": esel}));
            }
            for (bp, mq) in &rmq {
                if isset(wp_array_get_ref(
                    node,
                    &[bp.as_str(), "elements", element.as_str()],
                )) {
                    nodes.push(json!({"path": ["styles", "blocks", name, bp, "elements", element], "selector": esel, "media_query": mq}));
                }
            }
            if let Some(pseudos) = valid_element_pseudo_selectors(&element) {
                for pseudo in pseudos {
                    if isset(wp_array_get_ref(
                        node,
                        &["elements", element.as_str(), pseudo],
                    )) {
                        nodes.push(json!({"path": ["styles", "blocks", name, "elements", element], "selector": append_to_selector(&esel, pseudo)}));
                    }
                    for (bp, mq) in &rmq {
                        if isset(wp_array_get_ref(
                            node,
                            &[bp.as_str(), "elements", element.as_str(), pseudo],
                        )) {
                            nodes.push(json!({
                                "path": ["styles", "blocks", name, bp, "elements", element], "selector": append_to_selector(&esel, pseudo), "media_query": mq
                            }));
                        }
                    }
                }
            }
        }
    }
    nodes
}

/// `WP_Theme_JSON::get_style_nodes( $theme_json, $selectors, $options )` (applies the
/// `wp_theme_json_get_style_nodes` filter when block nodes exist).
pub fn get_style_nodes(
    ctx: &Ctx,
    theme_json: &Value,
    selectors: &Value,
    options: &StyleNodeOptions,
) -> Vec<Value> {
    let mut nodes = Vec::new();
    if !isset(aget(theme_json, "styles")) {
        return nodes;
    }
    nodes.push(json!({"path": ["styles"], "selector": ROOT_BLOCK_SELECTOR}));
    if let Some(elements) =
        wp_array_get_ref(theme_json, &["styles", "elements"]).filter(|v| !v.is_null())
    {
        for (element, selector) in ELEMENTS {
            let Some(el) = aget(elements, element).filter(|v| !v.is_null()) else {
                continue;
            };
            nodes.push(json!({"path": ["styles", "elements", element], "selector": selector}));
            if let Some(pseudos) = valid_element_pseudo_selectors(element) {
                for pseudo in pseudos {
                    if isset(aget(el, pseudo)) {
                        nodes.push(json!({"path": ["styles", "elements", element], "selector": append_to_selector(selector, pseudo)}));
                    }
                }
            }
        }
    }
    if !isset(wp_array_get_ref(theme_json, &["styles", "blocks"])) {
        return nodes;
    }
    nodes.extend(get_block_nodes(ctx, theme_json, Some(selectors), options));
    let filtered = rf_core::hooks::apply_filters(
        ctx,
        "wp_theme_json_get_style_nodes",
        Value::Array(nodes),
        &[],
    );
    values(&filtered).into_iter().cloned().collect()
}

// ---------------------------------------------------------------------------------------
// Instance methods
// ---------------------------------------------------------------------------------------

fn pseudo_matches(selector: &str, pseudo: &str) -> bool {
    let mut from = 0;
    while let Some(p) = selector[from..].find(pseudo) {
        let end = from + p + pseudo.len();
        if !selector[end..].starts_with('-') {
            return true;
        }
        from = from + p + 1;
    }
    false
}

fn push_decls(map: &mut FeatureDecls, selector: String, new: Vec<Decl>) {
    match map.get_mut(&selector) {
        Some(v) => v.extend(new),
        None => {
            map.insert(selector, new);
        }
    }
}

impl ThemeJson {
    fn settings_ref(&self) -> Value {
        aget(&self.theme_json, "settings")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Array(vec![]))
    }

    fn use_root_padding(&self) -> bool {
        wp_array_get_ref(
            &self.theme_json,
            &["settings", "useRootPaddingAwareAlignments"],
        ) == Some(&Value::Bool(true))
    }

    /// `WP_Theme_JSON::get_stylesheet( $types, $origins, $options )`.
    ///
    /// `types` may contain `variables`, `styles`, `presets` and `custom-css`.
    pub fn get_stylesheet(
        &self,
        ctx: &Ctx,
        types: &[&str],
        origins: Option<&[&str]>,
        options: &GetStylesheetOptions,
    ) -> String {
        let origins = origins.unwrap_or(VALID_ORIGINS);
        let meta = get_blocks_metadata(ctx);
        let node_opts = StyleNodeOptions {
            include_block_style_variations: options.include_block_style_variations,
            include_node_paths_only: false,
        };
        let mut style_nodes = get_style_nodes(ctx, &self.theme_json, &meta, &node_opts);
        let mut setting_nodes = get_setting_nodes(&self.theme_json, Some(&meta));
        let is_body =
            |n: &Value| aget(n, "selector") == Some(&Value::String(ROOT_BLOCK_SELECTOR.into()));
        let root_style_key = style_nodes.iter().position(is_body);
        let root_settings_key = setting_nodes.iter().position(is_body);

        if let Some(scope) = options
            .scope
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "0")
        {
            for node in setting_nodes.iter_mut() {
                if let Some(sel) = aget(node, "selector").filter(|v| !v.is_null()).map(to_str) {
                    aset(node, "selector", Value::String(scope_selector(scope, &sel)));
                }
            }
            for node in style_nodes.iter_mut() {
                scope_style_node_selectors(scope, node);
            }
        }
        if let Some(rs) = options
            .root_selector
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "0")
        {
            if let Some(k) = root_settings_key {
                aset(
                    &mut setting_nodes[k],
                    "selector",
                    Value::String(rs.to_string()),
                );
            }
            if let Some(k) = root_style_key {
                aset(
                    &mut style_nodes[k],
                    "selector",
                    Value::String(rs.to_string()),
                );
            }
        }

        let mut stylesheet = String::new();
        if types.contains(&"variables") {
            stylesheet.push_str(&self.get_css_variables(ctx, &setting_nodes, origins));
        }
        if types.contains(&"styles") {
            if let Some(k) = root_style_key
                && !options.skip_root_layout_styles
            {
                let sel = aget(&style_nodes[k], "selector")
                    .map(to_str)
                    .unwrap_or_default();
                stylesheet.push_str(&self.get_root_layout_rules(
                    ctx,
                    &sel,
                    &style_nodes[k],
                    options.base_layout_styles,
                ));
            }
            stylesheet.push_str(&self.get_block_classes(ctx, &style_nodes));
        }
        if types.contains(&"presets") {
            stylesheet.push_str(&self.get_preset_classes(&setting_nodes, origins));
        }
        if types.contains(&"custom-css")
            && let Some(css) = wp_array_get_ref(&self.theme_json, &["styles", "css"])
        {
            stylesheet.push_str(&to_str(css));
        }
        stylesheet
    }

    /// `WP_Theme_JSON::get_custom_css()` (deprecated since 6.7).
    pub fn get_custom_css(&self, ctx: &Ctx) -> String {
        let mut stylesheet = wp_array_get_ref(&self.theme_json, &["styles", "css"])
            .filter(|v| !v.is_null())
            .map(to_str)
            .unwrap_or_default();
        if let Some(blocks) =
            wp_array_get_ref(&self.theme_json, &["styles", "blocks"]).filter(|v| !v.is_null())
        {
            let meta = get_blocks_metadata(ctx);
            for (name, node) in entries(blocks) {
                if let Some(css) = aget(node, "css").filter(|v| rf_core::php::truthy(v)) {
                    let selector = wp_array_get_ref(&meta, &[name.as_str(), "selector"])
                        .map(to_str)
                        .unwrap_or_default();
                    stylesheet.push_str(&process_blocks_custom_css(&to_str(css), &selector));
                }
            }
        }
        stylesheet
    }

    /// `WP_Theme_JSON::get_styles_block_nodes()`.
    pub fn get_styles_block_nodes(&self, ctx: &Ctx) -> Vec<Value> {
        get_block_nodes(ctx, &self.theme_json, None, &StyleNodeOptions::default())
    }

    /// `WP_Theme_JSON::get_block_classes( $style_nodes )`.
    pub fn get_block_classes(&self, ctx: &Ctx, style_nodes: &[Value]) -> String {
        let mut out = String::new();
        for metadata in style_nodes {
            if aget(metadata, "selector").is_none_or(Value::is_null) {
                continue;
            }
            out.push_str(&self.get_styles_for_block(ctx, metadata));
        }
        out
    }

    /// `WP_Theme_JSON::get_preset_classes( $setting_nodes, $origins )`.
    pub fn get_preset_classes(&self, setting_nodes: &[Value], origins: &[&str]) -> String {
        let mut out = String::new();
        for metadata in setting_nodes {
            let Some(selector) = aget(metadata, "selector")
                .filter(|v| !v.is_null())
                .map(to_str)
            else {
                continue;
            };
            let node = wp_array_get(&self.theme_json, &node_path(metadata), Value::Array(vec![]));
            out.push_str(&compute_preset_classes(&node, &selector, origins));
        }
        out
    }

    /// `WP_Theme_JSON::get_css_variables( $nodes, $origins )`.
    pub fn get_css_variables(&self, ctx: &Ctx, nodes: &[Value], origins: &[&str]) -> String {
        let mut out = String::new();
        for metadata in nodes {
            let Some(selector) = aget(metadata, "selector")
                .filter(|v| !v.is_null())
                .map(to_str)
            else {
                continue;
            };
            let feature_selectors = aget(metadata, "selectors")
                .cloned()
                .unwrap_or(Value::Array(vec![]));
            let node = wp_array_get(&self.theme_json, &node_path(metadata), Value::Array(vec![]));
            let mut by_selector: FeatureDecls = IndexMap::new();
            by_selector.insert(selector.clone(), Vec::new());
            for pm in PRESETS_METADATA {
                let Some(css_vars) = pm.css_vars else {
                    continue;
                };
                let values_by_slug = get_settings_values_by_slug(ctx, &node, pm, origins);
                if values_by_slug.is_empty() {
                    continue;
                }
                let target = get_feature_selector(&feature_selectors, pm.path[0], &selector);
                let entry = by_selector.entry(target).or_default();
                for (slug, value) in values_by_slug {
                    entry.push(Decl::new(replace_slug_in_string(css_vars, &slug), value));
                }
            }
            by_selector
                .get_mut(&selector)
                .expect("root")
                .extend(compute_theme_vars(&node));
            for (rule_selector, decls) in &by_selector {
                out.push_str(&to_ruleset(rule_selector, decls));
            }
        }
        out
    }

    /// `WP_Theme_JSON::get_feature_declarations_for_node( $metadata, &$node )`: computes the
    /// declarations of features with their own selectors and removes them from `node`.
    pub fn get_feature_declarations_for_node(
        &self,
        ctx: &Ctx,
        metadata: &Value,
        node: &mut Value,
    ) -> FeatureDecls {
        let mut decls: FeatureDecls = IndexMap::new();
        let Some(selectors) = aget(metadata, "selectors").filter(|v| !v.is_null()) else {
            return decls;
        };
        let settings = self.settings_ref();
        for (feature, feature_selectors) in entries(selectors) {
            if feature == "root" || feature == "css" || aget(node, &feature).is_none_or(php_empty) {
                continue;
            }
            if is_arr(feature_selectors) {
                for (sub, sub_sel) in entries(feature_selectors) {
                    if sub == "root"
                        || wp_array_get_ref(node, &[feature.as_str(), sub.as_str()])
                            .is_none_or(php_empty)
                    {
                        continue;
                    }
                    let sub_value = wp_array_get_ref(node, &[feature.as_str(), sub.as_str()])
                        .cloned()
                        .unwrap_or(Value::Null);
                    let mut inner = Map::new();
                    inner.insert(sub.clone(), sub_value);
                    let mut outer = Map::new();
                    outer.insert(feature.clone(), Value::Object(inner));
                    let new = compute_style_properties(
                        ctx,
                        &Value::Object(outer),
                        &settings,
                        Some(&self.theme_json),
                        None,
                        false,
                    );
                    push_decls(&mut decls, to_str(sub_sel), new);
                    if let Some(f) = aget_mut(node, &feature) {
                        aunset(f, &sub);
                    }
                }
            }
            let root_sel = match feature_selectors {
                Value::String(s) => Some(s.clone()),
                other => aget(other, "root")
                    .filter(|v| rf_core::php::truthy(v))
                    .map(to_str),
            };
            if let Some(fsel) = root_sel {
                let mut fnode = Map::new();
                fnode.insert(
                    feature.clone(),
                    aget(node, &feature).cloned().unwrap_or(Value::Null),
                );
                let new = compute_style_properties(
                    ctx,
                    &Value::Object(fnode),
                    &settings,
                    Some(&self.theme_json),
                    None,
                    false,
                );
                push_decls(&mut decls, fsel, new);
                aunset(node, &feature);
            }
        }
        decls
    }

    /// `WP_Theme_JSON::process_pseudo_selectors()`.
    #[allow(clippy::too_many_arguments)]
    fn process_pseudo_selectors(
        &self,
        ctx: &Ctx,
        node: &Value,
        base_selector: &str,
        settings: &Value,
        block_name: Option<&str>,
        block_metadata: &Value,
        style_variation: Option<&Value>,
    ) -> FeatureDecls {
        let mut out: FeatureDecls = IndexMap::new();
        let add = |out: &mut FeatureDecls, sel: String, d: Vec<Decl>| {
            if d.is_empty() {
                return;
            }
            push_decls(out, sel, d);
        };
        let Some(pseudos) = block_name.and_then(valid_block_pseudo_selectors) else {
            return out;
        };
        for pseudo in pseudos {
            let Some(pn) = aget(node, pseudo).filter(|v| !v.is_null()) else {
                continue;
            };
            let mut pseudo_node = pn.clone();
            if is_arr(block_metadata) {
                let fd =
                    self.get_feature_declarations_for_node(ctx, block_metadata, &mut pseudo_node);
                let fd = update_paragraph_text_indent_selector(fd, settings, block_name);
                let fd = update_button_width_declarations(fd, settings);
                for (fsel, d) in fd {
                    let target = match style_variation {
                        Some(sv) if is_arr(sv) => {
                            get_block_style_variation_feature_selector(sv, &fsel)
                        }
                        _ => fsel,
                    };
                    add(&mut out, append_to_selector(&target, pseudo), d);
                }
            }
            let combined = append_to_selector(base_selector, pseudo);
            let d = compute_style_properties(ctx, &pseudo_node, settings, None, None, false);
            add(&mut out, combined, d);
        }
        out
    }

    /// `WP_Theme_JSON::get_styles_for_block( $block_metadata )`.
    pub fn get_styles_for_block(&self, ctx: &Ctx, block_metadata: &Value) -> String {
        let path = node_path(block_metadata);
        let mut node = wp_array_get(&self.theme_json, &path, Value::Array(vec![]));
        let use_root_padding = self.use_root_padding();
        let selector = aget(block_metadata, "selector")
            .filter(|v| !v.is_null())
            .map(to_str)
            .unwrap_or_default();
        let settings = self.settings_ref();
        let mut feature_declarations =
            self.get_feature_declarations_for_node(ctx, block_metadata, &mut node);
        let is_root_selector = selector == ROOT_BLOCK_SELECTOR;
        let media_query = aget(block_metadata, "media_query")
            .filter(|v| !php_empty(v))
            .map(to_str);
        let rmq = get_viewport_media_queries(aget(&settings, "viewport"), false);
        let mut block_name = aget(block_metadata, "name")
            .filter(|v| !v.is_null())
            .map(to_str);
        feature_declarations = update_paragraph_text_indent_selector(
            feature_declarations,
            &settings,
            block_name.as_deref(),
        );
        let block_elements = aget(block_metadata, "elements")
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        feature_declarations = update_button_width_declarations(feature_declarations, &settings);

        let mut sv_decls: FeatureDecls = IndexMap::new();
        let mut sv_custom_css: IndexMap<String, String> = IndexMap::new();
        let mut sv_responsive_css: IndexMap<String, String> = IndexMap::new();
        let mut sv_responsive_pseudo_css: IndexMap<String, String> = IndexMap::new();
        let mut sv_layout_meta: IndexMap<String, (Value, Value)> = IndexMap::new();

        let variations = aget(block_metadata, "variations")
            .filter(|v| !php_empty(v))
            .cloned();
        if let (None, Some(variations)) = (&media_query, variations) {
            for style_variation in values(&variations) {
                let sv_selector = aget(style_variation, "selector")
                    .map(to_str)
                    .unwrap_or_default();
                let mut sv_node = wp_array_get(
                    &self.theme_json,
                    &node_path(style_variation),
                    Value::Array(vec![]),
                );
                let vd = self.get_feature_declarations_for_node(ctx, block_metadata, &mut sv_node);
                let vd =
                    update_paragraph_text_indent_selector(vd, &settings, block_name.as_deref());
                let vd = update_button_width_declarations(vd, &settings);
                for (cur, nd) in vd {
                    let combined =
                        get_block_style_variation_feature_selector(style_variation, &cur);
                    sv_decls.insert(combined, nd);
                }
                sv_decls.insert(
                    sv_selector.clone(),
                    compute_style_properties(
                        ctx,
                        &sv_node,
                        &settings,
                        Some(&self.theme_json),
                        None,
                        false,
                    ),
                );
                block_name = if isset(aget(block_metadata, "name")) {
                    aget(block_metadata, "name").map(to_str)
                } else if path.iter().any(|p| p == "blocks") && path.len() >= 3 {
                    path.get(2).cloned()
                } else {
                    None
                };
                let vp = self.process_pseudo_selectors(
                    ctx,
                    &sv_node,
                    &sv_selector,
                    &settings,
                    block_name.as_deref(),
                    block_metadata,
                    Some(style_variation),
                );
                for (k, v) in vp {
                    sv_decls.insert(k, v);
                }
                if let Some(css) = aget(&sv_node, "css").filter(|v| !v.is_null()) {
                    sv_custom_css.insert(
                        sv_selector.clone(),
                        process_blocks_custom_css(&to_str(css), &sv_selector),
                    );
                }
                if isset(wp_array_get_ref(&sv_node, &["spacing", "blockGap"])) {
                    let mut m = style_variation.clone();
                    let css_sel = aget(block_metadata, "css").map(to_str).unwrap_or_default();
                    aset(
                        &mut m,
                        "selector",
                        Value::String(format!("{sv_selector}{css_sel}")),
                    );
                    aset(
                        &mut m,
                        "name",
                        block_name.clone().map(Value::String).unwrap_or(Value::Null),
                    );
                    sv_layout_meta.insert(sv_selector.clone(), (m, sv_node.clone()));
                }
                let mut resp_css = String::new();
                let mut resp_pseudo_css = String::new();
                for (bp, bp_media) in &rmq {
                    let Some(bn) = aget(&sv_node, bp).filter(|v| !v.is_null()) else {
                        continue;
                    };
                    let mut bp_node = bn.clone();
                    let bfd =
                        self.get_feature_declarations_for_node(ctx, block_metadata, &mut bp_node);
                    let bfd = update_paragraph_text_indent_selector(
                        bfd,
                        &settings,
                        block_name.as_deref(),
                    );
                    let bfd = update_button_width_declarations(bfd, &settings);
                    for (fsel, fdecl) in bfd {
                        let combined =
                            get_block_style_variation_feature_selector(style_variation, &fsel);
                        let ruleset = to_ruleset(&format!(":root :where({combined})"), &fdecl);
                        resp_css.push_str(&format!("{bp_media}{{{ruleset}}}"));
                    }
                    let bdecls = compute_style_properties(
                        ctx,
                        &bp_node,
                        &settings,
                        Some(&self.theme_json),
                        None,
                        false,
                    );
                    if !bdecls.is_empty() {
                        let ruleset = to_ruleset(&format!(":root :where({sv_selector})"), &bdecls);
                        resp_css.push_str(&format!("{bp_media}{{{ruleset}}}"));
                    }
                    let bpd = self.process_pseudo_selectors(
                        ctx,
                        &bp_node,
                        &sv_selector,
                        &settings,
                        block_name.as_deref(),
                        block_metadata,
                        Some(style_variation),
                    );
                    for (ps, pd) in bpd {
                        if pd.is_empty() {
                            continue;
                        }
                        let ruleset = to_ruleset(&format!(":root :where({ps})"), &pd);
                        resp_pseudo_css.push_str(&format!("{bp_media}{{{ruleset}}}"));
                    }
                    if let Some(css) = aget(&bp_node, "css").filter(|v| !v.is_null()) {
                        let c = process_blocks_custom_css(&to_str(css), &sv_selector);
                        resp_css.push_str(&format!("{bp_media}{{{c}}}"));
                    }
                    if isset(wp_array_get_ref(&bp_node, &["spacing", "blockGap"])) {
                        let mut m = style_variation.clone();
                        let css_sel = aget(block_metadata, "css").map(to_str).unwrap_or_default();
                        aset(
                            &mut m,
                            "selector",
                            Value::String(format!("{sv_selector}{css_sel}")),
                        );
                        aset(
                            &mut m,
                            "name",
                            block_name.clone().map(Value::String).unwrap_or(Value::Null),
                        );
                        resp_css.push_str(&self.get_layout_styles(
                            ctx,
                            &m,
                            &LayoutStyleOptions {
                                node: Some(bp_node.clone()),
                                media_query: Some(bp_media.clone()),
                                base_layout_styles: false,
                            },
                        ));
                    }
                    if let Some(els) = aget(&bp_node, "elements").filter(|v| !v.is_null())
                        && !php_empty(&block_elements)
                    {
                        for (el_name, el_node) in entries(els) {
                            let Some(bes) =
                                aget(&block_elements, &el_name).filter(|v| !v.is_null())
                            else {
                                continue;
                            };
                            let ves = get_block_style_variation_feature_selector(
                                style_variation,
                                &to_str(bes),
                            );
                            let ed = compute_style_properties(
                                ctx,
                                el_node,
                                &settings,
                                Some(&self.theme_json),
                                None,
                                false,
                            );
                            if !ed.is_empty() {
                                let r = to_ruleset(&format!(":root :where({ves})"), &ed);
                                resp_css.push_str(&format!("{bp_media}{{{r}}}"));
                            }
                            if let Some(css) = aget(el_node, "css").filter(|v| !v.is_null()) {
                                let c = process_blocks_custom_css(&to_str(css), &ves);
                                resp_css.push_str(&format!("{bp_media}{{{c}}}"));
                            }
                            if let Some(pseudos) = valid_element_pseudo_selectors(&el_name) {
                                for pseudo in pseudos {
                                    let Some(pn) = aget(el_node, pseudo).filter(|v| !v.is_null())
                                    else {
                                        continue;
                                    };
                                    let pd = compute_style_properties(
                                        ctx,
                                        pn,
                                        &settings,
                                        Some(&self.theme_json),
                                        None,
                                        false,
                                    );
                                    if pd.is_empty() {
                                        continue;
                                    }
                                    let r = to_ruleset(
                                        &format!(
                                            ":root :where({})",
                                            append_to_selector(&ves, pseudo)
                                        ),
                                        &pd,
                                    );
                                    resp_pseudo_css.push_str(&format!("{bp_media}{{{r}}}"));
                                }
                            }
                        }
                    }
                }
                if !resp_css.is_empty() && resp_css != "0" {
                    sv_responsive_css.insert(sv_selector.clone(), resp_css);
                }
                if !resp_pseudo_css.is_empty() && resp_pseudo_css != "0" {
                    sv_responsive_pseudo_css.insert(sv_selector.clone(), resp_pseudo_css);
                }
            }
        }

        let is_processing_element = path.iter().any(|p| p == "elements");
        let current_element = if is_processing_element {
            path.last().cloned()
        } else {
            None
        };
        let allowed = current_element
            .as_deref()
            .and_then(valid_element_pseudo_selectors)
            .unwrap_or(&[]);
        let pseudo_selector = allowed
            .iter()
            .find(|p| pseudo_matches(&selector, p))
            .copied();
        let mut declarations = match pseudo_selector
            .and_then(|p| aget(&node, p).filter(|v| !v.is_null()).map(|n| (p, n)))
        {
            Some((_, pn)) => compute_style_properties(
                ctx,
                pn,
                &settings,
                Some(&self.theme_json),
                Some(&selector),
                use_root_padding,
            ),
            None => compute_style_properties(
                ctx,
                &node,
                &settings,
                Some(&self.theme_json),
                Some(&selector),
                use_root_padding,
            ),
        };

        let mut block_rules = String::new();
        let mut decls_duotone = Vec::new();
        let mut set_root_min_height = false;
        let mut kept = Vec::with_capacity(declarations.len());
        for d in declarations.drain(..) {
            if is_root_selector && (d.name == "background-image" || d.name == "background") {
                set_root_min_height = true;
            }
            if d.name == "filter" {
                if d.value != Value::String("unset".into()) {
                    decls_duotone.push(d);
                }
                continue;
            }
            kept.push(d);
        }
        let mut declarations = kept;
        if set_root_min_height {
            block_rules.push_str(&to_ruleset(
                "html",
                &[Decl::new(
                    "min-height",
                    "calc(100% - var(--wp-admin--admin-bar--height, 0px))",
                )],
            ));
        }
        if selector == ".wp-block-separator" {
            declarations = update_separator_declarations(declarations);
        }
        let element_only_selector = is_root_selector
            || current_element.as_deref().is_some_and(|ce| {
                element_selector(ce) == Some(selector.as_str())
                    && !EXPERIMENTAL_ELEMENT_CLASS_NAMES
                        .iter()
                        .any(|(e, _)| *e == ce)
            });
        let general_selector = if element_only_selector {
            selector.clone()
        } else {
            format!(":root :where({selector})")
        };
        block_rules.push_str(&to_ruleset(&general_selector, &declarations));

        if let Some(d) = aget(block_metadata, "duotone").filter(|v| !v.is_null())
            && !decls_duotone.is_empty()
        {
            block_rules.push_str(&to_ruleset(&to_str(d), &decls_duotone));
        }
        if !is_root_selector && aget(block_metadata, "name").is_some_and(|v| !php_empty(v)) {
            block_rules.push_str(&self.get_layout_styles(
                ctx,
                block_metadata,
                &LayoutStyleOptions::default(),
            ));
        }
        for (fsel, fd) in &feature_declarations {
            block_rules.push_str(&to_ruleset(&format!(":root :where({fsel})"), fd));
        }
        for (svsel, svd) in &sv_decls {
            block_rules.push_str(&to_ruleset(&format!(":root :where({svsel})"), svd));
            if let Some((m, n)) = sv_layout_meta.get(svsel) {
                block_rules.push_str(&self.get_layout_styles(
                    ctx,
                    m,
                    &LayoutStyleOptions {
                        node: Some(n.clone()),
                        ..Default::default()
                    },
                ));
            }
            if let Some(c) = sv_custom_css.get(svsel) {
                block_rules.push_str(c);
            }
            if let Some(c) = sv_responsive_css.get(svsel) {
                block_rules.push_str(c);
            }
        }
        for c in sv_responsive_pseudo_css.values() {
            block_rules.push_str(c);
        }
        if let Some(css) = aget(&node, "css").filter(|v| !v.is_null())
            && !is_root_selector
        {
            let mut fs = wp_array_get_ref(block_metadata, &["selectors", "css"])
                .cloned()
                .unwrap_or(Value::Null);
            if is_arr(&fs) {
                fs = aget(&fs, "root").cloned().unwrap_or(Value::Null);
            }
            let css_selector = match fs {
                Value::String(s) => s,
                _ => selector.clone(),
            };
            block_rules.push_str(&process_blocks_custom_css(&to_str(css), &css_selector));
        }
        if let Some(mq) = media_query
            && !block_rules.is_empty()
            && block_rules != "0"
        {
            block_rules = format!("{mq}{{{block_rules}}}");
        }
        block_rules
    }

    /// `WP_Theme_JSON::get_root_layout_rules( $selector, $block_metadata, $options )`.
    pub fn get_root_layout_rules(
        &self,
        ctx: &Ctx,
        selector: &str,
        block_metadata: &Value,
        base_layout_styles: bool,
    ) -> String {
        let _ = selector;
        let mut css = String::new();
        let settings = self.settings_ref();
        let use_root_padding = self.use_root_padding();
        let content =
            wp_array_get_ref(&settings, &["layout", "contentSize"]).filter(|v| !v.is_null());
        let wide = wp_array_get_ref(&settings, &["layout", "wideSize"]).filter(|v| !v.is_null());
        if content.is_some() || wide.is_some() {
            let cs = content.or(wide).cloned().unwrap_or(Value::Null);
            let cs = if is_safe_css_declaration(ctx, "max-width", &cs) {
                to_str(&cs)
            } else {
                "initial".into()
            };
            let ws = wide.or(content).cloned().unwrap_or(Value::Null);
            let ws = if is_safe_css_declaration(ctx, "max-width", &ws) {
                to_str(&ws)
            } else {
                "initial".into()
            };
            css.push_str(&format!(
                "{ROOT_CSS_PROPERTIES_SELECTOR} {{ --wp--style--global--content-size: {cs};"
            ));
            css.push_str(&format!("--wp--style--global--wide-size: {ws}; }}"));
        }
        css.push_str(":where(body) { margin: 0; }");
        if use_root_padding {
            css.push_str(".wp-site-blocks { padding-top: var(--wp--style--root--padding-top); padding-bottom: var(--wp--style--root--padding-bottom); }");
            css.push_str(".has-global-padding { padding-right: var(--wp--style--root--padding-right); padding-left: var(--wp--style--root--padding-left); }");
            css.push_str(".has-global-padding > .alignfull { margin-right: calc(var(--wp--style--root--padding-right) * -1); margin-left: calc(var(--wp--style--root--padding-left) * -1); }");
            css.push_str(".has-global-padding :where(:not(.alignfull.is-layout-flow) > .has-global-padding:not(.wp-block-block, .alignfull)) { padding-right: 0; padding-left: 0; }");
            css.push_str(".has-global-padding :where(:not(.alignfull.is-layout-flow) > .has-global-padding:not(.wp-block-block, .alignfull)) > .alignfull { margin-left: 0; margin-right: 0; }");
        }
        if !base_layout_styles {
            css.push_str(".wp-site-blocks > .alignleft { float: left; margin-right: 2em; }");
            css.push_str(".wp-site-blocks > .alignright { float: right; margin-left: 2em; }");
            css.push_str(".wp-site-blocks > .aligncenter { justify-content: center; margin-left: auto; margin-right: auto; }");
        }
        if isset(wp_array_get_ref(
            &self.theme_json,
            &["settings", "spacing", "blockGap"],
        )) {
            let gap = to_str(&get_property_value(
                &self.theme_json,
                &["styles", "spacing", "blockGap"],
                None,
            ));
            css.push_str(&format!(
                ":where(.wp-site-blocks) > * {{ margin-block-start: {gap}; margin-block-end: 0; }}"
            ));
            css.push_str(":where(.wp-site-blocks) > :first-child { margin-block-start: 0; }");
            css.push_str(":where(.wp-site-blocks) > :last-child { margin-block-end: 0; }");
            css.push_str(&format!(
                "{ROOT_CSS_PROPERTIES_SELECTOR} {{ --wp--style--block-gap: {gap}; }}"
            ));
        }
        css.push_str(&self.get_layout_styles(
            ctx,
            block_metadata,
            &LayoutStyleOptions {
                base_layout_styles,
                ..Default::default()
            },
        ));
        css
    }

    /// `WP_Theme_JSON::get_layout_styles( $block_metadata, $options )`.
    pub fn get_layout_styles(
        &self,
        ctx: &Ctx,
        block_metadata: &Value,
        options: &LayoutStyleOptions,
    ) -> String {
        let mut rules = String::new();
        if crate::theme_env::current_theme_supports(ctx, "disable-layout-styles") {
            return rules;
        }
        let types = crate::blocks::block_types(ctx);
        let mut block_type = None;
        if let Some(name) = aget(block_metadata, "name").filter(|v| !v.is_null()) {
            block_type = types.get(&to_str(name));
            if !crate::blocks::block_has_support(block_type, &["layout"], false)
                && !crate::blocks::block_has_support(block_type, &["__experimentalLayout"], false)
            {
                return rules;
            }
        }
        let selector = aget(block_metadata, "selector")
            .filter(|v| !v.is_null())
            .map(to_str)
            .unwrap_or_default();
        let has_gap_support = isset(wp_array_get_ref(
            &self.theme_json,
            &["settings", "spacing", "blockGap"],
        ));
        let has_fallback = !has_gap_support;
        let node = match &options.node {
            Some(n) => n.clone(),
            None => wp_array_get(
                &self.theme_json,
                &node_path(block_metadata),
                Value::Array(vec![]),
            ),
        };
        let defs = crate::layout::layout_definitions();
        static PATTERN: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^[a-zA-Z0-9\-\.,\ *+>:\(\)]*$").unwrap());
        let is_root = selector == ROOT_BLOCK_SELECTOR;
        if has_gap_support || has_fallback {
            let mut gap: Value;
            if !has_gap_support {
                gap = if is_root { json!("0.5em") } else { Value::Null };
                if let Some(bt) = block_type {
                    gap = wp_array_get_ref(
                        &bt.supports,
                        &["spacing", "blockGap", "__experimentalDefault"],
                    )
                    .cloned()
                    .unwrap_or(Value::Null);
                }
            } else {
                gap = get_property_value(&node, &["spacing", "blockGap"], None);
            }
            if is_arr(&gap) {
                if isset(aget(&gap, "top")) && isset(aget(&gap, "left")) {
                    let row = get_property_value(&node, &["spacing", "blockGap", "top"], None);
                    let col = get_property_value(&node, &["spacing", "blockGap", "left"], None);
                    gap = if row == col {
                        row
                    } else {
                        Value::String(format!("{} {}", to_str(&row), to_str(&col)))
                    };
                } else {
                    gap = Value::Null;
                }
            }
            let gap_set =
                !gap.is_null() && gap != Value::Bool(false) && gap != Value::String(String::new());
            if gap_set {
                for (key, def) in entries(defs) {
                    if !has_gap_support && key != "flex" && key != "grid" {
                        continue;
                    }
                    let class_name = aget(def, "className")
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    let spacing_rules = aget(def, "spacingStyles")
                        .cloned()
                        .unwrap_or(Value::Array(vec![]));
                    if php_empty(&class_name) || php_empty(&spacing_rules) {
                        continue;
                    }
                    let class_name = to_str(&class_name);
                    for rule in values(&spacing_rules) {
                        let Some(rsel) =
                            aget(rule, "selector").filter(|v| !v.is_null()).map(to_str)
                        else {
                            continue;
                        };
                        let rr = aget(rule, "rules").cloned().unwrap_or(Value::Null);
                        if !PATTERN.is_match(&rsel) || php_empty(&rr) {
                            continue;
                        }
                        let mut d = Vec::new();
                        for (prop, val) in entries(&rr) {
                            let cur = if val.is_string() {
                                val.clone()
                            } else {
                                gap.clone()
                            };
                            if is_safe_css_declaration(ctx, &prop, &cur) {
                                d.push(Decl::new(prop, cur));
                            }
                        }
                        let layout_selector = if !has_gap_support {
                            if is_root {
                                format!(":where(.{class_name}{rsel})")
                            } else {
                                format!(":where({selector}.{class_name}{rsel})")
                            }
                        } else if is_root {
                            format!(":root :where(.{class_name}){rsel}")
                        } else {
                            format!(":root :where({selector}-{class_name}){rsel}")
                        };
                        rules.push_str(&to_ruleset(&layout_selector, &d));
                    }
                }
            }
        }
        if is_root {
            let valid_display = ["block", "flex", "grid"];
            for (_, def) in entries(defs) {
                let class_name = aget(def, "className")
                    .cloned()
                    .unwrap_or(Value::Bool(false));
                let base_rules = aget(def, "baseStyles")
                    .cloned()
                    .unwrap_or(Value::Array(vec![]));
                if php_empty(&class_name) || !is_arr(&base_rules) {
                    continue;
                }
                let class_name = to_str(&class_name);
                if let Some(Value::String(dm)) = aget(def, "displayMode")
                    && !dm.is_empty()
                    && valid_display.contains(&dm.as_str())
                {
                    rules.push_str(&to_ruleset(
                        &format!("{selector} .{class_name}"),
                        &[Decl::new("display", dm.clone())],
                    ));
                }
                let def_name = aget(def, "name").map(to_str).unwrap_or_default();
                for rule in values(&base_rules) {
                    if options.base_layout_styles
                        && (def_name == "default" || def_name == "constrained")
                    {
                        continue;
                    }
                    let Some(rsel) = aget(rule, "selector").filter(|v| !v.is_null()).map(to_str)
                    else {
                        continue;
                    };
                    let rr = aget(rule, "rules").cloned().unwrap_or(Value::Null);
                    if !PATTERN.is_match(&rsel) || php_empty(&rr) {
                        continue;
                    }
                    let mut d = Vec::new();
                    for (prop, val) in entries(&rr) {
                        if let Value::String(s) = val
                            && (s.contains("--global--content-size")
                                || s.contains("--global--wide-size"))
                            && !isset(wp_array_get_ref(
                                &self.theme_json,
                                &["settings", "layout", "contentSize"],
                            ))
                            && !isset(wp_array_get_ref(
                                &self.theme_json,
                                &["settings", "layout", "wideSize"],
                            ))
                        {
                            continue;
                        }
                        if is_safe_css_declaration(ctx, &prop, val) {
                            d.push(Decl::new(prop, val.clone()));
                        }
                    }
                    rules.push_str(&to_ruleset(&format!(".{class_name}{rsel}"), &d));
                }
            }
        }
        if let Some(mq) = options.media_query.as_deref().filter(|m| !m.is_empty())
            && !rules.is_empty()
        {
            rules = format!("{mq}{{{rules}}}");
        }
        rules
    }
}

/// `WP_Theme_JSON::scope_style_node_selectors( $scope, $node )`.
fn scope_style_node_selectors(scope: &str, node: &mut Value) {
    if let Some(sel) = aget(node, "selector").filter(|v| !v.is_null()).map(to_str) {
        aset(node, "selector", Value::String(scope_selector(scope, &sel)));
    } else if aget(node, "selector").is_some() {
        // scope_selector( $scope, null ) returns null.
    }
    let Some(selectors) = aget(node, "selectors").filter(|v| !php_empty(v)).cloned() else {
        return;
    };
    let mut new = selectors.clone();
    for (feature, sel) in entries(&selectors) {
        match sel {
            Value::String(s) => aset(&mut new, &feature, Value::String(scope_selector(scope, s))),
            v if is_arr(v) => {
                let mut sub = v.clone();
                for (sf, ss) in entries(v) {
                    aset(
                        &mut sub,
                        &sf,
                        Value::String(scope_selector(scope, &to_str(ss))),
                    );
                }
                aset(&mut new, &feature, sub);
            }
            _ => {}
        }
    }
    aset(node, "selectors", new);
}

/// `WP_Theme_JSON::update_separator_declarations( $declarations )`.
fn update_separator_declarations(mut decls: Vec<Decl>) -> Vec<Decl> {
    let mut background = Value::Null;
    let mut border_matches = false;
    let mut text_matches = false;
    for d in &decls {
        if d.name == "background-color" && !rf_core::php::truthy(&background) && !d.value.is_null()
        {
            background = d.value.clone();
        } else if d.name == "border-color" {
            border_matches = true;
        } else if d.name == "color" {
            text_matches = true;
        }
        if rf_core::php::truthy(&background) && border_matches && text_matches {
            break;
        }
    }
    if rf_core::php::truthy(&background) && !border_matches && !text_matches {
        decls.push(Decl::new("color", background));
    }
    decls
}

/// `WP_Theme_JSON::update_paragraph_text_indent_selector()`.
fn update_paragraph_text_indent_selector(
    mut fd: FeatureDecls,
    settings: &Value,
    block_name: Option<&str>,
) -> FeatureDecls {
    if block_name != Some("core/paragraph") {
        return fd;
    }
    let setting = wp_array_get_ref(
        settings,
        &["blocks", "core/paragraph", "typography", "textIndent"],
    )
    .filter(|v| !v.is_null())
    .or_else(|| wp_array_get_ref(settings, &["typography", "textIndent"]).filter(|v| !v.is_null()))
    .cloned()
    .unwrap_or(json!("subsequent"));
    if setting != json!("all") {
        return fd;
    }
    let old = ".wp-block-paragraph + .wp-block-paragraph";
    if let Some(d) = fd.shift_remove(old) {
        fd.insert(".wp-block-paragraph".to_string(), d);
    }
    fd
}

/// `WP_Theme_JSON::update_button_width_declarations()`.
fn update_button_width_declarations(mut fd: FeatureDecls, settings: &Value) -> FeatureDecls {
    let Some(decls) = fd.get_mut(".wp-block-button") else {
        return fd;
    };
    for d in decls.iter_mut() {
        if d.name != "width" || d.value.is_null() {
            continue;
        }
        let mut pct: Option<f64> = None;
        if let Value::String(s) = &d.value {
            if s.ends_with('%') {
                pct = Some(rf_core::php::floatval(s));
            }
            if pct.is_none() && s.starts_with("var(--wp--preset--dimension--") {
                let slug = &s["var(--wp--preset--dimension--".len()
                    ..s.len()
                        .saturating_sub(1)
                        .max("var(--wp--preset--dimension--".len())];
                // `+` array union: block-level origins first, then global origins not present.
                let block_sizes = wp_array_get(
                    settings,
                    &["blocks", "core/button", "dimensions", "dimensionSizes"],
                    Value::Array(vec![]),
                );
                let global_sizes = wp_array_get(
                    settings,
                    &["dimensions", "dimensionSizes"],
                    Value::Array(vec![]),
                );
                let mut union: Vec<(String, Value)> = entries(&block_sizes)
                    .into_iter()
                    .map(|(k, v)| (k, v.clone()))
                    .collect();
                for (k, v) in entries(&global_sizes) {
                    if !union.iter().any(|(uk, _)| *uk == k) {
                        union.push((k, v.clone()));
                    }
                }
                'outer: for (_, origin_sizes) in &union {
                    if !is_arr(origin_sizes) {
                        continue;
                    }
                    for preset in values(origin_sizes) {
                        if aget(preset, "slug") == Some(&Value::String(slug.to_string()))
                            && let Some(size) = aget(preset, "size").filter(|v| !v.is_null())
                        {
                            if let Value::String(sz) = size
                                && sz.ends_with('%')
                            {
                                pct = Some(rf_core::php::floatval(sz));
                            }
                            break 'outer;
                        }
                    }
                }
            }
        }
        let Some(p) = pct else { continue };
        let ps = crate::arr::php_float_to_string(p);
        d.value = Value::String(format!(
            "calc({ps} * 1% - (var(--wp--style--block-gap, 0.5em) * (1 - {ps} / 100)))"
        ));
    }
    fd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_css_processing() {
        assert_eq!(
            process_blocks_custom_css("color: red;", ".wp-block-x"),
            ":root :where(.wp-block-x){color: red;}"
        );
        assert_eq!(
            process_blocks_custom_css("color:red;& .a{color:blue}", ".x"),
            ":root :where(.x){color:red;}:root :where(.x .a){color:blue}"
        );
        assert_eq!(
            process_blocks_custom_css("&::before{content:''}", ".x"),
            ":root :where(.x)::before{content:''}"
        );
    }

    #[test]
    fn rulesets() {
        assert_eq!(
            to_ruleset(
                "a",
                &[
                    Decl::new("color", "red"),
                    Decl::new("x", json!(1)),
                    Decl::new("y", json!([]))
                ]
            ),
            "a{color: red;x: 1;}"
        );
        assert_eq!(to_ruleset("a", &[]), "");
        let t = flatten_tree(&json!({"lineHeight": {"body": 1.5}, "a/b": "c"}), "", "--");
        assert_eq!(
            t.keys().cloned().collect::<Vec<_>>(),
            vec!["line-height--body", "a-b"]
        );
    }
}
