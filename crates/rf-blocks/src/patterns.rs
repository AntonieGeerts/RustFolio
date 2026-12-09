//! Block patterns: `WP_Block_Pattern_Categories_Registry`, `WP_Block_Patterns_Registry`
//! (wp-includes/class-wp-block-pattern*-registry.php), the registration functions of
//! wp-includes/block-patterns.php, `_register_core_block_patterns_and_categories()` and
//! `resolve_pattern_blocks()`.
//!
//! Core patterns are PHP files calling `_x()`/`esc_attr()`; their (English) results are
//! captured from WordPress 7.1.5 in `data/core-patterns.json`. Loading theme pattern
//! files is the theme crate's job: register them with `filePath` (loaded on demand via
//! [`crate::BlockHookPoints::load_pattern_file`]) or with their `content`.

use crate::block_hooks::{apply_block_hooks_to_content, HookedBlocksCallback};
use crate::parser::{parse_blocks, ParsedBlock};
use crate::php_json::php_values;
use crate::registry::doing_it_wrong;
use indexmap::IndexMap;
use rf_core::{AppBuilder, Ctx, Value};
use serde_json::{json, Map};
use crate::overlay;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// `WP_Block_Pattern_Categories_Registry`.
#[derive(Debug, Clone, Default)]
pub struct BlockPatternCategoriesRegistry {
    registered_categories: IndexMap<String, Map<String, Value>>,
    registered_categories_outside_init: IndexMap<String, Map<String, Value>>,
}

impl BlockPatternCategoriesRegistry {
    /// `WP_Block_Pattern_Categories_Registry::register( $category_name, $category_properties )`.
    pub fn register(&mut self, category_name: &str, category_properties: Map<String, Value>) -> bool {
        let mut category = Map::new();
        category.insert("name".into(), Value::String(category_name.to_string()));
        for (k, v) in category_properties {
            category.insert(k, v);
        }
        self.registered_categories.insert(category_name.to_string(), category);
        true
    }

    /// `register()` called while the action `current_action` runs: a registration outside
    /// `init` is also recorded for `get_all_registered( true )`.
    pub fn register_during(&mut self, category_name: &str, category_properties: Map<String, Value>, current_action: Option<&str>) -> bool {
        let ok = self.register(category_name, category_properties);
        if ok && current_action.is_some_and(|a| a != "init") {
            let c = self.registered_categories[category_name].clone();
            self.registered_categories_outside_init.insert(category_name.to_string(), c);
        }
        ok
    }

    /// `get_all_registered( true )` — categories registered outside the `init` action.
    pub fn get_all_registered_outside_init(&self) -> Vec<Map<String, Value>> {
        self.registered_categories_outside_init.values().cloned().collect()
    }

    /// `WP_Block_Pattern_Categories_Registry::unregister( $category_name )`.
    pub fn unregister(&mut self, category_name: &str) -> bool {
        if self.registered_categories.shift_remove(category_name).is_none() {
            doing_it_wrong(
                "WP_Block_Pattern_Categories_Registry::unregister",
                &format!("Block pattern category \"{category_name}\" not found."),
                "5.5.0",
            );
            return false;
        }
        self.registered_categories_outside_init.shift_remove(category_name);
        true
    }

    /// `WP_Block_Pattern_Categories_Registry::get_registered( $category_name )`.
    pub fn get_registered(&self, category_name: &str) -> Option<&Map<String, Value>> {
        self.registered_categories.get(category_name)
    }

    /// `WP_Block_Pattern_Categories_Registry::get_all_registered()`.
    pub fn get_all_registered(&self) -> Vec<Map<String, Value>> {
        self.registered_categories.values().cloned().collect()
    }

    /// `WP_Block_Pattern_Categories_Registry::is_registered( $category_name )`.
    pub fn is_registered(&self, category_name: &str) -> bool {
        self.registered_categories.contains_key(category_name)
    }
}

/// `WP_Block_Patterns_Registry`.
#[derive(Debug, Clone, Default)]
pub struct BlockPatternsRegistry {
    registered_patterns: IndexMap<String, Map<String, Value>>,
    registered_patterns_outside_init: IndexMap<String, Map<String, Value>>,
}

impl BlockPatternsRegistry {
    /// `WP_Block_Patterns_Registry::register( $pattern_name, $pattern_properties )`.
    /// Requires a string `title` and either `content` or `filePath`.
    pub fn register(&mut self, pattern_name: &str, pattern_properties: Map<String, Value>) -> bool {
        if !matches!(pattern_properties.get("title"), Some(Value::String(_))) {
            doing_it_wrong("WP_Block_Patterns_Registry::register", "Pattern title must be a string.", "5.5.0");
            return false;
        }
        if !pattern_properties.contains_key("filePath") && !matches!(pattern_properties.get("content"), Some(Value::String(_))) {
            doing_it_wrong("WP_Block_Patterns_Registry::register", "Pattern content must be a string.", "5.5.0");
            return false;
        }
        let mut pattern = pattern_properties;
        pattern.insert("name".into(), Value::String(pattern_name.to_string()));
        self.registered_patterns.insert(pattern_name.to_string(), pattern);
        true
    }

    /// `register()` called while the action `current_action` runs: a registration outside
    /// `init` is also recorded for `get_all_registered( true )`.
    pub fn register_during(&mut self, pattern_name: &str, pattern_properties: Map<String, Value>, current_action: Option<&str>) -> bool {
        let ok = self.register(pattern_name, pattern_properties);
        if ok && current_action.is_some_and(|a| a != "init") {
            let p = self.registered_patterns[pattern_name].clone();
            self.registered_patterns_outside_init.insert(pattern_name.to_string(), p);
        }
        ok
    }

    /// Raw patterns registered outside the `init` action.
    pub fn all_raw_outside_init(&self) -> &IndexMap<String, Map<String, Value>> {
        &self.registered_patterns_outside_init
    }

    /// `WP_Block_Patterns_Registry::unregister( $pattern_name )`.
    pub fn unregister(&mut self, pattern_name: &str) -> bool {
        if self.registered_patterns.shift_remove(pattern_name).is_none() {
            doing_it_wrong("WP_Block_Patterns_Registry::unregister", &format!("Pattern \"{pattern_name}\" not found."), "5.5.0");
            return false;
        }
        self.registered_patterns_outside_init.shift_remove(pattern_name);
        true
    }

    /// `WP_Block_Patterns_Registry::is_registered( $pattern_name )`.
    pub fn is_registered(&self, pattern_name: &str) -> bool {
        self.registered_patterns.contains_key(pattern_name)
    }

    /// The raw registered pattern (no content loading, no block hooks).
    pub fn get_raw(&self, pattern_name: &str) -> Option<&Map<String, Value>> {
        self.registered_patterns.get(pattern_name)
    }

    /// All raw registered patterns.
    pub fn all_raw(&self) -> &IndexMap<String, Map<String, Value>> {
        &self.registered_patterns
    }

    /// `WP_Block_Patterns_Registry::get_content()` — the pattern content, loading
    /// `filePath` when no content was registered. (The boot registry is immutable, so the
    /// loaded content is not cached here; [`get_registered_block_pattern`] caches it per
    /// request and drops `filePath` like WordPress.)
    pub fn get_content(&self, ctx: &Ctx, pattern_name: &str) -> String {
        let Some(p) = self.registered_patterns.get(pattern_name) else { return String::new() };
        if let Some(c) = p.get("content").filter(|c| !c.is_null()) {
            return rf_core::php::to_php_string(c);
        }
        p.get("filePath").and_then(|f| load_pattern_file(ctx, f)).unwrap_or_default()
    }

    /// `WP_Block_Patterns_Registry::get_registered( $pattern_name )` — the pattern with
    /// its content (block hooks applied).
    pub fn get_registered(&self, ctx: &Ctx, pattern_name: &str) -> Option<Map<String, Value>> {
        let mut pattern = self.registered_patterns.get(pattern_name)?.clone();
        let content = self.get_content(ctx, pattern_name);
        let hooked = apply_block_hooks_to_content(ctx, &content, Some(&Value::Object(pattern.clone())), HookedBlocksCallback::InsertAndSetIgnored);
        pattern.insert("content".into(), Value::String(hooked));
        Some(pattern)
    }

    /// `WP_Block_Patterns_Registry::get_all_registered()`.
    pub fn get_all_registered(&self, ctx: &Ctx) -> Vec<Map<String, Value>> {
        self.registered_patterns.keys().filter_map(|n| self.get_registered(ctx, n)).collect()
    }
}

/// The `include $filePath` step of `WP_Block_Patterns_Registry::get_content()`: `None`
/// when the path is not a readable `.php`/`.html` file.
fn load_pattern_file(ctx: &Ctx, file: &Value) -> Option<String> {
    let Value::String(file) = file else { return None };
    let path = std::fs::canonicalize(Path::new(file)).ok()?;
    let ext_ok = path.extension().is_some_and(|e| e == "php" || e == "html");
    if !ext_ok || !path.is_file() {
        return None;
    }
    if let Some(f) = crate::hookpoints::hook_points(ctx).and_then(|h| h.load_pattern_file.as_ref()) {
        return Some(f(ctx, &path).unwrap_or_default());
    }
    let raw = std::fs::read_to_string(&path).ok()?;
    Some(if path.extension().is_some_and(|e| e == "php") { strip_php_header(&raw) } else { raw })
}

/// Remove a leading `<?php ... ?>` block (pattern file header) from a PHP pattern file.
fn strip_php_header(src: &str) -> String {
    let t = src.trim_start();
    if let Some(rest) = t.strip_prefix("<?php")
        && let Some(end) = rest.find("?>") {
            let after = &rest[end + 2..];
            // PHP eats a single newline directly after `?>`.
            let after = after.strip_prefix("\r\n").or_else(|| after.strip_prefix('\n')).unwrap_or(after);
            return after.to_string();
        }
    src.to_string()
}

/// `register_block_pattern( $pattern_name, $pattern_properties )` at boot.
pub fn register_block_pattern(b: &mut AppBuilder, pattern_name: &str, pattern_properties: Map<String, Value>) -> bool {
    b.registry::<BlockPatternsRegistry>().register(pattern_name, pattern_properties)
}

/// `unregister_block_pattern( $pattern_name )` at boot.
pub fn unregister_block_pattern(b: &mut AppBuilder, pattern_name: &str) -> bool {
    b.registry::<BlockPatternsRegistry>().unregister(pattern_name)
}

/// `register_block_pattern_category( $category_name, $category_properties )` at boot.
pub fn register_block_pattern_category(b: &mut AppBuilder, category_name: &str, props: Map<String, Value>) -> bool {
    b.registry::<BlockPatternCategoriesRegistry>().register(category_name, props)
}

/// `unregister_block_pattern_category( $category_name )` at boot.
pub fn unregister_block_pattern_category(b: &mut AppBuilder, category_name: &str) -> bool {
    b.registry::<BlockPatternCategoriesRegistry>().unregister(category_name)
}

/// Core pattern categories: (name, label, description) — `_register_core_block_patterns_and_categories()`.
pub const CORE_PATTERN_CATEGORIES: &[(&str, &str, &str)] = &[
    ("banner", "Banners", "Bold sections designed to showcase key content."),
    ("buttons", "Buttons", "Patterns that contain buttons and call to actions."),
    ("columns", "Columns", "Multi-column patterns with more complex layouts."),
    ("text", "Text", "Patterns containing mostly text."),
    ("query", "Posts", "Display your latest posts in lists, grids or other layouts."),
    ("featured", "Featured", "A set of high quality curated patterns."),
    ("call-to-action", "Call to action", "Sections whose purpose is to trigger a specific action."),
    ("team", "Team", "A variety of designs to display your team members."),
    ("testimonials", "Testimonials", "Share reviews and feedback about your brand/business."),
    ("services", "Services", "Briefly describe what your business does and how you can help."),
    ("contact", "Contact", "Display your contact information."),
    ("about", "About", "Introduce yourself."),
    ("portfolio", "Portfolio", "Showcase your latest work."),
    ("gallery", "Gallery", "Different layouts for displaying images."),
    ("media", "Media", "Different layouts containing video or audio."),
    ("videos", "Videos", "Different layouts containing videos."),
    ("audio", "Audio", "Different layouts containing audio."),
    ("posts", "Posts", "Display your latest posts in lists, grids or other layouts."),
    ("footer", "Footers", "A variety of footer designs displaying information and site navigation."),
    ("header", "Headers", "A variety of header designs displaying your site title and navigation."),
    ("navigation", "Navigation", "A variety of designs displaying site navigation."),
];

/// The core block patterns (`wp-includes/block-patterns/*.php`, English), with `source` = `core`.
pub fn core_block_patterns() -> Vec<Map<String, Value>> {
    let v: Value = serde_json::from_str(include_str!("../data/core-patterns.json")).unwrap_or(Value::Array(Vec::new()));
    php_values(&v).into_iter().filter_map(|p| p.as_object().cloned()).collect()
}

/// `_register_core_block_patterns_and_categories()` at boot. `register_core_patterns`
/// mirrors `get_theme_support( 'core-block-patterns' )` (true unless the theme removed it).
pub fn register_core_block_patterns_and_categories(b: &mut AppBuilder, register_core_patterns: bool) {
    if register_core_patterns {
        let reg = b.registry::<BlockPatternsRegistry>();
        for mut p in core_block_patterns() {
            let name = p.shift_remove("name").and_then(|n| n.as_str().map(str::to_string)).unwrap_or_default();
            reg.register(&name, p);
        }
    }
    let cats = b.registry::<BlockPatternCategoriesRegistry>();
    for (name, label, description) in CORE_PATTERN_CATEGORIES {
        cats.register(name, json!({"label": label, "description": description}).as_object().cloned().unwrap_or_default());
    }
}

// ---------------------------------------------------------------------------------------
// Request-time registries (`WP_Block_Patterns_Registry::get_instance()` /
// `WP_Block_Pattern_Categories_Registry::get_instance()` while handling a request).

/// Pattern contents loaded from `filePath` during this request (WordPress stores them in
/// the registry and unsets `filePath`).
#[derive(Default)]
struct LoadedPatternContent(HashMap<String, String>);

fn current_action(ctx: &Ctx) -> Option<String> {
    rf_core::hooks::current_action(ctx)
}

/// The raw registered pattern as the request sees it (content loaded earlier in the
/// request replaces `filePath`).
fn raw_pattern(ctx: &Ctx, name: &str) -> Option<Map<String, Value>> {
    let mut p = overlay::read(ctx, |r: &BlockPatternsRegistry| r.get_raw(name).cloned())?;
    if p.get("content").is_none_or(Value::is_null)
        && let Some(st) = ctx.state.try_get::<LoadedPatternContent>()
        && let Some(c) = st.borrow().0.get(name)
    {
        p.insert("content".into(), Value::String(c.clone()));
        p.shift_remove("filePath");
    }
    Some(p)
}

/// `WP_Block_Patterns_Registry::get_content( $pattern_name )` for the request (loads and
/// caches `filePath` content).
fn request_pattern_content(ctx: &Ctx, name: &str, raw: &Map<String, Value>) -> String {
    if let Some(c) = raw.get("content").filter(|c| !c.is_null()) {
        return rf_core::php::to_php_string(c);
    }
    match raw.get("filePath").and_then(|f| load_pattern_file(ctx, f)) {
        Some(c) => {
            ctx.st::<LoadedPatternContent>().borrow_mut().0.insert(name.to_string(), c.clone());
            c
        }
        None => String::new(),
    }
}

/// `register_block_pattern( $pattern_name, $pattern_properties )` while handling a request.
pub fn register_block_pattern_at_request(ctx: &Ctx, pattern_name: &str, pattern_properties: Map<String, Value>) -> bool {
    let action = current_action(ctx);
    let ok = overlay::write(ctx, |r: &mut BlockPatternsRegistry| r.register_during(pattern_name, pattern_properties, action.as_deref()));
    if ok && let Some(st) = ctx.state.try_get::<LoadedPatternContent>() {
        st.borrow_mut().0.remove(pattern_name);
    }
    ok
}

/// `unregister_block_pattern( $pattern_name )` while handling a request.
pub fn unregister_block_pattern_at_request(ctx: &Ctx, pattern_name: &str) -> bool {
    if !is_block_pattern_registered(ctx, pattern_name) {
        doing_it_wrong("WP_Block_Patterns_Registry::unregister", &format!("Pattern \"{pattern_name}\" not found."), "5.5.0");
        return false;
    }
    if let Some(st) = ctx.state.try_get::<LoadedPatternContent>() {
        st.borrow_mut().0.remove(pattern_name);
    }
    overlay::write(ctx, |r: &mut BlockPatternsRegistry| r.unregister(pattern_name))
}

/// `WP_Block_Patterns_Registry::get_instance()->is_registered( $pattern_name )`.
pub fn is_block_pattern_registered(ctx: &Ctx, pattern_name: &str) -> bool {
    overlay::read(ctx, |r: &BlockPatternsRegistry| r.is_registered(pattern_name))
}

/// `WP_Block_Patterns_Registry::get_instance()->get_registered( $pattern_name )`: the
/// pattern with its content (block hooks applied). Like WordPress, a pattern registered
/// with `filePath` still carries it on the first call (the copy is taken before the file
/// is loaded) and no longer does once the content has been loaded.
pub fn get_registered_block_pattern(ctx: &Ctx, pattern_name: &str) -> Option<Map<String, Value>> {
    let mut pattern = raw_pattern(ctx, pattern_name)?;
    let content = request_pattern_content(ctx, pattern_name, &pattern);
    let hooked = apply_block_hooks_to_content(ctx, &content, Some(&Value::Object(pattern.clone())), HookedBlocksCallback::InsertAndSetIgnored);
    pattern.insert("content".into(), Value::String(hooked));
    Some(pattern)
}

/// `WP_Block_Patterns_Registry::get_instance()->get_all_registered( $outside_init_only )`.
pub fn get_all_registered_block_patterns(ctx: &Ctx, outside_init_only: bool) -> Vec<Map<String, Value>> {
    let names: Vec<String> = overlay::read(ctx, |r: &BlockPatternsRegistry| {
        if outside_init_only { r.all_raw_outside_init().keys().cloned().collect() } else { r.all_raw().keys().cloned().collect() }
    });
    // `$patterns = $this->registered_patterns` is copied before any content is loaded.
    let raws: Vec<(String, Map<String, Value>)> = names
        .into_iter()
        .filter_map(|n| {
            let raw = if outside_init_only {
                overlay::read(ctx, |r: &BlockPatternsRegistry| r.all_raw_outside_init().get(&n).cloned())
            } else {
                raw_pattern(ctx, &n)
            }?;
            Some((n, raw))
        })
        .collect();
    raws.into_iter()
        .map(|(name, mut pattern)| {
            let content = request_pattern_content(ctx, &name, &pattern);
            let hooked = apply_block_hooks_to_content(ctx, &content, Some(&Value::Object(pattern.clone())), HookedBlocksCallback::InsertAndSetIgnored);
            pattern.insert("content".into(), Value::String(hooked));
            pattern
        })
        .collect()
}

/// `register_block_pattern_category( $category_name, $category_properties )` while handling
/// a request.
pub fn register_block_pattern_category_at_request(ctx: &Ctx, category_name: &str, props: Map<String, Value>) -> bool {
    let action = current_action(ctx);
    overlay::write(ctx, |r: &mut BlockPatternCategoriesRegistry| r.register_during(category_name, props, action.as_deref()))
}

/// `unregister_block_pattern_category( $category_name )` while handling a request.
pub fn unregister_block_pattern_category_at_request(ctx: &Ctx, category_name: &str) -> bool {
    if !is_block_pattern_category_registered(ctx, category_name) {
        doing_it_wrong(
            "WP_Block_Pattern_Categories_Registry::unregister",
            &format!("Block pattern category \"{category_name}\" not found."),
            "5.5.0",
        );
        return false;
    }
    overlay::write(ctx, |r: &mut BlockPatternCategoriesRegistry| r.unregister(category_name))
}

/// `WP_Block_Pattern_Categories_Registry::get_instance()->is_registered( $name )`.
pub fn is_block_pattern_category_registered(ctx: &Ctx, category_name: &str) -> bool {
    overlay::read(ctx, |r: &BlockPatternCategoriesRegistry| r.is_registered(category_name))
}

/// `WP_Block_Pattern_Categories_Registry::get_instance()->get_registered( $name )`.
pub fn get_registered_block_pattern_category(ctx: &Ctx, category_name: &str) -> Option<Map<String, Value>> {
    overlay::read(ctx, |r: &BlockPatternCategoriesRegistry| r.get_registered(category_name).cloned())
}

/// `WP_Block_Pattern_Categories_Registry::get_instance()->get_all_registered( $outside_init_only )`.
pub fn get_all_registered_block_pattern_categories(ctx: &Ctx, outside_init_only: bool) -> Vec<Map<String, Value>> {
    overlay::read(ctx, |r: &BlockPatternCategoriesRegistry| if outside_init_only { r.get_all_registered_outside_init() } else { r.get_all_registered() })
}

/// Static state of `resolve_pattern_blocks()`.
#[derive(Default)]
struct ResolveState {
    inner_content: Option<Vec<Option<String>>>,
    seen_refs: HashSet<String>,
}

/// `resolve_pattern_blocks( $blocks )` — replaces `core/pattern` blocks with the parsed
/// content of the referenced (registered) patterns, recursively.
pub fn resolve_pattern_blocks(ctx: &Ctx, blocks: Vec<ParsedBlock>) -> Vec<ParsedBlock> {
    let mut st = ResolveState::default();
    resolve(ctx, blocks, &mut st)
}

fn resolve(ctx: &Ctx, mut blocks: Vec<ParsedBlock>, st: &mut ResolveState) -> Vec<ParsedBlock> {
    let mut i = 0;
    while i < blocks.len() {
        if blocks[i].block_name.as_deref() == Some("core/pattern") {
            let slug = blocks[i].attr("slug").filter(|s| !crate::php_json::php_empty(s)).map(rf_core::php::to_php_string);
            let Some(slug) = slug else {
                i += 1;
                continue;
            };
            if st.seen_refs.contains(&slug) {
                // Skip recursive patterns.
                blocks.remove(i);
                continue;
            }
            let pattern = get_registered_block_pattern(ctx, &slug);
            let Some(pattern) = pattern else {
                // Skip unknown patterns.
                i += 1;
                continue;
            };
            let content = pattern.get("content").map(rf_core::php::to_php_string).unwrap_or_default();
            let mut to_insert = parse_blocks(content.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']));
            // Single-root patterns become pattern instances in the editor.
            if to_insert.len() == 1 {
                let mut meta = to_insert[0].attr("metadata").cloned().filter(|m| m.is_object() || m.is_array()).unwrap_or(Value::Object(Map::new()));
                let mm = crate::php_json::ensure_object(&mut meta);
                mm.insert("patternName".into(), Value::String(slug.clone()));
                for (key, pattern_key) in [("name", "title"), ("description", "description"), ("categories", "categories")] {
                    let value = pattern
                        .get(pattern_key)
                        .filter(|v| !v.is_null())
                        .cloned()
                        .or_else(|| mm.get(key).filter(|v| !v.is_null()).cloned());
                    if let Some(value) = value.filter(rf_core::php::truthy) {
                        let sanitized = match &value {
                            Value::Array(_) | Value::Object(_) => {
                                let mut out = value.clone();
                                match &mut out {
                                    Value::Array(a) => a.iter_mut().for_each(|x| *x = Value::String(crate::hookpoints::sanitize_text_field(ctx, &rf_core::php::to_php_string(x)))),
                                    Value::Object(m) => m.values_mut().for_each(|x| *x = Value::String(crate::hookpoints::sanitize_text_field(ctx, &rf_core::php::to_php_string(x)))),
                                    _ => {}
                                }
                                out
                            }
                            other => Value::String(crate::hookpoints::sanitize_text_field(ctx, &rf_core::php::to_php_string(other))),
                        };
                        mm.insert(key.into(), sanitized);
                    }
                }
                to_insert[0].set_attr("metadata", meta);
            }
            st.seen_refs.insert(slug.clone());
            let prev = st.inner_content.take();
            let to_insert = resolve(ctx, to_insert, st);
            st.inner_content = prev;
            st.seen_refs.remove(&slug);
            let n = to_insert.len();
            blocks.splice(i..i + 1, to_insert);
            // If we have inner content, insert nulls so serialize_blocks() won't skip blocks.
            if let Some(ic) = st.inner_content.as_mut().filter(|ic| !ic.is_empty()) {
                let null_indices: Vec<usize> = ic.iter().enumerate().filter(|(_, c)| c.is_none()).map(|(k, _)| k).collect();
                let content_index = null_indices.get(i).copied().unwrap_or(0);
                if content_index < ic.len() {
                    ic.splice(content_index..content_index + 1, std::iter::repeat_n(None, n));
                }
            }
            // Skip inserted blocks.
            i += n;
        } else {
            if !blocks[i].inner_blocks.is_empty() {
                let prev = st.inner_content.replace(blocks[i].inner_content.clone());
                let inner = std::mem::take(&mut blocks[i].inner_blocks);
                blocks[i].inner_blocks = resolve(ctx, inner, st);
                blocks[i].inner_content = st.inner_content.take().unwrap_or_default();
                st.inner_content = prev;
            }
            i += 1;
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_patterns() {
        let mut c = BlockPatternCategoriesRegistry::default();
        for (n, l, d) in CORE_PATTERN_CATEGORIES {
            c.register(n, json!({"label": l, "description": d}).as_object().unwrap().clone());
        }
        assert_eq!(c.get_all_registered().len(), 21);
        assert_eq!(c.get_registered("query").unwrap()["label"], json!("Posts"));
        let mut p = BlockPatternsRegistry::default();
        assert!(!p.register("x/y", Map::new()));
        assert!(p.register("x/y", json!({"title": "T", "content": "<p>x</p>"}).as_object().unwrap().clone()));
        assert_eq!(p.get_raw("x/y").unwrap()["name"], json!("x/y"));
        assert_eq!(core_block_patterns().len(), 11);
        assert_eq!(strip_php_header("<?php\n/**\n * Title: X\n */\n?>\n<!-- wp:p /-->"), "<!-- wp:p /-->");
    }
}
