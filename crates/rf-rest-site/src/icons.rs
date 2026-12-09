//! The icons API (wp-includes/icons.php, `WP_Icon_Collections_Registry`,
//! `WP_Icons_Registry`) and `WP_REST_Icons_Controller` / `WP_REST_Icon_Collections_Controller`.
//!
//! The registries are per request ([`IconsState`]), seeded from the core collection
//! (`_wp_register_default_icon_collections()` / `_wp_register_default_icons()` on `init`),
//! whose manifest (`wp-includes/assets/icon-library-manifest.php`) is read once at boot.
//! rf-blocklib-content keeps its own registry for `core/icon`; [`IconsSlot`] lets the
//! integrator point these controllers at a single shared one.

use crate::base::*;
use indexmap::IndexMap;
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, json};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A registered icon (`array( 'label', 'content' | 'file_path', 'name', 'collection' )`).
#[derive(Clone, Debug, Default)]
pub struct Icon {
    pub name: String,
    pub collection: String,
    pub label: String,
    pub content: Option<String>,
    pub file_path: Option<String>,
}

/// Optional replacement registries (e.g. rf-blocklib-content's, so `core/icon` and the REST
/// API share one). Each `None` falls back to this module's registry.
#[derive(Default, Clone)]
pub struct IconsSlot {
    /// `WP_Icons_Registry::get_registered_icons( $search )` (items with `content` set).
    pub get_registered_icons: Option<Arc<dyn Fn(&Ctx, &str) -> Vec<Icon> + Send + Sync>>,
    /// `WP_Icons_Registry::get_registered_icon( $name )`.
    pub get_registered_icon: Option<Arc<dyn Fn(&Ctx, &str) -> Option<Icon> + Send + Sync>>,
    /// `WP_Icon_Collections_Registry::get_all_registered()` (`slug`, `label`, `description`).
    pub get_all_collections: Option<Arc<dyn Fn(&Ctx) -> Vec<Map<String, Value>> + Send + Sync>>,
}

/// Boot data: the core manifest (raw labels) and an SVG content cache by file path.
#[derive(Default)]
pub struct CoreIcons {
    icons: Vec<(String, String, String)>,
    content: Mutex<HashMap<String, Option<String>>>,
}

/// Per-request registries.
#[derive(Default)]
pub struct IconsState {
    init: bool,
    collections: IndexMap<String, Map<String, Value>>,
    icons: IndexMap<String, Icon>,
}

const NAME_RE: &str = r"^[a-z0-9](?:[a-z0-9_-]*[a-z0-9])?$";

fn name_ok(s: &str) -> bool {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(NAME_RE).expect("regex"));
    RE.is_match(s)
}

/// Read the core icon manifest (boot).
pub fn register(b: &mut AppBuilder) {
    let dir = b.cfg.includes_dir();
    let mut core = CoreIcons::default();
    match std::fs::read_to_string(dir.join("assets/icon-library-manifest.php")) {
        Ok(src) => {
            static ENTRY: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
                regex::Regex::new(r#"'([a-z0-9_-]+)'\s*=>\s*array\(\s*'label'\s*=>\s*_x\(\s*'((?:[^'\\]|\\.)*)'\s*,\s*'icon label'\s*\)\s*,\s*'filePath'\s*=>\s*'([^']+)'"#).expect("regex")
            });
            let icons = dir.join("images/icon-library");
            for c in ENTRY.captures_iter(&src) {
                let label = c[2].replace("\\'", "'").replace("\\\\", "\\");
                core.icons.push((c[1].to_string(), label, icons.join(&c[3]).to_string_lossy().into_owned()));
            }
        }
        Err(_) => tracing::warn!("Core icon collection manifest is missing or unreadable."),
    }
    *b.registry::<CoreIcons>() = core;
}

/// The per-request registries, seeded on first use like the `init` callbacks
/// `_wp_register_default_icon_collections()` (priority 0) and `_wp_register_default_icons()`.
fn state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<IconsState>> {
    let st = ctx.st::<IconsState>();
    if !st.borrow().init {
        st.borrow_mut().init = true;
        wp_register_icon_collection(ctx, "core", &obj(json!({"label": t(ctx, "WordPress"), "description": t(ctx, "Default icon collection.")})));
        if let Some(core) = ctx.reg::<CoreIcons>() {
            for (name, label, path) in &core.icons {
                wp_register_icon(ctx, &format!("core/{name}"), &obj(json!({"label": tx(ctx, label, "icon label"), "file_path": path})));
            }
        }
    }
    st
}

fn doing_it_wrong(what: &str) -> bool {
    tracing::debug!("_doing_it_wrong: {what}");
    false
}

/// `wp_register_icon_collection( $slug, $args )`.
pub fn wp_register_icon_collection(ctx: &Ctx, slug: &str, props: &Map<String, Value>) -> bool {
    if !name_ok(slug) {
        return doing_it_wrong("Icon collection slug must start and end with a lowercase letter or digit and contain only lowercase letters, digits, hyphens, and underscores.");
    }
    let st = state(ctx);
    if st.borrow().collections.contains_key(slug) {
        return doing_it_wrong("Icon collection is already registered.");
    }
    if props.keys().any(|k| k != "label" && k != "description") {
        return doing_it_wrong("Invalid icon collection property.");
    }
    if !props.get("label").is_some_and(Value::is_string) {
        return doing_it_wrong("Icon collection label must be a string.");
    }
    if props.get("description").is_some_and(|d| !d.is_string()) {
        return doing_it_wrong("Icon collection description must be a string.");
    }
    let mut c = Map::new();
    c.insert("description".into(), json!(""));
    for (k, v) in props {
        c.insert(k.clone(), v.clone());
    }
    c.insert("slug".into(), json!(slug));
    st.borrow_mut().collections.insert(slug.to_string(), c);
    true
}

/// `wp_unregister_icon_collection( $slug )` (also unregisters the collection's icons).
pub fn wp_unregister_icon_collection(ctx: &Ctx, slug: &str) -> bool {
    let st = state(ctx);
    let mut st = st.borrow_mut();
    if st.collections.shift_remove(slug).is_none() {
        return doing_it_wrong("Icon collection not found.");
    }
    st.icons.retain(|_, i| i.collection != slug);
    true
}

/// `wp_register_icon( $icon_name, $args )`.
pub fn wp_register_icon(ctx: &Ctx, icon_name: &str, props: &Map<String, Value>) -> bool {
    let Some((collection, unqualified)) = icon_name.split_once('/') else {
        return doing_it_wrong("Icon name must be namespaced in the form \"collection/icon-name\".");
    };
    if unqualified.chars().any(|c| c.is_ascii_uppercase()) {
        return doing_it_wrong("Icon names must not contain uppercase characters.");
    }
    if !name_ok(unqualified) {
        return doing_it_wrong("Icon names must start and end with a lowercase letter or digit and contain only lowercase letters, digits, hyphens, and underscores.");
    }
    if props.keys().any(|k| !matches!(k.as_str(), "label" | "content" | "file_path")) {
        return doing_it_wrong("Invalid icon property.");
    }
    let st = state(ctx);
    if !st.borrow().collections.contains_key(collection) {
        return doing_it_wrong("Icon collection is not registered.");
    }
    let Some(label) = props.get("label").and_then(Value::as_str) else {
        return doing_it_wrong("Icon label must be a string.");
    };
    let (content, file_path) = (props.get("content"), props.get("file_path"));
    if content.is_some() == file_path.is_some() {
        return doing_it_wrong("Icons must provide either `content` or `file_path`.");
    }
    let content = match content {
        Some(Value::String(c)) => {
            let c = sanitize_icon_content(ctx, c);
            if c.is_empty() || c == "0" {
                return doing_it_wrong("Icon content does not contain valid SVG markup.");
            }
            Some(c)
        }
        Some(_) => return doing_it_wrong("Icon content must be a string."),
        None => None,
    };
    let name = format!("{collection}/{unqualified}");
    if st.borrow().icons.contains_key(&name) {
        return doing_it_wrong("Icon is already registered.");
    }
    let icon = Icon { name: name.clone(), collection: collection.to_string(), label: label.to_string(), content, file_path: file_path.map(to_php_string) };
    st.borrow_mut().icons.insert(name, icon);
    true
}

/// `wp_unregister_icon( $icon_name )`.
pub fn wp_unregister_icon(ctx: &Ctx, icon_name: &str) -> bool {
    state(ctx).borrow_mut().icons.shift_remove(icon_name).is_some() || doing_it_wrong("Icon is not registered.")
}

/// `WP_Icons_Registry::sanitize_icon_content()`.
fn sanitize_icon_content(ctx: &Ctx, content: &str) -> String {
    let allowed = json!({
        "svg": {"class": true, "xmlns": true, "width": true, "height": true, "viewbox": true, "aria-hidden": true, "role": true, "focusable": true},
        "path": {"fill": true, "fill-rule": true, "d": true, "transform": true},
        "polygon": {"fill": true, "fill-rule": true, "points": true, "transform": true, "focusable": true},
    });
    rf_formatting::kses::wp_kses(ctx, content, rf_formatting::kses::AllowedHtml::Html(&allowed), &[])
}

/// `WP_Icons_Registry::get_content()` (file contents cached per process by path).
fn file_content(ctx: &Ctx, path: &str) -> Option<String> {
    let load = || {
        let content = std::fs::canonicalize(path)
            .ok()
            .filter(|p| p.to_string_lossy().ends_with(".svg") && p.is_file())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|raw| sanitize_icon_content(ctx, &raw))
            .filter(|c| !c.is_empty() && c != "0");
        if content.is_none() {
            tracing::warn!("Icon file is missing or unreadable, or has no valid SVG markup: {path}");
        }
        content
    };
    let Some(core) = ctx.reg::<CoreIcons>() else { return load() };
    if let Some(c) = core.content.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        return c.clone();
    }
    let c = load();
    core.content.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_string(), c.clone());
    c
}

fn with_content(ctx: &Ctx, mut icon: Icon) -> Icon {
    if icon.content.is_none() {
        icon.content = icon.file_path.as_deref().and_then(|p| file_content(ctx, p));
    }
    icon
}

/// `WP_Icons_Registry::get_registered_icon( $name )`.
pub fn get_registered_icon(ctx: &Ctx, name: &str) -> Option<Icon> {
    if let Some(f) = ctx.reg::<IconsSlot>().and_then(|s| s.get_registered_icon.clone()) {
        return f(ctx, name);
    }
    let icon = state(ctx).borrow().icons.get(name).cloned()?;
    Some(with_content(ctx, icon))
}

/// `WP_Icons_Registry::get_registered_icons( $search )`.
pub fn get_registered_icons(ctx: &Ctx, search: &str) -> Vec<Icon> {
    if let Some(f) = ctx.reg::<IconsSlot>().and_then(|s| s.get_registered_icons.clone()) {
        return f(ctx, search);
    }
    let icons: Vec<Icon> = state(ctx).borrow().icons.values().cloned().collect();
    let needle = search.to_ascii_lowercase();
    icons
        .into_iter()
        .filter(|i| !truthy(&json!(search)) || i.name.to_ascii_lowercase().contains(&needle) || i.label.to_ascii_lowercase().contains(&needle))
        .map(|i| with_content(ctx, i))
        .collect()
}

/// `WP_Icon_Collections_Registry::get_all_registered()`.
pub fn get_all_icon_collections(ctx: &Ctx) -> Vec<Map<String, Value>> {
    if let Some(f) = ctx.reg::<IconsSlot>().and_then(|s| s.get_all_collections.clone()) {
        return f(ctx);
    }
    state(ctx).borrow().collections.values().cloned().collect()
}

fn collection_registered(ctx: &Ctx, slug: &str) -> bool {
    get_all_icon_collections(ctx).iter().any(|c| c.get("slug").map(to_php_string).as_deref() == Some(slug))
}

// --- REST ---------------------------------------------------------------------------------

/// `WP_REST_Icons_Controller::prepare_item_for_response()` (+ `prepare_response_for_collection`).
fn prepare_icon(i: &Icon) -> Value {
    let mut d = Map::new();
    d.insert("name".into(), json!(i.name));
    d.insert("label".into(), json!(i.label));
    if let Some(c) = &i.content {
        d.insert("content".into(), json!(c));
    }
    d.insert("collection".into(), json!(i.collection));
    Value::Object(d)
}

/// `WP_REST_Icons_Controller::get_items()` (`/wp/v2/icons` and `/wp/v2/icons/<collection>`).
pub fn icons_get_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let collection = request.get_param("collection");
    let collection = (!collection.is_null()).then(|| to_php_string(&collection));
    if let Some(c) = &collection
        && !collection_registered(ctx, c)
    {
        return err("rest_icon_collection_not_found", t(ctx, "Icon collection not found: \"%s\".").replace("%s", c), 404);
    }
    let search = request.get_param("search");
    let search = if search.is_null() { String::new() } else { to_php_string(&search) };
    let out: Vec<Value> = get_registered_icons(ctx, &search)
        .iter()
        .filter(|i| collection.as_ref().is_none_or(|c| &i.collection == c))
        .map(prepare_icon)
        .collect();
    Ok(response(Value::Array(out), 200))
}

/// `WP_REST_Icons_Controller::get_item()`.
pub fn icons_get_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let name = param(request, "name");
    match get_registered_icon(ctx, &name) {
        Some(i) => Ok(response(prepare_icon(&i), 200)),
        None => err("rest_icon_not_found", t(ctx, "Icon not found: \"%s\".").replace("%s", &name), 404),
    }
}

fn prepare_collection(c: &Map<String, Value>) -> Value {
    let mut d = Map::new();
    for k in ["slug", "label", "description"] {
        if let Some(v) = c.get(k).filter(|v| !v.is_null()) {
            d.insert(k.into(), v.clone());
        }
    }
    Value::Object(d)
}

/// `WP_REST_Icon_Collections_Controller::get_items()`.
pub fn icon_collections_get_items(ctx: &Ctx, _: &RestRequest) -> RfResult<RestResponse> {
    Ok(response(Value::Array(get_all_icon_collections(ctx).iter().map(prepare_collection).collect()), 200))
}

/// `WP_REST_Icon_Collections_Controller::get_item()`.
pub fn icon_collections_get_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let slug = param(request, "slug");
    match get_all_icon_collections(ctx).into_iter().find(|c| c.get("slug").map(to_php_string).as_deref() == Some(slug.as_str())) {
        Some(c) => Ok(response(prepare_collection(&c), 200)),
        None => err("rest_icon_collection_not_found", t(ctx, "Icon collection not found: \"%s\".").replace("%s", &slug), 404),
    }
}
