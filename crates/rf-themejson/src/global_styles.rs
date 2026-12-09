//! Port of wp-includes/global-styles-and-settings.php (plus the deprecated
//! `wp_get_global_styles_custom_css()` / `wp_get_global_styles_svg_filters()` and the
//! stylesheet part of `wp_enqueue_global_styles()` from script-loader.php).

use crate::arr::{aget, values, wp_array_get_ref};
use crate::resolver;
use crate::theme_env::{wp_is_block_theme, wp_is_development_mode, wp_theme_has_theme_json};
use crate::theme_json::ThemeJson;
use crate::theme_json::css::GetStylesheetOptions;
use indexmap::IndexMap;
use rf_core::{Ctx, Value, json};

const CACHE_GROUP: &str = "theme_json";

/// The `$context` argument of `wp_get_global_settings()` / `wp_get_global_styles()`.
#[derive(Debug, Clone, Default)]
pub struct GlobalContext {
    /// `block_name`: return the block-level value.
    pub block_name: Option<String>,
    /// `origin`: `base` returns theme + core data only (no user customisations).
    pub origin: Option<String>,
    /// `transforms`: `resolve-variables` replaces CSS variables with their values.
    pub transforms: Vec<String>,
}

fn context_origin(context: &GlobalContext) -> &'static str {
    if context.origin.as_deref() == Some("base") {
        "theme"
    } else {
        "custom"
    }
}

fn context_path(path: &[&str], context: &GlobalContext) -> Vec<String> {
    let mut p = Vec::new();
    if let Some(b) = context
        .block_name
        .as_deref()
        .filter(|b| !b.is_empty() && *b != "0")
    {
        p.push("blocks".to_string());
        p.push(b.to_string());
    }
    p.extend(path.iter().map(|s| s.to_string()));
    p
}

/// Per-request shared copy of the cached `wp_get_global_settings_{origin}` value, so callers
/// that only read the settings borrow them instead of deep-copying the whole tree out of the
/// object cache on every call (`wp_render_layout_support_flag()` runs it for every block).
/// Valid while the object-cache entry exists: only [`wp_get_global_settings_rc`] writes that
/// key, and every invalidation (`wp_clean_theme_json_cache()`, flushes) deletes it.
#[derive(Default)]
struct GlobalSettingsMemo(Vec<(&'static str, std::rc::Rc<Value>)>);

/// `wp_get_global_settings( array(), $context )` (the whole settings tree, block name and
/// path ignored) as a shared, read-only value. Same caching and output as
/// [`wp_get_global_settings`] without the deep copy.
pub fn wp_get_global_settings_rc(ctx: &Ctx, context: &GlobalContext) -> std::rc::Rc<Value> {
    let origin = context_origin(context);
    let cache_key = format!("wp_get_global_settings_{origin}");
    let can_use_cached = !wp_is_development_mode(ctx, "theme");
    if can_use_cached && ctx.cache.borrow().contains(&cache_key, CACHE_GROUP) {
        if let Some((_, rc)) = ctx.st::<GlobalSettingsMemo>().borrow().0.iter().find(|(o, _)| *o == origin) {
            ctx.cache.borrow_mut().hits += 1;
            return rc.clone();
        }
        if let Some(s) = ctx.cache.borrow_mut().get(&cache_key, CACHE_GROUP) {
            let rc = std::rc::Rc::new(s);
            remember_global_settings(ctx, origin, rc.clone());
            return rc;
        }
    } else if can_use_cached {
        ctx.cache.borrow_mut().misses += 1;
    }
    let s = resolver::get_merged_data(ctx, origin).get_settings();
    if can_use_cached {
        ctx.cache.borrow_mut().set(&cache_key, s.clone(), CACHE_GROUP);
    }
    let rc = std::rc::Rc::new(s);
    if can_use_cached {
        remember_global_settings(ctx, origin, rc.clone());
    }
    rc
}

fn remember_global_settings(ctx: &Ctx, origin: &'static str, rc: std::rc::Rc<Value>) {
    let memo = ctx.st::<GlobalSettingsMemo>();
    let mut memo = memo.borrow_mut();
    memo.0.retain(|(o, _)| *o != origin);
    memo.0.push((origin, rc));
}

/// `wp_get_global_settings( $path, $context )`.
pub fn wp_get_global_settings(ctx: &Ctx, path: &[&str], context: &GlobalContext) -> Value {
    let path = context_path(path, context);
    let settings = wp_get_global_settings_rc(ctx, context);
    if path.is_empty() {
        return (*settings).clone();
    }
    wp_array_get_ref(&settings, &path)
        .unwrap_or(&settings)
        .clone()
}

/// `wp_get_global_styles( $path, $context )`.
pub fn wp_get_global_styles(ctx: &Ctx, path: &[&str], context: &GlobalContext) -> Value {
    let path = context_path(path, context);
    let origin = context_origin(context);
    let resolve_variables = context.transforms.iter().any(|t| t == "resolve-variables");
    let merged = resolver::get_merged_data(ctx, origin);
    let styles = if resolve_variables {
        let resolved = ThemeJson::resolve_variables(ctx, (*merged).clone());
        aget(resolved.get_raw_data(), "styles")
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        aget(merged.get_raw_data(), "styles")
            .cloned()
            .unwrap_or(Value::Null)
    };
    if path.is_empty() {
        return styles;
    }
    wp_array_get_ref(&styles, &path).cloned().unwrap_or(styles)
}

/// `wp_get_global_stylesheet( $types )`.
///
/// `types` may contain `variables`, `presets`, `styles` and `custom-css`; empty means
/// `variables`, `styles` and `presets` (and allows caching).
pub fn wp_get_global_stylesheet(ctx: &Ctx, types: &[&str]) -> String {
    let can_use_cached = types.is_empty() && !wp_is_development_mode(ctx, "theme");
    let cache_key = "wp_get_global_stylesheet";
    if can_use_cached
        && let Some(Value::String(s)) = ctx.cache.borrow_mut().get(cache_key, CACHE_GROUP)
        && !s.is_empty()
        && s != "0"
    {
        return s;
    }
    let tree = resolver::resolve_theme_file_uris(ctx, resolver::get_merged_data(ctx, "custom"));
    let mut types: Vec<&str> = if types.is_empty() {
        vec!["variables", "styles", "presets"]
    } else {
        types.to_vec()
    };
    let mut options = GetStylesheetOptions::default();
    if !wp_is_block_theme(ctx) && !wp_theme_has_theme_json(ctx) {
        options.base_layout_styles = true;
    }
    let origins: &[&str] = &["default", "theme", "custom"];
    let mut vars = String::new();
    if types.contains(&"variables") {
        vars = tree.get_stylesheet(ctx, &["variables"], Some(origins), &options);
        types.retain(|t| *t != "variables");
    }
    let mut rest = String::new();
    if !types.is_empty() {
        rest = tree.get_stylesheet(ctx, &types, Some(origins), &options);
    }
    let stylesheet = format!("{vars}{rest}");
    if can_use_cached {
        ctx.cache
            .borrow_mut()
            .set(cache_key, Value::String(stylesheet.clone()), CACHE_GROUP);
    }
    stylesheet
}

/// `wp_filter_out_block_nodes( $nodes )` (a `wp_theme_json_get_style_nodes` filter callback).
pub fn wp_filter_out_block_nodes(nodes: &Value) -> Value {
    let mut out = rf_core::Map::new();
    for (k, node) in crate::arr::entries(nodes) {
        let has_blocks = aget(node, "path")
            .is_some_and(|p| values(p).iter().any(|s| s.as_str() == Some("blocks")));
        if !has_blocks {
            out.insert(k, node.clone());
        }
    }
    Value::Object(out)
}

/// `add_filter( 'wp_theme_json_get_style_nodes', 'wp_filter_out_block_nodes' )`.
pub fn add_filter_out_block_nodes(ctx: &Ctx) {
    rf_core::hooks::add_filter(
        ctx,
        "wp_theme_json_get_style_nodes",
        "wp_filter_out_block_nodes",
        10,
        |_ctx, v, _| wp_filter_out_block_nodes(&v),
    );
}

/// The `global-styles` inline stylesheet built by `wp_enqueue_global_styles()` (front end,
/// `wp_enqueue_scripts` stage): adds the `wp_filter_out_block_nodes` filter, then returns
/// the global stylesheet plus — for block themes — the Customizer CSS (`wp_get_custom_css()`,
/// passed in by the caller) and the global styles custom CSS.
pub fn wp_enqueue_global_styles_css(
    ctx: &Ctx,
    customizer_custom_css: &str,
    is_customize_preview: bool,
) -> String {
    add_filter_out_block_nodes(ctx);
    let mut stylesheet = wp_get_global_stylesheet(ctx, &[]);
    if wp_is_block_theme(ctx) {
        let mut custom_css = crate::util::php_trim(customizer_custom_css).to_string();
        if (!custom_css.is_empty() && custom_css != "0") || is_customize_preview {
            if is_customize_preview {
                let before = "/*BEGIN_CUSTOMIZER_CUSTOM_CSS*/";
                let after = "/*END_CUSTOMIZER_CUSTOM_CSS*/";
                custom_css = custom_css.replace(before, "").replace(after, "");
                custom_css = format!("{before}\n{custom_css}\n{after}");
            }
            custom_css = format!("\n{custom_css}");
            stylesheet.push_str(&custom_css);
        }
        stylesheet.push_str(&wp_get_global_stylesheet(ctx, &["custom-css"]));
    }
    stylesheet
}

/// One per-block stylesheet produced by [`wp_add_global_styles_for_blocks`].
#[derive(Debug, Clone, PartialEq)]
pub struct BlockGlobalStyles {
    /// The block name (`core/paragraph`), if known.
    pub block_name: Option<String>,
    /// The CSS.
    pub css: String,
}

/// `wp_add_global_styles_for_blocks()`.
///
/// WP_Styles lives in a later crate, so instead of calling `wp_add_inline_style()` this
/// returns the CSS chunks that WordPress would attach to the `global-styles` handle, in
/// order (empty chunks, which `WP_Styles::add_inline_style()` ignores, are skipped). `on_demand` is `wp_should_load_block_assets_on_demand()`; `is_enqueued( $handle )`
/// reports whether a `wp-block-*` style is in the queue.
pub fn wp_add_global_styles_for_blocks(
    ctx: &Ctx,
    on_demand: bool,
    is_enqueued: &dyn Fn(&str) -> bool,
) -> Vec<BlockGlobalStyles> {
    let tree = resolver::resolve_theme_file_uris(ctx, resolver::get_merged_data(ctx, "custom"));
    let block_nodes = tree.get_styles_block_nodes(ctx);
    let can_use_cached = !wp_is_development_mode(ctx, "theme") && ctx.app.has_db();
    let mut update_cache = false;
    let cache_key = "wp_styles_for_blocks";
    let mut cached = Value::Null;
    if can_use_cached {
        let hash = rf_core::util::md5_hex(
            rf_core::util::wp_json_encode(&crate::arr::to_php_json(tree.get_raw_data())).as_bytes(),
        );
        cached = rf_core::options::get_transient(ctx, cache_key);
        if !crate::arr::is_arr(&cached)
            || aget(&cached, "hash").and_then(Value::as_str) != Some(hash.as_str())
        {
            cached = json!({"hash": hash, "blocks": {}});
            update_cache = true;
        }
    }
    let mut out = Vec::new();
    for metadata in &block_nodes {
        let block_css = if can_use_cached {
            let node_key = rf_core::util::md5_hex(
                rf_core::util::wp_json_encode(&crate::arr::to_php_json(metadata)).as_bytes(),
            );
            match wp_array_get_ref(&cached, &["blocks", node_key.as_str()]).filter(|v| !v.is_null())
            {
                Some(c) => crate::arr::to_str(c),
                None => {
                    let css = tree.get_styles_for_block(ctx, metadata);
                    crate::arr::wp_array_set(
                        &mut cached,
                        &["blocks", node_key.as_str()],
                        Value::String(css.clone()),
                    );
                    update_cache = true;
                    css
                }
            }
        } else {
            tree.get_styles_for_block(ctx, metadata)
        };
        let name = aget(metadata, "name")
            .filter(|v| !v.is_null())
            .map(crate::arr::to_str);
        // WP_Styles::add_inline_style() ignores empty code (`! $code`).
        if block_css.is_empty() || block_css == "0" {
            continue;
        }
        if !on_demand {
            out.push(BlockGlobalStyles {
                block_name: name,
                css: block_css,
            });
            continue;
        }
        let mut add_for = |block_name: &str| {
            if let Some(short) = block_name.strip_prefix("core/") {
                if is_enqueued(&format!("wp-block-{}", short.replacen("core/", "", 1))) {
                    out.push(BlockGlobalStyles {
                        block_name: Some(block_name.to_string()),
                        css: block_css.clone(),
                    });
                }
            } else {
                out.push(BlockGlobalStyles {
                    block_name: Some(block_name.to_string()),
                    css: block_css.clone(),
                });
            }
        };
        if let Some(n) = &name {
            add_for(n);
        } else if let Some(path) = aget(metadata, "path").filter(|p| !crate::arr::php_empty(p)) {
            let path: Vec<String> = values(path).into_iter().map(crate::arr::to_str).collect();
            let bn = wp_get_block_name_from_theme_json_path(&path);
            if !bn.is_empty() {
                add_for(&bn);
            }
        }
    }
    if update_cache {
        let _ = rf_core::options::set_transient(ctx, cache_key, cached, 0);
    }
    out
}

/// `wp_get_block_name_from_theme_json_path( $path )`.
pub fn wp_get_block_name_from_theme_json_path(path: &[String]) -> String {
    if path.len() >= 3 && path[0] == "styles" && path[1] == "blocks" && path[2].contains('/') {
        return path[2].clone();
    }
    path.iter()
        .find(|p| p.contains("core/"))
        .cloned()
        .unwrap_or_default()
}

/// `wp_clean_theme_json_cache()`.
pub fn wp_clean_theme_json_cache(ctx: &Ctx) {
    {
        let mut c = ctx.cache.borrow_mut();
        for k in [
            "wp_get_global_stylesheet",
            "wp_get_global_styles_svg_filters",
            "wp_get_global_settings_custom",
            "wp_get_global_settings_theme",
            "wp_get_global_styles_custom_css",
            "wp_get_theme_data_template_parts",
        ] {
            c.delete(k, CACHE_GROUP);
        }
    }
    resolver::clean_cached_data(ctx);
}

/// `wp_get_theme_directory_pattern_slugs()`.
pub fn wp_get_theme_directory_pattern_slugs(ctx: &Ctx) -> Value {
    resolver::get_theme_data(ctx, false).get_patterns()
}

/// `wp_get_theme_data_custom_templates()`.
pub fn wp_get_theme_data_custom_templates(ctx: &Ctx) -> IndexMap<String, Value> {
    resolver::get_theme_data(ctx, false).get_custom_templates()
}

/// `wp_get_theme_data_template_parts()`.
pub fn wp_get_theme_data_template_parts(ctx: &Ctx) -> IndexMap<String, Value> {
    let key = "wp_get_theme_data_template_parts";
    let can_use_cached = !wp_is_development_mode(ctx, "theme");
    if can_use_cached && let Some(Value::Object(m)) = ctx.cache.borrow_mut().get(key, CACHE_GROUP) {
        return m.into_iter().collect();
    }
    let parts = resolver::get_theme_data(ctx, false).get_template_parts();
    if can_use_cached {
        let v: rf_core::Map<String, Value> =
            parts.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        ctx.cache
            .borrow_mut()
            .set(key, Value::Object(v), CACHE_GROUP);
    }
    parts
}

/// `wp_get_global_styles_custom_css()` (deprecated since 6.7).
pub fn wp_get_global_styles_custom_css(ctx: &Ctx) -> String {
    if !wp_theme_has_theme_json(ctx) {
        return String::new();
    }
    let key = "wp_get_global_styles_custom_css";
    let can_use_cached = !wp_is_development_mode(ctx, "theme");
    if can_use_cached
        && let Some(Value::String(s)) = ctx.cache.borrow_mut().get(key, CACHE_GROUP)
        && !s.is_empty()
        && s != "0"
    {
        return s;
    }
    let css = resolver::get_merged_data(ctx, "custom").get_custom_css(ctx);
    if can_use_cached {
        ctx.cache
            .borrow_mut()
            .set(key, Value::String(css.clone()), CACHE_GROUP);
    }
    css
}

/// `wp_get_global_styles_svg_filters()` (deprecated since 6.3).
pub fn wp_get_global_styles_svg_filters(ctx: &Ctx) -> String {
    let key = "wp_get_global_styles_svg_filters";
    let can_use_cached = !wp_is_development_mode(ctx, "theme");
    if can_use_cached
        && let Some(Value::String(s)) = ctx.cache.borrow_mut().get(key, CACHE_GROUP)
        && !s.is_empty()
        && s != "0"
    {
        return s;
    }
    let origins: &[&str] = if wp_theme_has_theme_json(ctx) {
        &["default", "theme", "custom"]
    } else {
        &["default"]
    };
    let svgs = resolver::get_merged_data(ctx, "custom").get_svg_filters(ctx, origins);
    if can_use_cached {
        ctx.cache
            .borrow_mut()
            .set(key, Value::String(svgs.clone()), CACHE_GROUP);
    }
    svgs
}
