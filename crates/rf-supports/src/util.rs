//! Shared helpers for the block supports: PHP array semantics on [`Value`]s, the
//! `wp_unique_id()` family (functions.php), the parsed-block bookkeeping that makes
//! `render_block_data` additions such as `parentLayout` visible to `render_block`
//! filters, and thin wrappers around rf-themejson's style engine.

use indexmap::IndexMap;
use rf_blocks::block_type::BlockType;
use rf_blocks::parser::ParsedBlock;
use rf_core::{Ctx, Map, Value};
use rf_themejson::blocks::BlockTypeInfo;
use rf_themejson::style_engine::{
    CssDeclarations, StyleEngineOptions, StyleEngineOutput, StylesheetOptions,
};
use std::collections::HashMap;
use std::sync::Arc;

// ---------------------------------------------------------------------------------------
// PHP array helpers
// ---------------------------------------------------------------------------------------

/// `$v[ $k ]` on a PHP array represented as a map or a list (`None` when missing).
pub fn aget<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key),
        Value::Array(a) => key
            .parse::<usize>()
            .ok()
            .filter(|i| i.to_string() == key)
            .and_then(|i| a.get(i)),
        _ => None,
    }
}

/// `$v[k1][k2]... ?? null` — the nested value when set and not null (`isset()` semantics).
pub fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = v;
    for k in path {
        cur = aget(cur, k)?;
    }
    if cur.is_null() { None } else { Some(cur) }
}

/// `isset( $v[k1][k2]... )`.
pub fn isset(v: &Value, path: &[&str]) -> bool {
    get(v, path).is_some()
}

/// `$v[k1][k2]... ?? null` as an owned value (`Value::Null` when unset).
pub fn get_or_null(v: &Value, path: &[&str]) -> Value {
    get(v, path).cloned().unwrap_or(Value::Null)
}

/// PHP `empty()`.
pub fn empty(v: &Value) -> bool {
    rf_blocks::php_json::php_empty(v)
}

/// PHP `empty()` of an optional value (missing = empty).
pub fn empty_opt(v: Option<&Value>) -> bool {
    v.is_none_or(empty)
}

/// `is_array()`.
pub fn is_array(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

/// PHP `(string)` cast.
pub fn to_s(v: &Value) -> String {
    rf_core::php::to_php_string(v)
}

/// PHP truthiness.
pub fn truthy(v: &Value) -> bool {
    rf_core::php::truthy(v)
}

/// `is_scalar( $v ) && ! is_bool( $v )`.
pub fn is_string_or_number(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_))
}

/// The entries of a PHP array (lists are keyed by position).
pub fn entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x)).collect(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x))
            .collect(),
        _ => Vec::new(),
    }
}

/// The values of a PHP array.
pub fn values(v: &Value) -> Vec<&Value> {
    rf_blocks::php_json::php_values(v)
}

/// `array_key_exists( $key, $v )`.
pub fn key_exists(v: &Value, key: &str) -> bool {
    aget(v, key).is_some()
}

/// Converts a PHP array value to a map (lists become index-keyed maps).
pub fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), x.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// `_wp_array_set( $v, $path, $value )`.
pub fn array_set(v: &mut Value, path: &[&str], value: Value) {
    rf_blocks::php_json::wp_array_set(v, path, value);
}

/// `array_replace( $base, $replacements )` on maps.
pub fn array_replace(base: &Value, replacements: &Value) -> Value {
    rf_themejson::arr::array_replace(base, replacements)
}

/// `array_replace_recursive( $base, $replacements )`.
pub fn array_replace_recursive(base: &Value, replacements: &Value) -> Value {
    rf_themejson::arr::array_replace_recursive(base, replacements)
}

/// PHP `trim()` with the default character list.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// PHP `json_encode()` (default flags) of a PHP array value.
pub fn php_json_encode(v: &Value) -> String {
    rf_blocks::php_json::php_json_encode_default(v)
}

/// PHP `md5()`.
pub fn md5(s: &str) -> String {
    rf_core::util::md5_hex(s.as_bytes())
}

/// `_wp_to_kebab_case()`.
pub fn wp_to_kebab_case(s: &str) -> String {
    rf_themejson::util::wp_to_kebab_case(s)
}

/// `sanitize_title( $title )` (context `save`).
pub fn sanitize_title(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_title(ctx, s, "", "save")
}

/// `sanitize_key( $key )`.
pub fn sanitize_key(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_key(ctx, s)
}

/// `safecss_filter_attr( $css )`.
pub fn safecss_filter_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::kses::safecss_filter_attr(ctx, s)
}

/// `esc_attr( $text )`.
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::esc_attr(ctx, s)
}

/// `strtok()` over the class attribute: the first token starting with `prefix`.
pub fn find_prefixed_class(class_attr: &str, prefix: &str) -> Option<String> {
    class_attr
        .split([' ', '\t', '\x0C', '\r', '\n'])
        .filter(|t| !t.is_empty())
        .find(|t| t.starts_with(prefix))
        .map(str::to_string)
}

// ---------------------------------------------------------------------------------------
// Block types
// ---------------------------------------------------------------------------------------

/// `WP_Block_Type_Registry::get_instance()->get_registered( $name )`.
pub fn get_block_type(ctx: &Ctx, name: Option<&str>) -> Option<Arc<BlockType>> {
    name.and_then(|n| rf_blocks::get_block_type(ctx, n))
}

/// `$block['blockName']` of a parsed block value.
pub fn block_name(block: &Value) -> Option<&str> {
    aget(block, "blockName").and_then(Value::as_str)
}

/// `block_has_support( $block_type, $feature, $default )` with a boolean default.
pub fn has_support(bt: Option<&BlockType>, feature: &[&str], default: bool) -> bool {
    rf_blocks::block_has_support(bt, feature, Value::Bool(default))
}

/// `wp_should_skip_block_supports_serialization( $block_type, $feature_set, $feature )`.
pub fn skip_serialization(
    bt: Option<&BlockType>,
    feature_set: &str,
    feature: Option<&str>,
) -> bool {
    rf_blocks::wp_should_skip_block_supports_serialization(bt, feature_set, feature)
}

/// `$block_type->supports` as a PHP value (`null` when unset).
pub fn supports_value(bt: &BlockType) -> Value {
    bt.supports
        .clone()
        .map(Value::Object)
        .unwrap_or(Value::Null)
}

/// `$block_type->supports[k1][k2]... ?? null`.
pub fn supports_get(bt: &BlockType, path: &[&str]) -> Value {
    match path.split_first() {
        None => get_or_null(&supports_value(bt), path),
        Some(_) => supports_ref(bt, path).cloned().unwrap_or(Value::Null),
    }
}

/// `$block_type->supports[k1][k2]... ?? null` borrowed (no copy of the supports map); `None`
/// for an empty path, a missing key or `null`.
pub fn supports_ref<'a>(bt: &'a BlockType, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    get(bt.supports.as_ref()?.get(*first)?, rest)
}

/// The parts of an rf-blocks [`BlockType`] that rf-themejson's selector helpers need.
pub fn block_type_info(bt: &BlockType) -> BlockTypeInfo {
    BlockTypeInfo {
        name: bt.name.clone(),
        supports: bt
            .supports
            .clone()
            .map(Value::Object)
            .unwrap_or(Value::Array(vec![])),
        selectors: if bt.selectors.is_empty() {
            Value::Array(vec![])
        } else {
            Value::Object(bt.selectors.clone())
        },
        styles: Value::Array(bt.styles.clone()),
    }
}

/// `wp_get_block_css_selector( $block_type, $target, $fallback )`.
pub fn wp_get_block_css_selector(bt: &BlockType, target: &str, fallback: bool) -> Option<String> {
    rf_themejson::blocks::wp_get_block_css_selector(&block_type_info(bt), target, fallback)
}

/// Names of the block styles registered for a block (`WP_Block_Styles_Registry::
/// get_registered_styles_for_block()`), from both registries RustFolio keeps: rf-blocks'
/// boot registry and rf-themejson's request registry.
pub fn registered_block_style_names(ctx: &Ctx, block_name: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Some(reg) = ctx.reg::<rf_blocks::BlockStylesRegistry>() {
        for (_, props) in reg.get_registered_styles_for_block(block_name) {
            if let Some(n) = props.get("name").map(to_s) {
                names.push(n);
            }
        }
    }
    let reg = rf_themejson::blocks::block_styles_registry(ctx);
    for (_, props) in reg.borrow().get_registered_styles_for_block(block_name) {
        if let Some(n) = aget(&props, "name").map(to_s)
            && !names.contains(&n)
        {
            names.push(n);
        }
    }
    names
}

// ---------------------------------------------------------------------------------------
// wp_unique_id() and friends (functions.php)
// ---------------------------------------------------------------------------------------

/// Per-request counters of `wp_unique_id()` (`static $id_counter`) and
/// `wp_unique_prefixed_id()` (`static $id_counters`).
#[derive(Debug, Default)]
pub struct UniqueIdCounters {
    /// `wp_unique_id()`'s single counter.
    pub counter: u64,
    /// `wp_unique_prefixed_id()`'s per-prefix counters.
    pub prefixed: HashMap<String, u64>,
}

/// A `wp_unique_id()` implementation shared with other crates.
pub type UniqueIdFn = std::sync::Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;

/// Pluggable slot: PHP's `wp_unique_id()` has ONE `static $id_counter` per request, shared by
/// every caller (block supports, core blocks, admin screens ...). The integrator should point
/// this at the single shared counter (`b.registry::<UniqueIdSlot>().wp_unique_id = Some(..)`)
/// so ids generated here (`wp-container-N`, `is-style-x--N`, duotone `wp-duotone-…-N`)
/// interleave with the other crates' ids exactly like PHP. Fallback: [`UniqueIdCounters`].
#[derive(Clone, Default)]
pub struct UniqueIdSlot {
    /// Replacement for `wp_unique_id( $prefix )`.
    pub wp_unique_id: Option<UniqueIdFn>,
}

/// `wp_unique_id( $prefix )` — unique within the request (via [`UniqueIdSlot`] when set,
/// otherwise rf-core's single shared counter, like PHP's one `static $id_counter`).
pub fn wp_unique_id(ctx: &Ctx, prefix: &str) -> String {
    if let Some(f) = ctx
        .reg::<UniqueIdSlot>()
        .and_then(|s| s.wp_unique_id.clone())
    {
        return f(ctx, prefix);
    }
    rf_core::util::wp_unique_id(ctx, prefix)
}

/// `wp_unique_prefixed_id( $prefix )` — unique per prefix within the request (rf-core's
/// shared counters).
pub fn wp_unique_prefixed_id(ctx: &Ctx, prefix: &str) -> String {
    rf_core::util::wp_unique_prefixed_id(ctx, prefix)
}

/// `wp_unique_id_from_values( $data, $prefix )` — prefix + the first 8 hex chars of the
/// MD5 of `wp_json_encode( $data )`.
pub fn wp_unique_id_from_values(data: &Value, prefix: &str) -> String {
    if empty(data) {
        tracing::debug!(
            "_doing_it_wrong: wp_unique_id_from_values(): The $data parameter must not be empty."
        );
    }
    let serialized = php_json_encode(data);
    format!("{prefix}{}", &md5(&serialized)[..8])
}

// ---------------------------------------------------------------------------------------
// Parsed blocks as seen by render_block filters
// ---------------------------------------------------------------------------------------

/// Parsed blocks as returned by the `render_block_data` filters, kept until the matching
/// `render_block` run.
///
/// rf-blocks converts the filtered parsed block back into a [`ParsedBlock`], which only
/// keeps the five standard keys; WordPress keeps the array as returned, so keys added by
/// `render_block_data` callbacks (`parentLayout` from `wp_add_parent_layout_to_parsed_block()`)
/// reach the `render_block` filters. This stack restores them: see [`effective_block`].
#[derive(Debug, Default)]
pub struct ParsedBlockStack {
    entries: Vec<(Value, Value)>,
}

/// `render_block_data` callback at the last priority: remembers the final parsed block.
pub fn capture_render_block_data(ctx: &Ctx, value: &Value) {
    let Some(pb) = ParsedBlock::from_value(value) else {
        return;
    };
    let key = pb.to_value();
    ctx.st::<ParsedBlockStack>()
        .borrow_mut()
        .entries
        .push((key, value.clone()));
}

/// The parsed block as WordPress passes it to `render_block` filters (`$block`). rf-blocks
/// already passes the filtered array with its extra keys (`Block::parsed_block_extra`), so
/// this returns `block` unchanged unless something still uses [`capture_render_block_data`].
pub fn effective_block<'a>(ctx: &Ctx, block: &'a Value) -> std::borrow::Cow<'a, Value> {
    let Some(st) = ctx.state.try_get::<ParsedBlockStack>() else {
        return std::borrow::Cow::Borrowed(block);
    };
    let s = st.borrow();
    for (key, full) in s.entries.iter().rev() {
        if rf_blocks::php_json::php_identical(key, block) {
            return std::borrow::Cow::Owned(full.clone());
        }
    }
    std::borrow::Cow::Borrowed(block)
}

/// `render_block` callback at the last priority: forgets the block's entry (and stale
/// entries above it).
pub fn release_render_block(ctx: &Ctx, block: &Value) {
    let st = ctx.st::<ParsedBlockStack>();
    let mut s = st.borrow_mut();
    if let Some(pos) = s
        .entries
        .iter()
        .rposition(|(key, _)| rf_blocks::php_json::php_identical(key, block))
    {
        s.entries.truncate(pos);
    }
}

// ---------------------------------------------------------------------------------------
// Style engine glue
// ---------------------------------------------------------------------------------------

/// `wp_style_engine_get_styles( $block_styles, $options )`.
///
/// Values are passed through unchanged: like PHP, numeric (non-string) values end up in the
/// `declarations` member but are dropped from the compiled CSS.
pub fn style_engine_get_styles(
    ctx: &Ctx,
    block_styles: &Value,
    options: &StyleEngineOptions,
) -> StyleEngineOutput {
    rf_themejson::style_engine::wp_style_engine_get_styles(ctx, block_styles, options)
}

/// `wp_style_engine_get_styles( $block_styles )` (no options).
pub fn get_styles(ctx: &Ctx, block_styles: &Value) -> StyleEngineOutput {
    style_engine_get_styles(ctx, block_styles, &StyleEngineOptions::default())
}

/// `wp_style_engine_get_styles( $block_styles, array( 'convert_vars_to_classnames' => true ) )`.
pub fn get_styles_with_classnames(ctx: &Ctx, block_styles: &Value) -> StyleEngineOutput {
    style_engine_get_styles(
        ctx,
        block_styles,
        &StyleEngineOptions {
            convert_vars_to_classnames: true,
            ..Default::default()
        },
    )
}

/// `wp_style_engine_get_styles( $block_styles, array( 'selector' => $selector, 'context' => $context ) )`.
pub fn get_styles_for_selector(
    ctx: &Ctx,
    block_styles: &Value,
    selector: &str,
    context: &str,
) -> StyleEngineOutput {
    style_engine_get_styles(
        ctx,
        block_styles,
        &StyleEngineOptions {
            selector: Some(selector.to_string()),
            context: Some(context.to_string()),
            convert_vars_to_classnames: false,
        },
    )
}

/// The declarations of a [`Rule`]: a plain `property => value` array, or a
/// `WP_Style_Engine_CSS_Declarations` instance (which may carry `!important` options).
#[derive(Debug, Clone)]
pub enum RuleDeclarations {
    /// `array( $property => $value, ... )`.
    Map(Vec<(String, Value)>),
    /// `new WP_Style_Engine_CSS_Declarations( ... )`.
    Object(CssDeclarations),
}

/// One CSS rule for [`stylesheet_from_css_rules`] (`array( 'selector' => ..., 'declarations'
/// => ..., 'rules_group' => ... )`).
#[derive(Debug, Clone)]
pub struct Rule {
    /// `selector`
    pub selector: String,
    /// `declarations`
    pub declarations: RuleDeclarations,
    /// `rules_group`
    pub rules_group: Option<String>,
}

impl Rule {
    /// A rule with plain declarations and no rules group.
    pub fn new(selector: impl Into<String>, declarations: Vec<(&str, Value)>) -> Self {
        Rule {
            selector: selector.into(),
            declarations: RuleDeclarations::Map(
                declarations
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect(),
            ),
            rules_group: None,
        }
    }

    /// A rule with plain declarations (owned keys).
    pub fn from_pairs(
        selector: impl Into<String>,
        declarations: Vec<(String, Value)>,
        rules_group: Option<String>,
    ) -> Self {
        Rule {
            selector: selector.into(),
            declarations: RuleDeclarations::Map(declarations),
            rules_group,
        }
    }

    /// Sets `rules_group`.
    pub fn with_rules_group(mut self, rules_group: Option<String>) -> Self {
        self.rules_group = rules_group;
        self
    }

    /// The rule as the PHP array (`wp_json_encode()` input).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("selector".into(), Value::String(self.selector.clone()));
        let decls = match &self.declarations {
            RuleDeclarations::Map(d) => Value::Object(d.iter().cloned().collect()),
            RuleDeclarations::Object(_) => Value::Object(Map::new()),
        };
        m.insert("declarations".into(), decls);
        if let Some(g) = &self.rules_group {
            m.insert("rules_group".into(), Value::String(g.clone()));
        }
        Value::Object(m)
    }
}

/// `wp_style_engine_get_stylesheet_from_css_rules( $rules, array( 'context' => $context,
/// 'prettify' => $prettify ) )` on rf-themejson's style engine (`prettify: None` =
/// `SCRIPT_DEBUG`).
pub fn stylesheet_from_css_rules(
    ctx: &Ctx,
    rules: &[Rule],
    context: Option<&str>,
    prettify: Option<bool>,
) -> String {
    use rf_themejson::style_engine::{
        CssRule, StyleEngineStores, compile_stylesheet_from_css_rules,
    };
    if rules.is_empty() {
        return String::new();
    }
    let mut objects = Vec::new();
    for r in rules {
        let decls = match &r.declarations {
            RuleDeclarations::Map(d) => {
                if d.is_empty() {
                    continue;
                }
                let m: IndexMap<String, Value> = d.iter().cloned().collect();
                CssDeclarations::from_map(ctx, &m)
            }
            RuleDeclarations::Object(o) => o.clone(),
        };
        if r.selector.is_empty() || r.selector == "0" {
            continue;
        }
        let group = r.rules_group.clone().unwrap_or_default();
        if let Some(context) = context.filter(|c| !c.is_empty() && *c != "0") {
            let st = ctx.st::<StyleEngineStores>();
            let mut stores = st.borrow_mut();
            if let Some(rule) = stores.get_store(context).add_rule(ctx, &r.selector, &group) {
                rule.add_declarations(ctx, &decls);
            }
        }
        objects.push(CssRule::new(ctx, &r.selector, &decls, &group));
    }
    if objects.is_empty() {
        return String::new();
    }
    let opts = StylesheetOptions {
        context: context.map(str::to_string),
        optimize: false,
        prettify,
    };
    compile_stylesheet_from_css_rules(ctx, objects, &opts)
}

/// Exports rf-themejson's per-request style engine stores (where every block support stores
/// its rules) as rf-assets external stores, so `wp_enqueue_stored_styles()` prints them in the
/// `core-block-supports` inline style. Installed by [`crate::register`] into
/// `rf_assets::env::AssetProviders::style_engine_stores` when no provider is set.
pub fn themejson_style_engine_stores(
    ctx: &Ctx,
) -> Vec<(String, Vec<rf_assets::env::ExternalCssRule>)> {
    let st = ctx.st::<rf_themejson::style_engine::StyleEngineStores>();
    let stores = st.borrow();
    stores
        .get_stores()
        .iter()
        .map(|(name, store)| {
            let rules = store
                .get_all_rules()
                .iter()
                .map(|r| {
                    let decls = r.get_declarations();
                    rf_assets::env::ExternalCssRule {
                        selector: r.get_selector().to_string(),
                        rules_group: r.get_rules_group().to_string(),
                        declarations: decls
                            .get_declarations()
                            .iter()
                            .map(|(p, v)| {
                                (
                                    p.clone(),
                                    v.clone(),
                                    decls
                                        .get_declaration_options()
                                        .get(p)
                                        .is_some_and(|o| o.important),
                                )
                            })
                            .collect(),
                    }
                })
                .collect();
            (name.clone(), rules)
        })
        .collect()
}

/// `wp_style_engine_get_stylesheet_from_context( 'block-supports' )` as printed by rf-assets
/// (`prettify: None` = `SCRIPT_DEBUG`).
pub fn block_supports_stylesheet(ctx: &Ctx, prettify: Option<bool>) -> String {
    rf_assets::style_engine::wp_style_engine_get_stylesheet_from_context(
        ctx,
        "block-supports",
        &rf_assets::style_engine::StyleEngineOptions {
            prettify,
            ..Default::default()
        },
    )
}

/// `SCRIPT_DEBUG`.
pub fn script_debug(ctx: &Ctx) -> bool {
    ctx.cfg().constant_bool("SCRIPT_DEBUG", false)
}

/// The first tag of `html` with `f` applied, like the many
/// `$tags = new WP_HTML_Tag_Processor( $html ); if ( $tags->next_tag() ) { ... }` blocks.
/// Returns `get_updated_html()` (the input unchanged when there is no tag).
pub fn on_first_tag(html: &str, f: impl FnOnce(&mut rf_html::TagProcessor)) -> String {
    let mut p = rf_html::TagProcessor::new(html);
    if p.next_tag(()) {
        f(&mut p);
    }
    p.get_updated_html()
}

/// `regex::Regex::new( $pattern )` compiled once per process: patterns built at runtime
/// (from a tag name or a font size) are cached instead of being compiled on every render.
/// `None` when the pattern does not compile (PHP's `preg_*` would fail). At most 1,024
/// patterns are kept; later ones are compiled without caching.
pub fn cached_regex(pattern: &str) -> Option<regex::Regex> {
    static CACHE: once_cell::sync::Lazy<std::sync::Mutex<HashMap<String, Option<regex::Regex>>>> =
        once_cell::sync::Lazy::new(Default::default);
    if let Some(re) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(pattern) {
        return re.clone();
    }
    let re = regex::Regex::new(pattern).ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() < 1024 {
        cache.insert(pattern.to_string(), re.clone());
    }
    re
}
