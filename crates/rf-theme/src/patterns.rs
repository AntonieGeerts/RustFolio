//! Theme block patterns (block-patterns.php): `_register_theme_block_patterns()`, the remote
//! pattern loaders, and thin wrappers over rf-blocks' request-time pattern and
//! pattern-category registries.
//!
//! The active theme's patterns are registered at boot with
//! [`register_theme_block_patterns_at_boot`] (called by [`crate::register`]). Patterns and
//! categories registered while handling a request (`init` callbacks, a theme switched
//! after boot) go to rf-blocks' request registries (`rf_blocks::patterns::*_at_request`),
//! which `core/pattern`, the REST API and the `get_*` functions here all read.

use indexmap::IndexMap;
use rf_blocks::BlockPatternsRegistry;
use rf_core::hooks::apply_filters_bool;
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::collections::HashSet;

/// Formerly this crate's per-request overlay over rf-blocks' boot registries. rf-blocks now
/// owns the request-time registries (`rf_blocks::patterns::*_at_request`, also seen by
/// `core/pattern` and the REST API); this type is unused and kept for API compatibility.
#[derive(Debug, Clone, Default)]
pub struct RequestPatterns {
    pub patterns: IndexMap<String, Map<String, Value>>,
    pub categories: IndexMap<String, Map<String, Value>>,
}

/// `WP_Block_Patterns_Registry::is_registered()` (request view, rf-blocks).
pub fn is_block_pattern_registered(ctx: &Ctx, name: &str) -> bool {
    rf_blocks::patterns::is_block_pattern_registered(ctx, name)
}

/// `register_block_pattern( $pattern_name, $pattern_properties )` during a request.
pub fn register_block_pattern(ctx: &Ctx, pattern_name: &str, pattern_properties: Map<String, Value>) -> bool {
    rf_blocks::patterns::register_block_pattern_at_request(ctx, pattern_name, pattern_properties)
}

/// `unregister_block_pattern( $pattern_name )` during a request.
pub fn unregister_block_pattern(ctx: &Ctx, pattern_name: &str) -> bool {
    rf_blocks::patterns::unregister_block_pattern_at_request(ctx, pattern_name)
}

/// `WP_Block_Patterns_Registry::get_registered( $pattern_name )` (content with block hooks
/// applied).
pub fn get_registered_block_pattern(ctx: &Ctx, name: &str) -> Option<Map<String, Value>> {
    rf_blocks::patterns::get_registered_block_pattern(ctx, name)
}

/// `WP_Block_Patterns_Registry::get_all_registered()`.
pub fn get_all_registered_block_patterns(ctx: &Ctx) -> Vec<Map<String, Value>> {
    rf_blocks::patterns::get_all_registered_block_patterns(ctx, false)
}

/// `register_block_pattern_category( $category_name, $category_properties )` during a
/// request.
pub fn register_block_pattern_category(ctx: &Ctx, category_name: &str, props: Map<String, Value>) -> bool {
    rf_blocks::patterns::register_block_pattern_category_at_request(ctx, category_name, props)
}

/// `unregister_block_pattern_category( $category_name )` during a request.
pub fn unregister_block_pattern_category(ctx: &Ctx, category_name: &str) -> bool {
    rf_blocks::patterns::unregister_block_pattern_category_at_request(ctx, category_name)
}

/// `WP_Block_Pattern_Categories_Registry::is_registered()`.
pub fn is_block_pattern_category_registered(ctx: &Ctx, name: &str) -> bool {
    rf_blocks::patterns::is_block_pattern_category_registered(ctx, name)
}

/// `WP_Block_Pattern_Categories_Registry::get_all_registered()`.
pub fn get_all_registered_block_pattern_categories(ctx: &Ctx) -> Vec<Map<String, Value>> {
    rf_blocks::patterns::get_all_registered_block_pattern_categories(ctx, false)
}

/// Theme patterns ready for registration: `(slug, pattern data)` in WordPress' order
/// (active theme first, then its parent), with `filePath` set and title/description
/// translated. Missing files trigger `_doing_it_wrong()` and clear the pattern cache.
pub fn theme_block_patterns_to_register(ctx: &Ctx, is_registered: &dyn Fn(&str) -> bool) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    // Bail if not in an active and valid theme (e.g. during installation).
    if crate::dirs::wp_get_active_and_valid_themes(ctx).is_empty() {
        return out;
    }
    let theme = crate::themes::wp_get_theme(ctx, "", "");
    let mut themes = vec![theme.clone()];
    if let Some(p) = theme.parent() {
        themes.push(p);
    }
    let mut seen: HashSet<String> = HashSet::new();
    for theme in themes {
        let patterns = theme.get_block_patterns(ctx);
        let dirpath = format!("{}/patterns/", theme.get_stylesheet_directory());
        let text_domain = theme.get_str(ctx, "TextDomain");
        for (file, data) in patterns {
            let slug = data.get("slug").map(to_php_string).unwrap_or_default();
            if is_registered(&slug) || seen.contains(&slug) {
                continue;
            }
            let file_path = format!("{dirpath}{file}");
            if !crate::util::file_exists(&file_path) {
                crate::util::doing_it_wrong(
                    ctx,
                    "_register_theme_block_patterns",
                    &crate::sprintf::sprintf(&rf_l10n::__(ctx, "Could not register file \"%s\" as a block pattern as the file does not exist.", "default"), &[&file]),
                    "6.4.0",
                );
                theme.delete_pattern_cache(ctx);
                continue;
            }
            let mut data = data.clone();
            data.insert("filePath".into(), json!(file_path));
            // Translate the pattern metadata.
            let title = data.get("title").map(to_php_string).unwrap_or_default();
            data.insert("title".into(), json!(rf_l10n::translate_with_gettext_context(ctx, &title, "Pattern title", &text_domain)));
            if data.get("description").is_some_and(truthy) {
                let d = data.get("description").map(to_php_string).unwrap_or_default();
                data.insert("description".into(), json!(rf_l10n::translate_with_gettext_context(ctx, &d, "Pattern description", &text_domain)));
            }
            seen.insert(slug.clone());
            out.push((slug, data));
        }
    }
    out
}

/// `_register_theme_block_patterns()` (on `init`): registers the active theme's (and its
/// parent's) `patterns/*.php` files that are not registered yet.
pub fn _register_theme_block_patterns(ctx: &Ctx) {
    let list = theme_block_patterns_to_register(ctx, &|slug| is_block_pattern_registered(ctx, slug));
    for (slug, data) in list {
        register_block_pattern(ctx, &slug, data);
    }
}

/// Registers the boot-time active theme's patterns into rf-blocks' boot registry (so
/// `core/pattern` blocks resolve them). Called by [`crate::register`] when a database is
/// available.
pub fn register_theme_block_patterns_at_boot(b: &mut AppBuilder) {
    let list = b.with_ctx(|ctx| {
        let reg = ctx.reg::<BlockPatternsRegistry>();
        theme_block_patterns_to_register(ctx, &|slug| reg.is_some_and(|r| r.is_registered(slug)))
    });
    let reg = b.registry::<BlockPatternsRegistry>();
    for (slug, data) in list {
        reg.register(&slug, data);
    }
}

/// `wp_normalize_remote_block_pattern( $pattern )`.
pub fn wp_normalize_remote_block_pattern(pattern: &Value) -> Map<String, Value> {
    let mut p = pattern.as_object().cloned().unwrap_or_default();
    if let Some(v) = p.shift_remove("block_types") {
        p.insert("blockTypes".into(), v);
    }
    if let Some(v) = p.shift_remove("viewport_width") {
        p.insert("viewportWidth".into(), v);
    }
    p
}

fn remote(ctx: &Ctx, params: Map<String, Value>) -> Option<Vec<Value>> {
    let f = crate::slots::slots(ctx).remote_patterns?;
    f(ctx, &params).ok()
}

/// `_load_remote_block_patterns()` (on `current_screen` in the block editor). Offline
/// (no `remote_patterns` slot) this registers nothing, like a failed request.
pub fn _load_remote_block_patterns(ctx: &Ctx) {
    let supports_core = truthy(&crate::supports::get_theme_support(ctx, "core-block-patterns"));
    let should_load_remote = apply_filters_bool(ctx, "should_load_remote_block_patterns", true, &[]);
    if supports_core && should_load_remote {
        let mut params = Map::new();
        params.insert("keyword".into(), json!(11)); // 11 is the ID for "core".
        for pattern in remote(ctx, params).unwrap_or_default() {
            let mut pattern = pattern;
            if let Value::Object(o) = &mut pattern {
                o.insert("source".into(), json!("pattern-directory/core"));
            }
            let normalized = wp_normalize_remote_block_pattern(&pattern);
            let title = normalized.get("title").map(to_php_string).unwrap_or_default();
            let name = format!("core/{}", rf_formatting::sanitize_title(ctx, &title, "", "save"));
            register_block_pattern(ctx, &name, normalized);
        }
    }
}

fn register_remote_list(ctx: &Ctx, patterns: Vec<Value>, source: &str) {
    for mut pattern in patterns {
        if let Value::Object(o) = &mut pattern {
            o.insert("source".into(), json!(source));
        }
        let normalized = wp_normalize_remote_block_pattern(&pattern);
        let title = normalized.get("title").map(to_php_string).unwrap_or_default();
        let name = rf_formatting::sanitize_title(ctx, &title, "", "save");
        // Some patterns might be already registered as core patterns with the `core` prefix.
        if !is_block_pattern_registered(ctx, &name) && !is_block_pattern_registered(ctx, &format!("core/{name}")) {
            register_block_pattern(ctx, &name, normalized);
        }
    }
}

/// `_load_remote_featured_patterns()`.
pub fn _load_remote_featured_patterns(ctx: &Ctx) {
    let supports_core = truthy(&crate::supports::get_theme_support(ctx, "core-block-patterns"));
    let should_load_remote = apply_filters_bool(ctx, "should_load_remote_block_patterns", true, &[]);
    if !should_load_remote || !supports_core {
        return;
    }
    let mut params = Map::new();
    params.insert("category".into(), json!(26)); // The `Featured` category id.
    if let Some(list) = remote(ctx, params) {
        register_remote_list(ctx, list, "pattern-directory/featured");
    }
}

/// `_register_remote_theme_patterns()`.
pub fn _register_remote_theme_patterns(ctx: &Ctx) {
    if !apply_filters_bool(ctx, "should_load_remote_block_patterns", true, &[]) {
        return;
    }
    if !rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        return;
    }
    let settings = rf_themejson::global_styles::wp_get_theme_directory_pattern_slugs(ctx);
    if !truthy(&settings) {
        return;
    }
    let mut params = Map::new();
    params.insert("slug".into(), settings);
    if let Some(list) = remote(ctx, params) {
        register_remote_list(ctx, list, "pattern-directory/theme");
    }
}
