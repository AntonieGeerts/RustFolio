//! Server side of the Interactivity API.
//!
//! Ports `wp-includes/interactivity-api/class-wp-interactivity-api.php` (`WP_Interactivity_API`),
//! `class-wp-interactivity-api-directives-processor.php`
//! (`WP_Interactivity_API_Directives_Processor`) and `interactivity-api.php` (the
//! `wp_interactivity_*()` functions).
//!
//! The per-request `WP_Interactivity_API` instance (PHP global `$wp_interactivity`) lives in
//! `ctx.st::<InteractivityApi>()`. Derived state, which PHP expresses as closures stored in
//! the state array, is registered with [`wp_interactivity_state_derived`]: a placeholder
//! (`{}`, which is what PHP's `json_encode()` prints for a `Closure`) is stored at the path
//! and the Rust closure is invoked whenever a directive reference reaches it.

use crate::TagProcessor;
use crate::elements::is_void;
use crate::esc;
use crate::json::{self, JsonFlags};
use crate::tag_processor::{doing_it_wrong, sub};
use crate::types::*;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

// =========================================================================================
// WP_Interactivity_API_Directives_Processor
// =========================================================================================

/// `WP_Interactivity_API_Directives_Processor::TAGS_THAT_DONT_VISIT_CLOSER_TAG`.
pub const TAGS_THAT_DONT_VISIT_CLOSER_TAG: &[&str] = &[
    "SCRIPT", "IFRAME", "NOEMBED", "NOFRAMES", "STYLE", "TEXTAREA", "TITLE", "XMP",
];

static BALANCED_BOOKMARK_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Port of `WP_Interactivity_API_Directives_Processor` (extends the Tag Processor).
#[derive(Clone, Debug)]
pub struct DirectivesProcessor {
    /// The underlying Tag Processor.
    pub p: TagProcessor,
}

impl std::ops::Deref for DirectivesProcessor {
    type Target = TagProcessor;
    fn deref(&self) -> &TagProcessor {
        &self.p
    }
}
impl std::ops::DerefMut for DirectivesProcessor {
    fn deref_mut(&mut self) -> &mut TagProcessor {
        &mut self.p
    }
}

impl DirectivesProcessor {
    /// `new WP_Interactivity_API_Directives_Processor( $html )`.
    pub fn new(html: impl Into<String>) -> Self {
        DirectivesProcessor {
            p: TagProcessor::new(html),
        }
    }

    /// `get_content_between_balanced_template_tags()`.
    pub fn get_content_between_balanced_template_tags(&mut self) -> Option<String> {
        if self.p.get_tag().as_deref() != Some("TEMPLATE") {
            return None;
        }
        let (after_opener_tag, before_closer_tag) =
            self.get_after_opener_tag_and_before_closer_tag_positions(false)?;
        Some(
            sub(
                self.p.html(),
                after_opener_tag,
                before_closer_tag.saturating_sub(after_opener_tag),
            )
            .into_owned(),
        )
    }

    /// `set_content_between_balanced_tags()` — the content is escaped with `esc_html()`.
    pub fn set_content_between_balanced_tags(&mut self, new_content: &str) -> bool {
        let Some((after_opener_tag, before_closer_tag)) =
            self.get_after_opener_tag_and_before_closer_tag_positions(true)
        else {
            return false;
        };
        self.p.add_lexical_update(TextReplacement::new(
            after_opener_tag,
            before_closer_tag.saturating_sub(after_opener_tag),
            esc::esc_html(new_content),
        ));
        true
    }

    /// `append_content_after_template_tag_closer()`.
    pub fn append_content_after_template_tag_closer(&mut self, new_content: &str) -> bool {
        if new_content.is_empty()
            || new_content == "0"
            || self.p.get_tag().as_deref() != Some("TEMPLATE")
            || !self.p.is_tag_closer()
        {
            return false;
        }
        self.p.get_updated_html();
        let bookmark = "append_content_after_template_tag_closer";
        self.p.set_bookmark(bookmark);
        let Some(span) = self.p.get_bookmark(bookmark) else {
            return false;
        };
        let after_closing_tag = span.start + span.length;
        self.p.release_bookmark(bookmark);
        self.p
            .add_lexical_update(TextReplacement::new(after_closing_tag, 0, new_content));
        true
    }

    fn get_after_opener_tag_and_before_closer_tag_positions(
        &mut self,
        rewind: bool,
    ) -> Option<(usize, usize)> {
        self.p.get_updated_html();
        let (opener_tag, closer_tag) = self.get_balanced_tag_bookmarks()?;
        let opener = self.p.get_bookmark(&opener_tag)?;
        let closer = self.p.get_bookmark(&closer_tag)?;
        let after_opener_tag = opener.start + opener.length;
        let before_closer_tag = closer.start;
        if rewind {
            self.p.seek(&opener_tag);
        }
        self.p.release_bookmark(&opener_tag);
        self.p.release_bookmark(&closer_tag);
        Some((after_opener_tag, before_closer_tag))
    }

    fn get_balanced_tag_bookmarks(&mut self) -> Option<(String, String)> {
        let i = BALANCED_BOOKMARK_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        let opener_tag = format!("opener_tag_of_balanced_tag_{i}");
        self.p.set_bookmark(&opener_tag);
        if !self.next_balanced_tag_closer_tag() {
            self.p.release_bookmark(&opener_tag);
            return None;
        }
        let i = BALANCED_BOOKMARK_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        let closer_tag = format!("closer_tag_of_balanced_tag_{i}");
        self.p.set_bookmark(&closer_tag);
        Some((opener_tag, closer_tag))
    }

    /// `skip_to_tag_closer()`.
    pub fn skip_to_tag_closer(&mut self) -> bool {
        let mut depth: i64 = 1;
        let tag_name = self.p.get_tag();
        while depth > 0 && self.p.next_tag(TagQuery::new().visit_closers()) {
            if !self.p.is_tag_closer()
                && self
                    .p
                    .get_attribute_names_with_prefix("data-wp-")
                    .is_some_and(|v| !v.is_empty())
            {
                doing_it_wrong(
                    "WP_Interactivity_API_Directives_Processor::skip_to_tag_closer",
                    &format!(
                        "Interactivity directives were detected inside an incompatible {} tag. These directives will be ignored in the server side render.",
                        tag_name.clone().unwrap_or_default()
                    ),
                    "6.6.0",
                );
            }
            if self.p.get_tag() == tag_name {
                if self.p.has_self_closing_flag() {
                    continue;
                }
                depth += if self.p.is_tag_closer() { -1 } else { 1 };
            }
        }
        depth == 0
    }

    /// `next_balanced_tag_closer_tag()`.
    pub fn next_balanced_tag_closer_tag(&mut self) -> bool {
        let mut depth = 0;
        let Some(tag_name) = self.p.get_tag() else {
            return false;
        };
        if !self.has_and_visits_its_closer_tag() {
            return false;
        }
        let q = TagQuery::new().tag_name(&tag_name).visit_closers();
        while self.p.next_tag(&q) {
            if !self.p.is_tag_closer() {
                depth += 1;
                continue;
            }
            if depth == 0 {
                return true;
            }
            depth -= 1;
        }
        false
    }

    /// `has_and_visits_its_closer_tag()`.
    pub fn has_and_visits_its_closer_tag(&self) -> bool {
        match self.p.get_tag() {
            Some(t) => !is_void(&t) && !TAGS_THAT_DONT_VISIT_CLOSER_TAG.contains(&t.as_str()),
            None => false,
        }
    }
}

// =========================================================================================
// PHP array helpers over `Value`
// =========================================================================================

fn php_empty(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// Ordered key/value view of a PHP array represented as a JSON list or object.
fn entries_of(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => vec![],
    }
}

fn from_entries(e: Vec<(String, Value)>, empty_like: &Value) -> Value {
    if e.is_empty() {
        return match empty_like {
            Value::Object(_) => Value::Object(Map::new()),
            _ => Value::Array(vec![]),
        };
    }
    if e.iter().enumerate().all(|(i, (k, _))| *k == i.to_string()) {
        return Value::Array(e.into_iter().map(|(_, v)| v).collect());
    }
    Value::Object(e.into_iter().collect())
}

fn is_php_array(v: &Value) -> bool {
    matches!(v, Value::Array(_) | Value::Object(_))
}

/// PHP `array_replace_recursive( $base, $replacements )` over `Value`s.
pub fn array_replace_recursive(base: &Value, replacements: &Value) -> Value {
    let mut out: IndexMap<String, Value> = entries_of(base).into_iter().collect();
    for (k, v) in entries_of(replacements) {
        match out.get(&k) {
            Some(existing) if is_php_array(existing) && is_php_array(&v) => {
                let merged = array_replace_recursive(existing, &v);
                out.insert(k, merged);
            }
            _ => {
                out.insert(k, v);
            }
        }
    }
    let empty_like = if matches!(base, Value::Object(_)) {
        base
    } else {
        replacements
    };
    from_entries(out.into_iter().collect(), empty_like)
}

/// `isset( $array[ $key ] )` for a PHP array value: present and not null.
fn php_isset<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    let found = match v {
        Value::Object(m) => m.get(key),
        Value::Array(a) => {
            if crate::tag_processor::is_php_int_key(key) {
                key.parse::<usize>().ok().and_then(|i| a.get(i))
            } else {
                None
            }
        }
        _ => None,
    };
    found.filter(|v| !v.is_null())
}

fn array_is_list(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().enumerate().all(|(i, k)| *k == i.to_string()),
        _ => false,
    }
}

fn php_count(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        Value::Object(m) => m.len(),
        _ => 1,
    }
}

/// PHP 8 `$a <=> $b` for two strings (numeric strings compare numerically).
fn php_spaceship_str(a: &str, b: &str) -> std::cmp::Ordering {
    use rf_core::php::{floatval, is_numeric};
    if is_numeric(a) && is_numeric(b) {
        let (x, y) = (floatval(a.trim()), floatval(b.trim()));
        return x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
    }
    a.as_bytes().cmp(b.as_bytes())
}

// =========================================================================================
// WP_Interactivity_API
// =========================================================================================

/// A derived-state getter (a PHP `Closure` stored in the state).
pub type DerivedStateFn = Rc<dyn Fn(&Ctx) -> Value>;

/// Port of `WP_Interactivity_API` — per-request state (`ctx.st::<InteractivityApi>()`).
#[derive(Default)]
pub struct InteractivityApi {
    state_data: IndexMap<String, Value>,
    config_data: IndexMap<String, Value>,
    derived_state_closures: IndexMap<String, Vec<String>>,
    derived_fns: HashMap<String, Vec<(Vec<String>, DerivedStateFn)>>,
    has_processed_router_region: bool,
    script_modules_that_can_load_on_client_navigation: IndexMap<String, bool>,
    /// `false` entries (PHP `end()` of an empty stack) are `None`.
    namespace_stack: Option<Vec<Option<String>>>,
    context_stack: Option<Vec<Value>>,
    current_element: Option<Value>,
}

impl InteractivityApi {
    /// Whether a `data-wp-router-region` directive has been processed during this request.
    /// When true, the `wp-interactivity-router-animations` inline style
    /// ([`get_router_animation_styles`]) must be enqueued and [`print_router_markup`]
    /// printed in `wp_footer` (done by the PHP `data_wp_router_region_processor()`).
    pub fn has_processed_router_region(&self) -> bool {
        self.has_processed_router_region
    }

    /// The raw `state_data` (namespace → state).
    pub fn state_data(&self) -> &IndexMap<String, Value> {
        &self.state_data
    }

    /// The raw `config_data` (namespace → config).
    pub fn config_data(&self) -> &IndexMap<String, Value> {
        &self.config_data
    }

    /// Paths of derived state accessed during rendering, per namespace.
    pub fn derived_state_closures(&self) -> &IndexMap<String, Vec<String>> {
        &self.derived_state_closures
    }
}

fn api(ctx: &Ctx) -> Rc<RefCell<InteractivityApi>> {
    ctx.st::<InteractivityApi>()
}

/// `WP_Interactivity_API::state()` / `wp_interactivity_state()`.
///
/// `store_namespace = None` reads the namespace currently being processed (only valid
/// during directive processing). Returns the (merged) state of the namespace.
pub fn wp_interactivity_state(
    ctx: &Ctx,
    store_namespace: Option<&str>,
    state: Option<&Value>,
) -> Value {
    let api = api(ctx);
    let mut a = api.borrow_mut();
    let method = "WP_Interactivity_API::state";
    let ns: String = match store_namespace {
        Some(ns) if !ns.is_empty() && ns != "0" => ns.to_string(),
        _ => {
            if state.is_some_and(|s| !php_empty(s)) {
                doing_it_wrong(
                    method,
                    "The namespace is required when state data is passed.",
                    "6.6.0",
                );
                return Value::Array(vec![]);
            }
            if store_namespace.is_some() {
                doing_it_wrong(
                    method,
                    "The namespace should be a non-empty string.",
                    "6.6.0",
                );
                return Value::Array(vec![]);
            }
            let Some(stack) = &a.namespace_stack else {
                doing_it_wrong(
                    method,
                    "The namespace can only be omitted during directive processing.",
                    "6.6.0",
                );
                return Value::Array(vec![]);
            };
            // `end()` of an empty stack (or a `false` entry) is `false`, used as key `0`.
            stack
                .last()
                .cloned()
                .flatten()
                .unwrap_or_else(|| "0".to_string())
        }
    };
    if !a.state_data.contains_key(&ns) {
        a.state_data.insert(ns.clone(), Value::Array(vec![]));
    }
    if let Some(state) = state
        && is_php_array(state) {
            let merged = array_replace_recursive(&a.state_data[&ns], state);
            a.state_data.insert(ns.clone(), merged);
        }
    a.state_data[&ns].clone()
}

/// Registers derived state (a PHP closure in the state array) at `path` (dot-separated,
/// relative to the namespace's state, e.g. `"isOpen"` or `"menu.label"`).
///
/// The placeholder `{}` is stored in the state so that the printed store matches PHP's
/// encoding of a `Closure`; references reaching it call `f` with the namespace pushed on
/// the namespace stack (so `wp_interactivity_state(ctx, None, None)` and
/// `wp_interactivity_get_context(ctx, None)` work inside the getter).
pub fn wp_interactivity_state_derived(
    ctx: &Ctx,
    store_namespace: &str,
    path: &str,
    f: impl Fn(&Ctx) -> Value + 'static,
) {
    let segments: Vec<String> = path.split('.').map(str::to_string).collect();
    let api = api(ctx);
    let mut a = api.borrow_mut();
    let base = a
        .state_data
        .get(store_namespace)
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    let merged = set_path(&base, &segments, Value::Object(Map::new()));
    a.state_data.insert(store_namespace.to_string(), merged);
    let list = a
        .derived_fns
        .entry(store_namespace.to_string())
        .or_default();
    list.retain(|(p, _)| *p != segments);
    list.push((segments, Rc::new(f)));
}

fn set_path(base: &Value, segments: &[String], leaf: Value) -> Value {
    let Some((first, rest)) = segments.split_first() else {
        return leaf;
    };
    let mut entries: IndexMap<String, Value> = entries_of(base).into_iter().collect();
    let child = entries
        .get(first)
        .cloned()
        .filter(is_php_array)
        .unwrap_or(Value::Array(vec![]));
    let new_child = if rest.is_empty() {
        leaf
    } else {
        set_path(&child, rest, leaf)
    };
    entries.insert(first.clone(), new_child);
    from_entries(entries.into_iter().collect(), base)
}

/// `WP_Interactivity_API::config()` / `wp_interactivity_config()`.
pub fn wp_interactivity_config(ctx: &Ctx, store_namespace: &str, config: Option<&Value>) -> Value {
    let api = api(ctx);
    let mut a = api.borrow_mut();
    if !a.config_data.contains_key(store_namespace) {
        a.config_data
            .insert(store_namespace.to_string(), Value::Array(vec![]));
    }
    if let Some(config) = config
        && is_php_array(config) {
            let merged = array_replace_recursive(&a.config_data[store_namespace], config);
            a.config_data.insert(store_namespace.to_string(), merged);
        }
    a.config_data[store_namespace].clone()
}

/// `WP_Interactivity_API::get_context()` / `wp_interactivity_get_context()`.
pub fn wp_interactivity_get_context(ctx: &Ctx, store_namespace: Option<&str>) -> Value {
    let api = api(ctx);
    let a = api.borrow();
    let method = "WP_Interactivity_API::get_context";
    let Some(context_stack) = &a.context_stack else {
        doing_it_wrong(
            method,
            "The context can only be read during directive processing.",
            "6.6.0",
        );
        return Value::Array(vec![]);
    };
    let ns: Option<String> = match store_namespace {
        Some(ns) if !ns.is_empty() && ns != "0" => Some(ns.to_string()),
        Some(_) => {
            doing_it_wrong(
                method,
                "The namespace should be a non-empty string.",
                "6.6.0",
            );
            return Value::Array(vec![]);
        }
        None => a
            .namespace_stack
            .as_ref()
            .and_then(|s| s.last().cloned().flatten()),
    };
    let context = context_stack.last();
    match (ns, context) {
        (Some(ns), Some(context)) if !ns.is_empty() && ns != "0" && !php_empty(context) => {
            php_isset(context, &ns)
                .cloned()
                .unwrap_or(Value::Array(vec![]))
        }
        _ => Value::Array(vec![]),
    }
}

/// `WP_Interactivity_API::get_element()` / `wp_interactivity_get_element()` —
/// `{"attributes": {...}}` of the element whose directives are being processed.
pub fn wp_interactivity_get_element(ctx: &Ctx) -> Option<Value> {
    let api = api(ctx);
    let a = api.borrow();
    if a.current_element.is_none() {
        doing_it_wrong(
            "WP_Interactivity_API::get_element",
            "The element can only be read during directive processing.",
            "6.7.0",
        );
    }
    a.current_element.clone()
}

/// `wp_interactivity_data_wp_context()` — builds a `data-wp-context='…'` attribute.
pub fn wp_interactivity_data_wp_context(context: &Value, store_namespace: &str) -> String {
    let ns = if !store_namespace.is_empty() && store_namespace != "0" {
        format!("{}::", esc::esc_attr(store_namespace))
    } else {
        String::new()
    };
    let json = if php_empty(context) {
        "{}".to_string()
    } else {
        json::php_json_encode(context, JsonFlags::HEX_ALL)
    };
    format!("data-wp-context='{ns}{json}'")
}

/// `WP_Interactivity_API::add_client_navigation_support_to_script_module()`.
pub fn add_client_navigation_support_to_script_module(ctx: &Ctx, script_module_id: &str) {
    api(ctx)
        .borrow_mut()
        .script_modules_that_can_load_on_client_navigation
        .insert(script_module_id.to_string(), true);
}

/// `WP_Interactivity_API::add_load_on_client_navigation_attribute_to_script_modules()`
/// (`wp_script_attributes` filter).
pub fn add_load_on_client_navigation_attribute_to_script_modules(
    ctx: &Ctx,
    mut attributes: Value,
) -> Value {
    let (ty, id) = match &attributes {
        Value::Object(m) => (m.get("type").cloned(), m.get("id").cloned()),
        _ => return attributes,
    };
    let (Some(ty), Some(id)) = (ty.filter(|v| !v.is_null()), id.filter(|v| !v.is_null())) else {
        return attributes;
    };
    if ty.as_str() != Some("module") {
        return attributes;
    }
    let id = rf_core::php::to_php_string(&id);
    let id = id.strip_suffix("-js-module").unwrap_or(&id).to_string();
    let has = api(ctx)
        .borrow()
        .script_modules_that_can_load_on_client_navigation
        .contains_key(&id);
    if has
        && let Value::Object(m) = &mut attributes {
            m.insert(
                "data-wp-router-options".into(),
                Value::String(json::wp_json_encode(
                    &rf_core::json!({"loadOnClientNavigation": true}),
                )),
            );
        }
    attributes
}

/// `WP_Interactivity_API::filter_script_module_interactivity_data()` — the
/// `script_module_data_@wordpress/interactivity` filter.
pub fn filter_script_module_interactivity_data(ctx: &Ctx, data: Value) -> Value {
    let api = api(ctx);
    let a = api.borrow();
    if a.state_data.is_empty() && a.config_data.is_empty() && a.derived_state_closures.is_empty() {
        return data;
    }
    let mut data = match data {
        Value::Object(m) => m,
        Value::Array(v) => v
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Map::new(),
    };
    let config: Map<String, Value> = a
        .config_data
        .iter()
        .filter(|(_, v)| !php_empty(v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !config.is_empty() {
        data.insert("config".into(), Value::Object(config));
    }
    let state: Map<String, Value> = a
        .state_data
        .iter()
        .filter(|(_, v)| !php_empty(v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !state.is_empty() {
        data.insert("state".into(), Value::Object(state));
    }
    let derived: Map<String, Value> = a
        .derived_state_closures
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| {
            (
                k.clone(),
                Value::Array(v.iter().cloned().map(Value::String).collect()),
            )
        })
        .collect();
    if !derived.is_empty() {
        data.insert("derivedStateClosures".into(), Value::Object(derived));
    }
    Value::Object(data)
}

/// `WP_Interactivity_API::filter_script_module_interactivity_router_data()`.
pub fn filter_script_module_interactivity_router_data(data: Value) -> Value {
    let mut data = match data {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let mut i18n = match data.get("i18n") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    i18n.insert(
        "loading".into(),
        Value::String("Loading page, please wait.".into()),
    );
    i18n.insert("loaded".into(), Value::String("Page Loaded.".into()));
    data.insert("i18n".into(), Value::Object(i18n));
    Value::Object(data)
}

/// Renders the `<script type="application/json" id="wp-script-module-data-{id}">` tag the
/// way `WP_Script_Modules::print_script_module_data()` prints it (UTF-8 page), or an empty
/// string when the data is empty.
pub fn script_module_data_tag(module_id: &str, data: &Value) -> String {
    if !is_php_array(data) || php_empty(data) {
        return String::new();
    }
    let json = json::php_json_encode(data, JsonFlags::SCRIPT_MODULE_DATA);
    format!(
        "<script id=\"wp-script-module-data-{}\" type=\"application/json\">\n{json}\n</script>\n",
        esc::esc_attr(module_id)
    )
}

/// The client data printed for `@wordpress/interactivity`: applies the
/// `script_module_data_@wordpress/interactivity` filter to an empty array and renders the
/// JSON script tag (the modern replacement for the deprecated
/// `WP_Interactivity_API::print_client_interactivity_data()`).
pub fn print_client_interactivity_data(ctx: &Ctx) -> String {
    let data = rf_core::hooks::apply_filters(
        ctx,
        "script_module_data_@wordpress/interactivity",
        Value::Array(vec![]),
        &[],
    );
    script_module_data_tag("@wordpress/interactivity", &data)
}

/// Style handle registered by `data_wp_router_region_processor()`.
pub const ROUTER_ANIMATIONS_STYLE_HANDLE: &str = "wp-interactivity-router-animations";

/// `WP_Interactivity_API::get_router_animation_styles()`.
pub fn get_router_animation_styles() -> &'static str {
    "\t\t\t.wp-interactivity-router-loading-bar {\n\t\t\t\tposition: fixed;\n\t\t\t\ttop: 0;\n\t\t\t\tleft: 0;\n\t\t\t\tmargin: 0;\n\t\t\t\tpadding: 0;\n\t\t\t\twidth: 100vw;\n\t\t\t\tmax-width: 100vw !important;\n\t\t\t\theight: 4px;\n\t\t\t\tbackground-color: #000;\n\t\t\t\topacity: 0\n\t\t\t}\n\t\t\t.wp-interactivity-router-loading-bar.start-animation {\n\t\t\t\tanimation: wp-interactivity-router-loading-bar-start-animation 30s cubic-bezier(0.03, 0.5, 0, 1) forwards\n\t\t\t}\n\t\t\t.wp-interactivity-router-loading-bar.finish-animation {\n\t\t\t\tanimation: wp-interactivity-router-loading-bar-finish-animation 300ms ease-in\n\t\t\t}\n\t\t\t@keyframes wp-interactivity-router-loading-bar-start-animation {\n\t\t\t\t0% { transform: scaleX(0); transform-origin: 0 0; opacity: 1 }\n\t\t\t\t100% { transform: scaleX(1); transform-origin: 0 0; opacity: 1 }\n\t\t\t}\n\t\t\t@keyframes wp-interactivity-router-loading-bar-finish-animation {\n\t\t\t\t0% { opacity: 1 }\n\t\t\t\t50% { opacity: 1 }\n\t\t\t\t100% { opacity: 0 }\n\t\t\t}"
}

/// `WP_Interactivity_API::print_router_markup()` (returned instead of echoed).
pub fn print_router_markup() -> &'static str {
    "\t\t\t<div\n\t\t\t\tclass=\"wp-interactivity-router-loading-bar\"\n\t\t\t\tdata-wp-interactive=\"core/router/private\"\n\t\t\t\tdata-wp-class--start-animation=\"state.navigation.hasStarted\"\n\t\t\t\tdata-wp-class--finish-animation=\"state.navigation.hasFinished\"\n\t\t\t></div>"
}

/// `get_self_link()` (feed.php).
pub fn get_self_link(ctx: &Ctx) -> String {
    let home = rf_core::links::home_url(ctx, "");
    let after = home.split_once("://").map(|(_, r)| r).unwrap_or(&home);
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    rf_core::links::set_url_scheme(
        ctx,
        &format!("http://{authority}{}", ctx.req.request_uri()),
        None,
    )
}

/// `wp_interactivity_process_directives()` / `WP_Interactivity_API::process_directives()`.
pub fn wp_interactivity_process_directives(ctx: &Ctx, html: &str) -> String {
    if !html.contains("data-wp-") {
        return html.to_string();
    }
    {
        let api = api(ctx);
        let mut a = api.borrow_mut();
        a.namespace_stack = Some(vec![]);
        a.context_stack = Some(vec![]);
    }
    let result = Run { ctx }.process(html);
    {
        let api = api(ctx);
        let mut a = api.borrow_mut();
        a.namespace_stack = None;
        a.context_stack = None;
    }
    result.unwrap_or_else(|| html.to_string())
}

/// The directive processors, in `WP_Interactivity_API::$directive_processors` order.
const DIRECTIVE_PROCESSORS: &[&str] = &[
    "data-wp-interactive",
    "data-wp-router-region",
    "data-wp-context",
    "data-wp-bind",
    "data-wp-class",
    "data-wp-style",
    "data-wp-text",
    "data-wp-each",
];

/// `parse_directive_name()` result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedDirective {
    /// `prefix`
    pub prefix: String,
    /// `suffix`
    pub suffix: Option<String>,
    /// `unique_id`
    pub unique_id: Option<String>,
}

/// `WP_Interactivity_API::parse_directive_name()`.
pub fn parse_directive_name(directive_name: &str) -> Option<ParsedDirective> {
    let name = directive_name.get(8..).unwrap_or("");
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return None;
    }
    let suffix_index = name.find("--");
    if suffix_index == Some(0) || name.starts_with('-') {
        return None;
    }
    let Some(suffix_index) = suffix_index else {
        return Some(ParsedDirective {
            prefix: name.to_string(),
            suffix: None,
            unique_id: None,
        });
    };
    let prefix = name[..suffix_index].to_string();
    let remaining = &name[suffix_index..];
    if remaining.bytes().take_while(|&c| c == b'-').count() == 3 {
        let unique_id = &remaining[3..];
        return Some(ParsedDirective {
            prefix,
            suffix: None,
            unique_id: if unique_id.is_empty() {
                None
            } else {
                Some(unique_id.to_string())
            },
        });
    }
    let suffix = &remaining[2..];
    if let Some(uid_index) = suffix.find("---")
        && suffix.as_bytes().get(uid_index + 3) != Some(&b'-') {
            let unique_id = &suffix[uid_index + 3..];
            let suffix = &suffix[..uid_index];
            return Some(ParsedDirective {
                prefix,
                suffix: if suffix.is_empty() {
                    None
                } else {
                    Some(suffix.to_string())
                },
                unique_id: if unique_id.is_empty() {
                    None
                } else {
                    Some(unique_id.to_string())
                },
            });
        }
    Some(ParsedDirective {
        prefix,
        suffix: if suffix.is_empty() {
            None
        } else {
            Some(suffix.to_string())
        },
        unique_id: None,
    })
}

/// `WP_Interactivity_API::extract_directive_value()`: returns `(namespace, value)`.
pub fn extract_directive_value(
    directive_value: Option<&AttributeValue>,
    default_namespace: Option<String>,
) -> (Option<String>, Value) {
    static RE_NS: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([A-Za-z0-9_\-/]+)::.").unwrap());
    let value = match directive_value {
        None | Some(AttributeValue::True) => return (default_namespace, Value::Null),
        Some(AttributeValue::Str(s)) if s.is_empty() || s == "0" => {
            return (default_namespace, Value::Null);
        }
        Some(AttributeValue::Str(s)) => s.clone(),
    };
    let mut namespace = default_namespace;
    let mut value = value;
    if RE_NS.is_match(&value) {
        let (ns, v) = value
            .split_once("::")
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap_or_default();
        namespace = Some(ns);
        value = v;
    }
    match json::php_json_decode(&value) {
        Some(decoded) => (namespace, decoded),
        None if value == "null" => (namespace, Value::Null),
        None => (namespace, Value::String(value)),
    }
}

/// `WP_Interactivity_API::kebab_to_camel_case()`.
pub fn kebab_to_camel_case(s: &str) -> String {
    let lower = s.trim_end_matches('-').to_ascii_lowercase();
    let b = lower.as_bytes();
    let mut out = String::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'-' && i + 1 < b.len() && b[i + 1].is_ascii_lowercase() {
            out.push(b[i + 1].to_ascii_uppercase() as char);
            i += 2;
            continue;
        }
        // Push the (possibly multi-byte) character starting at `i`.
        let ch = lower[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    // lcfirst()
    let mut c = out.chars();
    match c.next() {
        Some(f) if f.is_ascii_uppercase() => f.to_ascii_lowercase().to_string() + c.as_str(),
        _ => out,
    }
}

#[derive(Clone, Debug)]
struct Entry {
    namespace: Option<String>,
    value: Value,
    suffix: Option<String>,
    unique_id: Option<String>,
    attribute_name: String,
}

type TagStack = Vec<(String, Vec<String>)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Enter,
    Exit,
}

struct Run<'a> {
    ctx: &'a Ctx,
}

impl<'a> Run<'a> {
    fn api(&self) -> Rc<RefCell<InteractivityApi>> {
        api(self.ctx)
    }

    fn process(&self, html: &str) -> Option<String> {
        let mut p = DirectivesProcessor::new(html);
        let mut tag_stack: TagStack = Vec::new();
        let mut unbalanced = false;

        let (namespace_stack_size, context_stack_size) = {
            let api = self.api();
            let a = api.borrow();
            (
                a.namespace_stack.as_ref().map_or(0, Vec::len),
                a.context_stack.as_ref().map_or(0, Vec::len),
            )
        };

        let visit = TagQuery::new().visit_closers();
        while p.p.next_tag(&visit) {
            let directives_prefixes: Vec<String>;
            let tag_name = p.p.get_tag().unwrap_or_default();

            if tag_name == "SVG" || tag_name == "MATH" {
                if p.p
                    .get_attribute_names_with_prefix("data-wp-")
                    .is_some_and(|v| !v.is_empty())
                {
                    let ns = self
                        .api()
                        .borrow()
                        .namespace_stack
                        .as_ref()
                        .and_then(|s| s.last().cloned().flatten())
                        .unwrap_or_default();
                    doing_it_wrong(
                        "WP_Interactivity_API::_process_directives",
                        &format!(
                            "Interactivity directives were detected on an incompatible {tag_name} tag when processing \"{ns}\". These directives will be ignored in the server side render."
                        ),
                        "6.6.0",
                    );
                }
                p.skip_to_tag_closer();
                continue;
            }

            if p.p.is_tag_closer() {
                let last = tag_stack.last().cloned();
                match last {
                    Some((opening_tag_name, prefixes)) if opening_tag_name == tag_name => {
                        directives_prefixes = prefixes;
                        tag_stack.pop();
                    }
                    _ => {
                        unbalanced = true;
                        break;
                    }
                }
            } else {
                let Some(each_child_attrs) =
                    p.p.get_attribute_names_with_prefix("data-wp-each-child")
                else {
                    continue;
                };
                if !each_child_attrs.is_empty() {
                    p.next_balanced_tag_closer_tag();
                    continue;
                }
                let mut prefixes = Vec::new();
                for attribute_name in
                    p.p.get_attribute_names_with_prefix("data-wp-")
                        .unwrap_or_default()
                {
                    let Some(parsed) = parse_directive_name(&attribute_name) else {
                        continue;
                    };
                    let directive_prefix = format!("data-wp-{}", parsed.prefix);
                    if DIRECTIVE_PROCESSORS.contains(&directive_prefix.as_str()) {
                        prefixes.push(directive_prefix);
                    }
                }
                directives_prefixes = prefixes;
                if p.has_and_visits_its_closer_tag() {
                    tag_stack.push((tag_name.clone(), directives_prefixes.clone()));
                }
            }

            if directives_prefixes.is_empty() {
                continue;
            }

            let is_closer = p.p.is_tag_closer();
            let enter = !is_closer;
            let exit = is_closer || !p.has_and_visits_its_closer_tag();

            let mut element_attrs = Map::new();
            for name in p.p.get_attribute_names_with_prefix("").unwrap_or_default() {
                let v =
                    p.p.get_attribute(&name)
                        .map(|a| a.to_value())
                        .unwrap_or(Value::Null);
                element_attrs.insert(name, v);
            }
            let mut el = Map::new();
            el.insert(
                "attributes".into(),
                if element_attrs.is_empty() {
                    Value::Array(vec![])
                } else {
                    Value::Object(element_attrs)
                },
            );
            self.api().borrow_mut().current_element = Some(Value::Object(el));

            for (mode, should_run) in [(Mode::Enter, enter), (Mode::Exit, exit)] {
                if !should_run {
                    continue;
                }
                let order: Vec<&str> = match mode {
                    Mode::Enter => DIRECTIVE_PROCESSORS.to_vec(),
                    Mode::Exit => DIRECTIVE_PROCESSORS.iter().rev().copied().collect(),
                };
                for directive_prefix in order {
                    if !directives_prefixes.iter().any(|d| d == directive_prefix) {
                        continue;
                    }
                    match directive_prefix {
                        "data-wp-interactive" => self.data_wp_interactive_processor(&mut p, mode),
                        "data-wp-router-region" => self.data_wp_router_region_processor(mode),
                        "data-wp-context" => self.data_wp_context_processor(&mut p, mode),
                        "data-wp-bind" => self.data_wp_bind_processor(&mut p, mode),
                        "data-wp-class" => self.data_wp_class_processor(&mut p, mode),
                        "data-wp-style" => self.data_wp_style_processor(&mut p, mode),
                        "data-wp-text" => self.data_wp_text_processor(&mut p, mode),
                        "data-wp-each" => self.data_wp_each_processor(&mut p, mode, &mut tag_stack),
                        _ => {}
                    }
                }
            }

            self.api().borrow_mut().current_element = None;
        }

        if unbalanced {
            let api = self.api();
            let mut a = api.borrow_mut();
            if let Some(s) = a.namespace_stack.as_mut() {
                s.truncate(namespace_stack_size);
            }
            if let Some(s) = a.context_stack.as_mut() {
                s.truncate(context_stack_size);
            }
        }

        if unbalanced || !tag_stack.is_empty() {
            return None;
        }
        Some(p.p.get_updated_html())
    }

    fn get_directive_entries(&self, p: &mut DirectivesProcessor, prefix: &str) -> Vec<Entry> {
        let Some(directive_attributes) =
            p.p.get_attribute_names_with_prefix(&format!("data-wp-{prefix}"))
        else {
            return vec![];
        };
        let mut entries = Vec::new();
        for attribute_name in directive_attributes {
            let Some(parsed) = parse_directive_name(&attribute_name) else {
                continue;
            };
            if parsed.prefix != prefix {
                continue;
            }
            let Some(attribute_value) = p.p.get_attribute(&attribute_name) else {
                continue;
            };
            let default_namespace = self
                .api()
                .borrow()
                .namespace_stack
                .as_ref()
                .and_then(|s| s.last().cloned())
                .flatten();
            let (namespace, value) =
                extract_directive_value(Some(&attribute_value), default_namespace);
            entries.push(Entry {
                namespace,
                value,
                suffix: parsed.suffix,
                unique_id: parsed.unique_id,
                attribute_name,
            });
        }
        entries.sort_by(|a, b| {
            let a_suffix = a.suffix.as_deref().unwrap_or("");
            let b_suffix = b.suffix.as_deref().unwrap_or("");
            if a_suffix != b_suffix {
                return php_spaceship_str(a_suffix, b_suffix);
            }
            php_spaceship_str(
                a.unique_id.as_deref().unwrap_or(""),
                b.unique_id.as_deref().unwrap_or(""),
            )
        });
        entries
    }

    /// `WP_Interactivity_API::evaluate()`.
    fn evaluate(&self, entry: &Entry) -> Value {
        let method = "WP_Interactivity_API::evaluate";
        let ns = entry.namespace.clone().unwrap_or_default();
        let path_truthy = rf_core::php::truthy(&entry.value);
        if ns.is_empty() || ns == "0" || !path_truthy {
            let encoded = serde_json::json!({"namespace": entry.namespace, "value": entry.value});
            doing_it_wrong(
                method,
                &format!(
                    "Namespace or reference path cannot be empty. Directive value referenced: {}",
                    json::wp_json_encode(&encoded)
                ),
                "6.6.0",
            );
            return Value::Null;
        }
        let path: String = match &entry.value {
            Value::String(s) => s.clone(),
            Value::Number(_) | Value::Bool(_) => json::php_to_string(&entry.value),
            _ => return Value::Null,
        };

        let (state, context, derived) = {
            let api = self.api();
            let a = api.borrow();
            let context = a
                .context_stack
                .as_ref()
                .and_then(|s| s.last())
                .and_then(|c| php_isset(c, &ns))
                .cloned();
            let state = a.state_data.get(&ns).cloned().filter(|v| !v.is_null());
            let derived = a.derived_fns.get(&ns).cloned().unwrap_or_default();
            (state, context, derived)
        };
        let mut store = Map::new();
        store.insert("state".into(), state.unwrap_or(Value::Array(vec![])));
        store.insert("context".into(), context.unwrap_or(Value::Array(vec![])));

        let should_negate_value = path.starts_with('!');
        let path = if should_negate_value {
            &path[1..]
        } else {
            &path[..]
        };
        let path_segments: Vec<&str> = path.split('.').collect();
        let mut current = Value::Object(store);
        for (index, path_segment) in path_segments.iter().enumerate() {
            if *path_segment == "length" {
                if is_php_array(&current) && array_is_list(&current) {
                    current = Value::from(php_count(&current) as u64);
                    break;
                }
                if let Value::String(s) = &current {
                    current = Value::from(s.len() as u64);
                    break;
                }
            }
            match php_isset(&current, path_segment) {
                Some(v) => current = v.clone(),
                None => {
                    current = Value::Null;
                    break;
                }
            }

            // Derived state: a registered closure at this state path whose placeholder is intact.
            if path_segments[0] == "state"
                && index >= 1
                && matches!(&current, Value::Object(m) if m.is_empty())
            {
                let sub_path: Vec<String> = path_segments[1..=index]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                if let Some((_, f)) = derived.iter().find(|(p, _)| *p == sub_path) {
                    let f = f.clone();
                    {
                        let api = self.api();
                        let mut a = api.borrow_mut();
                        if let Some(s) = a.namespace_stack.as_mut() {
                            s.push(Some(ns.clone()));
                        }
                    }
                    current = f(self.ctx);
                    {
                        let api = self.api();
                        let mut a = api.borrow_mut();
                        let current_path = path_segments[..=index].join(".");
                        let list = a.derived_state_closures.entry(ns.clone()).or_default();
                        if !list.contains(&current_path) {
                            list.push(current_path);
                        }
                        if let Some(s) = a.namespace_stack.as_mut() {
                            s.pop();
                        }
                    }
                }
            }
        }

        if should_negate_value {
            Value::Bool(!rf_core::php::truthy(&current))
        } else {
            current
        }
    }

    fn data_wp_interactive_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        let api = self.api();
        if mode == Mode::Exit {
            if let Some(s) = api.borrow_mut().namespace_stack.as_mut() {
                s.pop();
            }
            return;
        }
        let attribute_value = p.p.get_attribute("data-wp-interactive");
        let mut new_namespace: Option<String> = None;
        if let Some(AttributeValue::Str(s)) = &attribute_value
            && !s.is_empty() && s != "0" {
                match json::php_json_decode(s) {
                    Some(decoded @ (Value::Object(_) | Value::Array(_))) => {
                        new_namespace = php_isset(&decoded, "namespace").map(json::php_to_string);
                    }
                    _ => new_namespace = Some(s.clone()),
                }
            }
        static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([A-Za-z0-9_\-/]+)").unwrap());
        let mut a = api.borrow_mut();
        let Some(stack) = a.namespace_stack.as_mut() else {
            return;
        };
        let valid = new_namespace
            .as_deref()
            .is_some_and(|ns| !ns.is_empty() && ns != "0" && RE.is_match(ns));
        let push = if valid {
            new_namespace
        } else {
            stack.last().cloned().flatten()
        };
        stack.push(push);
    }

    fn data_wp_context_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        if mode == Mode::Exit {
            if let Some(s) = self.api().borrow_mut().context_stack.as_mut() {
                s.pop();
            }
            return;
        }
        let entries = self.get_directive_entries(p, "context");
        let mut context = self
            .api()
            .borrow()
            .context_stack
            .as_ref()
            .and_then(|s| s.last().cloned())
            .unwrap_or(Value::Array(vec![]));
        for entry in entries {
            if entry.suffix.is_some() {
                continue;
            }
            let Some(ns) = entry.namespace else {
                continue;
            };
            let value = if is_php_array(&entry.value) {
                entry.value
            } else {
                Value::Array(vec![])
            };
            let mut repl = Map::new();
            repl.insert(ns, value);
            context = array_replace_recursive(&context, &Value::Object(repl));
        }
        if let Some(s) = self.api().borrow_mut().context_stack.as_mut() {
            s.push(context);
        }
    }

    fn data_wp_bind_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        if mode != Mode::Enter {
            return;
        }
        let method = "WP_Interactivity_API::data_wp_bind_processor";
        for entry in self.get_directive_entries(p, "bind") {
            let suffix = match &entry.suffix {
                Some(s) if !s.is_empty() && s != "0" => s.clone(),
                _ => continue,
            };
            if entry.unique_id.is_some() {
                continue;
            }
            if p.p.get_tag().as_deref() == Some("OBJECT") && !is_bindable_object_attribute(&suffix)
            {
                p.p.remove_attribute(&entry.attribute_name);
                doing_it_wrong(
                    method,
                    &format!(
                        "The \"{}\" attribute cannot be bound on an \"object\" element, so the binding was ignored.",
                        esc::esc_html(&suffix)
                    ),
                    "7.1.4",
                );
                continue;
            }
            if let Some(event) = suffix.strip_prefix("on") {
                doing_it_wrong(
                    method,
                    &format!(
                        "Binding event handler attributes is not supported. Please use \"{}\" instead.",
                        esc::esc_attr(&format!("data-wp-on--{event}"))
                    ),
                    "6.9.2",
                );
                continue;
            }

            let mut result = self.evaluate(&entry);
            match &result {
                Value::Null | Value::String(_) | Value::Bool(_) => {}
                Value::Number(_) => result = Value::String(json::wp_json_encode(&result)),
                _ => {
                    doing_it_wrong(
                        method,
                        &format!(
                            "Attempted to bind a non-scalar value to the \"{}\" attribute. Ensure the state/context property or the derived state closure resolves to a string, number, or boolean.",
                            esc::esc_html(&suffix)
                        ),
                        "7.1.0",
                    );
                    result = Value::Null;
                }
            }

            let is_aria_or_data = suffix.len() > 5 && suffix.as_bytes()[4] == b'-';
            if !result.is_null() && (result != Value::Bool(false) || is_aria_or_data) {
                let set: SetAttributeValue = match result {
                    Value::Bool(b) if is_aria_or_data => {
                        SetAttributeValue::Str(if b { "true".into() } else { "false".into() })
                    }
                    Value::Bool(b) => SetAttributeValue::Bool(b),
                    Value::String(s) => SetAttributeValue::Str(s),
                    other => SetAttributeValue::Str(json::php_to_string(&other)),
                };
                p.p.set_attribute_ctx(self.ctx, &suffix, set);
            } else {
                p.p.remove_attribute(&suffix);
            }
        }
    }

    fn data_wp_class_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        if mode != Mode::Enter {
            return;
        }
        for entry in self.get_directive_entries(p, "class") {
            let suffix = match &entry.suffix {
                Some(s) if !s.is_empty() && s != "0" => s.clone(),
                _ => continue,
            };
            let class_name = match &entry.unique_id {
                Some(uid) if !uid.is_empty() && uid != "0" => format!("{suffix}---{uid}"),
                _ => suffix,
            };
            if class_name.is_empty() || class_name == "0" {
                return;
            }
            let result = self.evaluate(&entry);
            if rf_core::php::truthy(&result) {
                p.p.add_class(&class_name);
            } else {
                p.p.remove_class(&class_name);
            }
        }
    }

    fn data_wp_style_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        if mode != Mode::Enter {
            return;
        }
        for entry in self.get_directive_entries(p, "style") {
            let style_property = match &entry.suffix {
                Some(s) if !s.is_empty() && s != "0" => s.clone(),
                _ => continue,
            };
            if entry.unique_id.is_some() {
                continue;
            }
            let style_property_value = self.evaluate(&entry);
            let style_attribute_value = match p.p.get_attribute("style") {
                Some(AttributeValue::Str(s)) if !s.is_empty() && s != "0" => s,
                _ => String::new(),
            };
            if rf_core::php::truthy(&style_property_value) || !style_attribute_value.is_empty() {
                let merged = merge_style_property(
                    &style_attribute_value,
                    &style_property,
                    &style_property_value,
                );
                if !merged.is_empty() && merged != "0" {
                    p.p.set_attribute_ctx(self.ctx, "style", merged);
                } else {
                    p.p.remove_attribute("style");
                }
            }
        }
    }

    fn data_wp_text_processor(&self, p: &mut DirectivesProcessor, mode: Mode) {
        if mode != Mode::Enter {
            return;
        }
        let entries = self.get_directive_entries(p, "text");
        let Some(valid_entry) = entries.into_iter().find(|e| {
            e.suffix.is_none() && e.unique_id.is_none() && rf_core::php::truthy(&e.value)
        }) else {
            return;
        };
        let result = self.evaluate(&valid_entry);
        let text = match &result {
            Value::String(s) => Some(s.clone()),
            Value::Number(_) => Some(json::php_to_string(&result)),
            _ => None,
        };
        match text {
            Some(t) => p.set_content_between_balanced_tags(&esc::esc_html_ctx(self.ctx, &t)),
            None => p.set_content_between_balanced_tags(""),
        };
    }

    fn data_wp_router_region_processor(&self, mode: Mode) {
        if mode != Mode::Enter {
            return;
        }
        if self.api().borrow().has_processed_router_region {
            return;
        }
        self.api().borrow_mut().has_processed_router_region = true;
        let url = get_self_link(self.ctx);
        wp_interactivity_state(
            self.ctx,
            Some("core/router"),
            Some(&serde_json::json!({ "url": url })),
        );
        // Enqueues as an inline style, through rf-assets' bridge actions (this crate may not
        // depend on rf-assets): `wp_register_style( 'wp-interactivity-router-animations', false )`,
        // `wp_add_inline_style()` and `wp_enqueue_style()`.
        let handle = Value::String(ROUTER_ANIMATIONS_STYLE_HANDLE.into());
        rf_core::hooks::do_action(
            self.ctx,
            "rf_register_style",
            &[handle.clone(), Value::Bool(false)],
        );
        rf_core::hooks::do_action(
            self.ctx,
            "rf_add_inline_style",
            &[
                handle.clone(),
                Value::String(get_router_animation_styles().into()),
            ],
        );
        rf_core::hooks::do_action(self.ctx, "rf_enqueue_style", &[handle]);
        // `add_action( 'wp_footer', array( $this, 'print_router_markup' ) )`: echoing lives in
        // the output layer (rf-assets' output buffer), so the page renderer hooks this action
        // (or checks `InteractivityApi::has_processed_router_region()`) and prints
        // `print_router_markup()` from `wp_footer` at priority 10.
        rf_core::hooks::do_action(self.ctx, "rf_interactivity_router_region_processed", &[]);
    }

    fn data_wp_each_processor(
        &self,
        p: &mut DirectivesProcessor,
        mode: Mode,
        tag_stack: &mut TagStack,
    ) {
        if mode != Mode::Enter || p.p.get_tag().as_deref() != Some("TEMPLATE") {
            return;
        }
        let entries = self.get_directive_entries(p, "each");
        if entries.len() != 1 {
            return;
        }
        let entry = entries[0].clone();
        if entry.unique_id.is_some() {
            return;
        }
        let item_name = match &entry.suffix {
            Some(s) => kebab_to_camel_case(s),
            None => "item".to_string(),
        };
        let result = self.evaluate(&entry);

        let inner_content = p.get_content_between_balanced_template_tags();

        let template_end = "data-wp-each: template end";
        p.p.set_bookmark(template_end);
        p.p.next_tag(());
        let manual_sdp = p.p.get_attribute("data-wp-each-child");
        p.p.seek(template_end);
        p.p.release_bookmark(template_end);

        let inner = inner_content.unwrap_or_default();
        let trimmed = inner.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0b'));
        if manual_sdp.as_ref().is_some_and(|m| m.truthy())
            || php_empty(&result)
            || !is_php_array(&result)
            || !array_is_list(&result)
            || !trimmed.starts_with('<')
            || !trimmed.ends_with('>')
        {
            tag_stack.pop();
            return;
        }

        let ns_key = entry.namespace.clone().unwrap_or_default();
        let mut processed_content = String::new();
        for (_, item) in entries_of(&result) {
            {
                let api = self.api();
                let mut a = api.borrow_mut();
                let base = a
                    .context_stack
                    .as_ref()
                    .and_then(|s| s.last().cloned())
                    .unwrap_or(Value::Array(vec![]));
                let mut inner_map = Map::new();
                inner_map.insert(item_name.clone(), item);
                let mut repl = Map::new();
                repl.insert(ns_key.clone(), Value::Object(inner_map));
                let ctx_value = array_replace_recursive(&base, &Value::Object(repl));
                if let Some(s) = a.context_stack.as_mut() {
                    s.push(ctx_value);
                }
            }

            let processed_item = self.process(&inner);
            let Some(processed_item) = processed_item else {
                if let Some(s) = self.api().borrow_mut().context_stack.as_mut() {
                    s.pop();
                }
                return;
            };

            let mut i = DirectivesProcessor::new(processed_item);
            let child_value = format!("{}::{}", ns_key, json::php_to_string(&entry.value));
            while i.p.next_tag(()) {
                i.p.set_attribute_ctx(self.ctx, "data-wp-each-child", child_value.clone());
                i.next_balanced_tag_closer_tag();
            }
            processed_content.push_str(&i.p.get_updated_html());

            if let Some(s) = self.api().borrow_mut().context_stack.as_mut() {
                s.pop();
            }
        }

        p.append_content_after_template_tag_closer(&processed_content);
        tag_stack.pop();
    }
}

/// `WP_Interactivity_API::is_bindable_object_attribute()`.
pub fn is_bindable_object_attribute(attribute_name: &str) -> bool {
    let n = attribute_name.to_ascii_lowercase();
    n.starts_with("aria-")
        || (n.starts_with("data-") && !n.starts_with("data-wp-"))
        || matches!(
            n.as_str(),
            "class"
                | "dir"
                | "height"
                | "hidden"
                | "id"
                | "lang"
                | "role"
                | "style"
                | "tabindex"
                | "title"
                | "width"
        )
}

/// `WP_Interactivity_API::merge_style_property()`.
pub fn merge_style_property(
    style_attribute_value: &str,
    style_property_name: &str,
    style_property_value: &Value,
) -> String {
    let php_trim = |s: &str| {
        s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0b'))
            .to_string()
    };
    let value: Option<String> = if rf_core::php::truthy(style_property_value) {
        Some(
            php_trim(&json::php_to_string(style_property_value))
                .trim_end_matches(';')
                .to_string(),
        )
    } else {
        None
    };
    let new_style_property = match &value {
        Some(v) if !v.is_empty() && v != "0" => format!("{style_property_name}:{v};"),
        _ => String::new(),
    };
    let mut result: Vec<String> = Vec::new();
    for assignment in style_attribute_value.split(';') {
        let t = php_trim(assignment);
        if t.is_empty() || t == "0" {
            continue;
        }
        let mut parts = assignment.split(':');
        let name = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        if php_trim(name) != style_property_name {
            result.push(format!("{}:{};", php_trim(name), php_trim(value)));
        }
    }
    result.push(new_style_property);
    result.concat()
}

/// Installs the Interactivity API filters (`WP_Interactivity_API::add_hooks()`).
pub fn add_hooks(hooks: &mut rf_core::hooks::Hooks) {
    hooks.add_filter(
        "script_module_data_@wordpress/interactivity",
        "WP_Interactivity_API::filter_script_module_interactivity_data",
        10,
        |ctx, v, _| filter_script_module_interactivity_data(ctx, v),
    );
    hooks.add_filter(
        "script_module_data_@wordpress/interactivity-router",
        "WP_Interactivity_API::filter_script_module_interactivity_router_data",
        10,
        |_ctx, v, _| filter_script_module_interactivity_router_data(v),
    );
    hooks.add_filter(
        "wp_script_attributes",
        "WP_Interactivity_API::add_load_on_client_navigation_attribute_to_script_modules",
        10,
        |ctx, v, _| add_load_on_client_navigation_attribute_to_script_modules(ctx, v),
    );
}
