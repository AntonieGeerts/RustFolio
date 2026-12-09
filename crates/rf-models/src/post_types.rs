//! Post type & post status registries — ports of `create_initial_post_types()`,
//! `register_post_type()` / `WP_Post_Type::set_props()`, `get_post_type_labels()`,
//! `get_post_type_capabilities()`, `_post_type_meta_capabilities()`,
//! `add_post_type_support()` & friends, `get_post_types()`, `register_post_status()`,
//! `get_post_stati()`, `get_post_status_object()` (wp-includes/post.php and
//! class-wp-post-type.php). OWNER: content agent.
//!
//! Registration happens at boot on the [`AppBuilder`] (plugins and themes register their
//! post types from their own `register()`); the registries are immutable afterwards.
//! Post type *features* (`add_post_type_support`) can additionally be changed per request
//! (themes call it from `after_setup_theme`): request-time changes go to a copy that lives
//! in the request's state and shadows the boot registry.
//!
//! Boot-time filters (`register_post_type_args`, `register_{$post_type}_post_type_args`,
//! `post_type_labels_{$post_type}`) and actions (`registered_post_type`,
//! `registered_post_type_{$post_type}`) run against the boot hooks registered so far,
//! through a throw-away boot context.
//!
//! `rewrite`: WordPress resolves the argument to its array form only in wp-admin or when
//! pretty permalinks are enabled (`WP_Post_Type::set_props()`). Registration happens once at
//! boot here, so [`PostType::rewrite`] always holds the resolved form and
//! [`PostType::rewrite_raw`] the argument as given; use [`PostType::rewrite_for`] /
//! [`PostType::to_value_ctx`] for the per-request PHP value.

use crate::types::{PostStatus, PostStatusRegistry, PostType, PostTypeRegistry};
use indexmap::IndexMap;
use rf_core::hooks::{Hooks, apply_filters, do_action};
use rf_core::{AppBuilder, Ctx, Map, Value, WpError, json};

/// `EP_PERMALINK` rewrite endpoint mask.
pub const EP_PERMALINK: i64 = 1;

/// `$_wp_post_type_features`: post type → feature → `true` or the array of args.
#[derive(Debug, Clone, Default)]
pub struct PostTypeFeatures {
    pub features: IndexMap<String, IndexMap<String, Value>>,
}

/// Request-local copy of the features (created on the first request-time change).
#[derive(Default)]
struct RequestPostTypeFeatures(Option<IndexMap<String, IndexMap<String, Value>>>);

/// `$post_type_meta_caps`: custom meta capability → core meta capability
/// (`edit_page` → `edit_post`). Used by `map_meta_cap()`.
#[derive(Debug, Clone, Default)]
pub struct PostTypeMetaCaps {
    pub caps: IndexMap<String, String>,
}

// ---------------------------------------------------------------------------------------
// Boot helpers
// ---------------------------------------------------------------------------------------

/// Runs `f` with a throw-away request context built from the builder's current state
/// (config, DB, hooks registered so far). Used to apply boot-time filters/actions.
pub(crate) fn with_boot_ctx<T>(b: &AppBuilder, f: impl FnOnce(&Ctx) -> T) -> T {
    let mut tmp = AppBuilder::new(b.cfg.clone(), b.db.clone());
    tmp.hooks = b.hooks.clone();
    let ctx = Ctx::cli(tmp.build());
    f(&ctx)
}

fn hooks_have(h: &Hooks, tag: &str) -> bool {
    h.has_filter(tag, None).is_some()
}

/// Boot-time `get_option()` (`None` for offline apps / errors).
fn boot_option(b: &AppBuilder, name: &str) -> Option<Value> {
    b.db.as_ref()?;
    let v = with_boot_ctx(b, |ctx| rf_core::options::get_option(ctx, name));
    Some(v)
}

// ---------------------------------------------------------------------------------------
// PHP loose comparison & wp_filter_object_list
// ---------------------------------------------------------------------------------------

/// PHP 8 loose comparison (`==`) for the scalar/array cases `wp_filter_object_list` meets.
pub fn php_loose_eq(a: &Value, b: &Value) -> bool {
    use rf_core::php::{is_numeric, to_php_string, truthy};
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), o) | (o, Value::Bool(x)) => *x == truthy(o),
        (Value::Null, Value::String(s)) | (Value::String(s), Value::Null) => s.is_empty(),
        (Value::Null, Value::Number(n)) | (Value::Number(n), Value::Null) => n.as_f64() == Some(0.0),
        (Value::Null, o) | (o, Value::Null) => !truthy(o),
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Number(n), Value::String(s)) | (Value::String(s), Value::Number(n)) => {
            if is_numeric(s) {
                rf_core::php::floatval(s.trim()) == n.as_f64().unwrap_or(0.0)
            } else {
                to_php_string(&Value::Number(n.clone())) == *s
            }
        }
        (Value::String(x), Value::String(y)) => {
            if is_numeric(x) && is_numeric(y) {
                rf_core::php::floatval(x.trim()) == rf_core::php::floatval(y.trim())
            } else {
                x == y
            }
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| php_loose_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| php_loose_eq(v, w)))
        }
        _ => false,
    }
}

/// `WP_List_Util::filter()` for one object: does `obj` match `args` under `operator`
/// (`and`, `or`, `not`)?
pub fn object_matches(obj: &Value, args: &Map<String, Value>, operator: &str) -> bool {
    object_matches_with(|k| obj.get(k).cloned(), args, operator)
}

/// [`object_matches`] with a property getter (avoids building the whole object).
pub fn object_matches_with(get: impl Fn(&str) -> Option<Value>, args: &Map<String, Value>, operator: &str) -> bool {
    if args.is_empty() {
        return true;
    }
    let count = args.len();
    let mut matched = 0;
    for (k, v) in args {
        if let Some(ov) = get(k)
            && php_loose_eq(v, &ov) {
                matched += 1;
            }
    }
    match operator.to_ascii_lowercase().as_str() {
        "or" => matched > 0,
        "not" => matched == 0,
        _ => matched == count,
    }
}

fn args_map(args: &Value) -> Map<String, Value> {
    match args {
        Value::Object(m) => m.clone(),
        Value::String(s) if !s.is_empty() => match rf_core::http::parse_str(s) {
            Value::Object(m) => m,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

// ---------------------------------------------------------------------------------------
// Post types
// ---------------------------------------------------------------------------------------

/// `WP_Post_Type::get_default_labels()` (non-hierarchical, hierarchical); `None` = PHP null.
pub fn default_post_type_labels() -> Vec<(&'static str, Option<&'static str>, Option<&'static str>)> {
    vec![
        ("name", Some("Posts"), Some("Pages")),
        ("singular_name", Some("Post"), Some("Page")),
        ("add_new", Some("Add"), Some("Add")),
        ("add_new_item", Some("Add Post"), Some("Add Page")),
        ("edit_item", Some("Edit Post"), Some("Edit Page")),
        ("new_item", Some("New Post"), Some("New Page")),
        ("view_item", Some("View Post"), Some("View Page")),
        ("view_items", Some("View Posts"), Some("View Pages")),
        ("search_items", Some("Search Posts"), Some("Search Pages")),
        ("not_found", Some("No posts found."), Some("No pages found.")),
        ("not_found_in_trash", Some("No posts found in Trash."), Some("No pages found in Trash.")),
        ("parent_item_colon", None, Some("Parent Page:")),
        ("all_items", Some("All Posts"), Some("All Pages")),
        ("archives", Some("Post Archives"), Some("Page Archives")),
        ("attributes", Some("Post Attributes"), Some("Page Attributes")),
        ("insert_into_item", Some("Insert into post"), Some("Insert into page")),
        ("uploaded_to_this_item", Some("Uploaded to this post"), Some("Uploaded to this page")),
        ("featured_image", Some("Featured image"), Some("Featured image")),
        ("set_featured_image", Some("Set featured image"), Some("Set featured image")),
        ("remove_featured_image", Some("Remove featured image"), Some("Remove featured image")),
        ("use_featured_image", Some("Use as featured image"), Some("Use as featured image")),
        ("filter_items_list", Some("Filter posts list"), Some("Filter pages list")),
        ("filter_by_date", Some("Filter by date"), Some("Filter by date")),
        ("items_list_navigation", Some("Posts list navigation"), Some("Pages list navigation")),
        ("items_list", Some("Posts list"), Some("Pages list")),
        ("item_published", Some("Post published."), Some("Page published.")),
        ("item_published_privately", Some("Post published privately."), Some("Page published privately.")),
        ("item_reverted_to_draft", Some("Post reverted to draft."), Some("Page reverted to draft.")),
        ("item_trashed", Some("Post trashed."), Some("Page trashed.")),
        ("item_scheduled", Some("Post scheduled."), Some("Page scheduled.")),
        ("item_updated", Some("Post updated."), Some("Page updated.")),
        ("item_link", Some("Post Link"), Some("Page Link")),
        ("item_link_description", Some("A link to a post."), Some("A link to a page.")),
    ]
}

fn opt_str(v: Option<&str>) -> Value {
    v.map(|s| Value::String(s.into())).unwrap_or(Value::Null)
}

fn isset(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).is_some_and(|v| !v.is_null())
}

/// `_get_custom_object_labels( $data_object, $nohier_vs_hier_defaults )`.
///
/// `labels` is the object's raw `labels` array (modified in place like PHP does);
/// returns the merged labels.
pub fn get_custom_object_labels(
    labels: &mut Map<String, Value>,
    label: Option<&Value>,
    name: &str,
    hierarchical: bool,
    defaults: &[(&str, Value, Value)],
) -> Map<String, Value> {
    if let Some(l) = label.filter(|l| !l.is_null())
        && !labels.get("name").is_some_and(rf_core::php::truthy) {
            labels.insert("name".into(), l.clone());
        }
    if !isset(labels, "singular_name") && isset(labels, "name") {
        let v = labels["name"].clone();
        labels.insert("singular_name".into(), v);
    }
    if !isset(labels, "name_admin_bar") {
        let v = if isset(labels, "singular_name") { labels["singular_name"].clone() } else { json!(name) };
        labels.insert("name_admin_bar".into(), v);
    }
    if !isset(labels, "menu_name") && isset(labels, "name") {
        let v = labels["name"].clone();
        labels.insert("menu_name".into(), v);
    }
    if !isset(labels, "all_items") && isset(labels, "menu_name") {
        let v = labels["menu_name"].clone();
        labels.insert("all_items".into(), v);
    }
    if !isset(labels, "archives") && isset(labels, "all_items") {
        let v = labels["all_items"].clone();
        labels.insert("archives".into(), v);
    }
    let mut out = Map::new();
    for (k, nh, h) in defaults {
        out.insert(k.to_string(), if hierarchical { h.clone() } else { nh.clone() });
    }
    for (k, v) in labels.iter() {
        out.insert(k.clone(), v.clone());
    }
    out
}

/// `get_post_type_capabilities( $args )`: resolves the capability map from
/// `capability_type`, `map_meta_cap` and `capabilities`, recording meta caps.
pub fn get_post_type_capabilities(
    capability_type: &Value,
    map_meta_cap: bool,
    capabilities: &Map<String, Value>,
    meta_caps: Option<&mut PostTypeMetaCaps>,
) -> IndexMap<String, String> {
    let (singular, plural) = match capability_type {
        Value::Array(a) => (
            a.first().map(rf_core::php::to_php_string).unwrap_or_default(),
            a.get(1).map(rf_core::php::to_php_string).unwrap_or_default(),
        ),
        other => {
            let s = rf_core::php::to_php_string(other);
            (s.clone(), format!("{s}s"))
        }
    };
    let mut caps: IndexMap<String, String> = IndexMap::new();
    caps.insert("edit_post".into(), format!("edit_{singular}"));
    caps.insert("read_post".into(), format!("read_{singular}"));
    caps.insert("delete_post".into(), format!("delete_{singular}"));
    caps.insert("edit_posts".into(), format!("edit_{plural}"));
    caps.insert("edit_others_posts".into(), format!("edit_others_{plural}"));
    caps.insert("delete_posts".into(), format!("delete_{plural}"));
    caps.insert("publish_posts".into(), format!("publish_{plural}"));
    caps.insert("read_private_posts".into(), format!("read_private_{plural}"));
    if map_meta_cap {
        caps.insert("read".into(), "read".into());
        caps.insert("delete_private_posts".into(), format!("delete_private_{plural}"));
        caps.insert("delete_published_posts".into(), format!("delete_published_{plural}"));
        caps.insert("delete_others_posts".into(), format!("delete_others_{plural}"));
        caps.insert("edit_private_posts".into(), format!("edit_private_{plural}"));
        caps.insert("edit_published_posts".into(), format!("edit_published_{plural}"));
    }
    for (k, v) in capabilities {
        caps.insert(k.clone(), rf_core::php::to_php_string(v));
    }
    if !caps.contains_key("create_posts") {
        let ep = caps.get("edit_posts").cloned().unwrap_or_default();
        caps.insert("create_posts".into(), ep);
    }
    if map_meta_cap
        && let Some(mc) = meta_caps {
            _post_type_meta_capabilities(mc, &caps);
        }
    caps
}

/// `_post_type_meta_capabilities( $capabilities )`.
pub fn _post_type_meta_capabilities(meta: &mut PostTypeMetaCaps, caps: &IndexMap<String, String>) {
    for (core, custom) in caps {
        if matches!(core.as_str(), "read_post" | "delete_post" | "edit_post") {
            meta.caps.insert(custom.clone(), core.clone());
        }
    }
}

/// Property order of `WP_Post_Type` (for `json_encode` / `get_object_vars` fidelity).
const POST_TYPE_PROPS: &[&str] = &[
    "name",
    "label",
    "labels",
    "description",
    "public",
    "hierarchical",
    "exclude_from_search",
    "publicly_queryable",
    "embeddable",
    "show_ui",
    "show_in_menu",
    "show_in_nav_menus",
    "show_in_admin_bar",
    "menu_position",
    "menu_icon",
    "capability_type",
    "map_meta_cap",
    "register_meta_box_cb",
    "taxonomies",
    "has_archive",
    "query_var",
    "can_export",
    "delete_with_user",
    "template",
    "template_lock",
    "_builtin",
    "_edit_link",
    "cap",
    "rewrite",
    "supports",
    "show_in_rest",
    "rest_base",
    "rest_namespace",
    "rest_controller_class",
    "rest_controller",
    "revisions_rest_controller_class",
    "revisions_rest_controller",
    "autosave_rest_controller_class",
    "autosave_rest_controller",
    "late_route_registration",
];

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(false)) | Some(Value::Null) | None => String::new(),
        Some(o) => rf_core::php::to_php_string(o),
    }
}

impl PostType {
    /// The post type as a PHP-like object (`json_encode( get_post_type_object( $name ) )`):
    /// declared `WP_Post_Type` properties in declaration order, then dynamic properties.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        for p in POST_TYPE_PROPS {
            match *p {
                "supports" => {
                    if let Some(v) = self.args.get("supports") {
                        out.insert("supports".into(), v.clone());
                    }
                }
                "rest_controller" | "revisions_rest_controller" | "autosave_rest_controller" => {
                    out.insert(p.to_string(), Value::Null);
                }
                "cap" => {
                    let m: Map<String, Value> =
                        self.cap.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
                    out.insert("cap".into(), Value::Object(m));
                }
                _ => {
                    out.insert(p.to_string(), self.args.get(*p).cloned().unwrap_or(Value::Null));
                }
            }
        }
        for (k, v) in &self.args {
            if !POST_TYPE_PROPS.contains(&k.as_str()) {
                out.insert(k.clone(), v.clone());
            }
        }
        Value::Object(out)
    }

    /// A single property as `to_value()` would return it (`None` when not set).
    pub fn prop(&self, key: &str) -> Option<Value> {
        match key {
            "cap" => Some(Value::Object(self.cap.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())),
            "rest_controller" | "revisions_rest_controller" | "autosave_rest_controller" => Some(Value::Null),
            "name" => Some(Value::String(self.name.clone())),
            _ => self.args.get(key).cloned().or_else(|| POST_TYPE_PROPS.contains(&key).then_some(Value::Null).filter(|_| key != "supports")),
        }
    }

    /// The `rewrite` property as PHP has it in this request: the resolved array in wp-admin
    /// or with pretty permalinks, otherwise the registration argument unchanged.
    pub fn rewrite_for(&self, ctx: &Ctx) -> Value {
        if self.rewrite == Value::Bool(false) || self.rewrite_raw.is_null() {
            return self.rewrite.clone();
        }
        if ctx.is_admin() || rf_core::php::truthy(&rf_core::options::get_option(ctx, "permalink_structure")) {
            self.rewrite.clone()
        } else {
            self.rewrite_raw.clone()
        }
    }

    /// [`PostType::to_value`] with the per-request `rewrite` ([`PostType::rewrite_for`]).
    pub fn to_value_ctx(&self, ctx: &Ctx) -> Value {
        let mut v = self.to_value();
        if let Some(m) = v.as_object_mut() {
            m.insert("rewrite".into(), self.rewrite_for(ctx));
        }
        v
    }

    /// `$post_type_object->labels` as the PHP object, null labels included
    /// ([`PostType::labels`] drops them).
    pub fn labels_value(&self) -> Value {
        match self.args.get("labels") {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => Value::Object(self.labels.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect()),
        }
    }

    /// `$post_type_object->labels->$key` (`None` for null / missing labels).
    pub fn label_of(&self, key: &str) -> Option<&str> {
        self.labels.get(key).map(String::as_str)
    }

    /// `$post_type_object->cap->$key` (empty when missing).
    pub fn cap_of(&self, key: &str) -> &str {
        self.cap.get(key).map(String::as_str).unwrap_or("")
    }
}

/// Build a `WP_Post_Type` from registration args (`WP_Post_Type::set_props()`), returning
/// the object and the `supports` value to feed to `add_supports()`.
fn build_post_type(
    b: &AppBuilder,
    name: &str,
    args: Value,
    meta_caps: &mut PostTypeMetaCaps,
) -> PostType {
    let mut args = args_map(&args);
    // register_post_type_args / register_{$post_type}_post_type_args filters.
    let tag2 = format!("register_{name}_post_type_args");
    if hooks_have(&b.hooks, "register_post_type_args") || hooks_have(&b.hooks, &tag2) {
        let v = with_boot_ctx(b, |ctx| {
            let v = apply_filters(ctx, "register_post_type_args", Value::Object(args.clone()), &[json!(name)]);
            apply_filters(ctx, &tag2, v, &[json!(name)])
        });
        if let Value::Object(m) = v {
            args = m;
        }
    }
    let has_edit_link = args.get("_edit_link").is_some_and(rf_core::php::truthy);
    let defaults: Vec<(&str, Value)> = vec![
        ("labels", json!([])),
        ("description", json!("")),
        ("public", json!(false)),
        ("hierarchical", json!(false)),
        ("exclude_from_search", Value::Null),
        ("publicly_queryable", Value::Null),
        ("embeddable", Value::Null),
        ("show_ui", Value::Null),
        ("show_in_menu", Value::Null),
        ("show_in_nav_menus", Value::Null),
        ("show_in_admin_bar", Value::Null),
        ("menu_position", Value::Null),
        ("menu_icon", Value::Null),
        ("capability_type", json!("post")),
        ("capabilities", json!([])),
        ("map_meta_cap", Value::Null),
        ("supports", json!([])),
        ("register_meta_box_cb", Value::Null),
        ("taxonomies", json!([])),
        ("has_archive", json!(false)),
        ("rewrite", json!(true)),
        ("query_var", json!(true)),
        ("can_export", json!(true)),
        ("delete_with_user", Value::Null),
        ("show_in_rest", json!(false)),
        ("rest_base", json!(false)),
        ("rest_namespace", json!(false)),
        ("rest_controller_class", json!(false)),
        ("autosave_rest_controller_class", json!(false)),
        ("revisions_rest_controller_class", json!(false)),
        ("late_route_registration", json!(false)),
        ("template", json!([])),
        ("template_lock", json!(false)),
        ("_builtin", json!(false)),
        ("_edit_link", json!("post.php?post=%d")),
    ];
    let mut a = Map::new();
    for (k, v) in defaults {
        a.insert(k.to_string(), args.get(k).cloned().unwrap_or(v));
    }
    for (k, v) in &args {
        if !a.contains_key(k) {
            a.insert(k.clone(), v.clone());
        }
    }
    a.insert("name".into(), json!(name));
    let truthy = |a: &Map<String, Value>, k: &str| a.get(k).is_some_and(rf_core::php::truthy);
    let public = a["public"].clone();
    if a["publicly_queryable"].is_null() {
        a.insert("publicly_queryable".into(), public.clone());
    }
    if a["show_ui"].is_null() {
        a.insert("show_ui".into(), public.clone());
    }
    if a["embeddable"].is_null() {
        a.insert("embeddable".into(), public.clone());
    }
    if a["rest_namespace"] == json!(false) && truthy(&a, "show_in_rest") {
        a.insert("rest_namespace".into(), json!("wp/v2"));
    }
    if a["show_in_menu"].is_null() || !truthy(&a, "show_ui") {
        let v = a["show_ui"].clone();
        a.insert("show_in_menu".into(), v);
    }
    if a["show_in_admin_bar"].is_null() {
        let v = truthy(&a, "show_in_menu");
        a.insert("show_in_admin_bar".into(), json!(v));
    }
    if a["show_in_nav_menus"].is_null() {
        a.insert("show_in_nav_menus".into(), public.clone());
    }
    if a["exclude_from_search"].is_null() {
        a.insert("exclude_from_search".into(), json!(!rf_core::php::truthy(&public)));
    }
    let caps_empty = !a.get("capabilities").is_some_and(rf_core::php::truthy);
    if caps_empty && a["map_meta_cap"].is_null() && matches!(a["capability_type"].as_str(), Some("post" | "page")) {
        a.insert("map_meta_cap".into(), json!(true));
    }
    if a["map_meta_cap"].is_null() {
        a.insert("map_meta_cap".into(), json!(false));
    }
    if !truthy(&a, "show_ui") && !has_edit_link {
        a.insert("_edit_link".into(), json!(""));
    }
    let capabilities = match a.get("capabilities") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let map_meta_cap = truthy(&a, "map_meta_cap");
    let cap = get_post_type_capabilities(&a["capability_type"], map_meta_cap, &capabilities, Some(meta_caps));
    a.shift_remove("capabilities");
    let capability_type_vec: Vec<String> = match &a["capability_type"] {
        Value::Array(v) => v.iter().map(rf_core::php::to_php_string).collect(),
        other => {
            let s = rf_core::php::to_php_string(other);
            vec![s.clone(), format!("{s}s")]
        }
    };
    if let Value::Array(v) = &a["capability_type"] {
        let first = v.first().cloned().unwrap_or(Value::Null);
        a.insert("capability_type".into(), first);
    }
    match a["query_var"].clone() {
        Value::Bool(false) => {}
        Value::Bool(true) => {
            a.insert("query_var".into(), json!(name));
        }
        other => {
            let s = crate::posts::formatting::sanitize_title_with_dashes(&rf_core::php::to_php_string(&other), "display");
            a.insert("query_var".into(), json!(s));
        }
    }
    let rewrite_raw = a["rewrite"].clone();
    if a["rewrite"] != json!(false) {
        let mut rw = match &a["rewrite"] {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        if !rw.get("slug").is_some_and(rf_core::php::truthy) {
            rw.insert("slug".into(), json!(name));
        }
        if !isset(&rw, "with_front") {
            rw.insert("with_front".into(), json!(true));
        }
        if !isset(&rw, "pages") {
            rw.insert("pages".into(), json!(true));
        }
        let has_archive = truthy(&a, "has_archive");
        if !isset(&rw, "feeds") || !has_archive {
            rw.insert("feeds".into(), json!(has_archive));
        }
        if !isset(&rw, "ep_mask") {
            let m = a.get("permalink_epmask").filter(|v| !v.is_null()).cloned().unwrap_or(json!(EP_PERMALINK));
            rw.insert("ep_mask".into(), m);
        }
        a.insert("rewrite".into(), Value::Object(rw));
    }
    // Labels.
    let hierarchical = truthy(&a, "hierarchical");
    let mut raw_labels = match a.get("labels") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let mut defaults: Vec<(&str, Value, Value)> =
        default_post_type_labels().into_iter().map(|(k, nh, h)| (k, opt_str(nh), opt_str(h))).collect();
    defaults.push(("menu_name", json!("Posts"), json!("Pages")));
    let mut labels = get_custom_object_labels(&mut raw_labels, a.get("label"), name, hierarchical, &defaults);
    if !isset(&raw_labels, "template_name") && isset(&raw_labels, "singular_name") {
        let sn = rf_core::php::to_php_string(&raw_labels["singular_name"]);
        labels.insert("template_name".into(), json!(format!("Single item: {sn}")));
    }
    let ltag = format!("post_type_labels_{name}");
    if hooks_have(&b.hooks, &ltag) {
        let default_labels = labels.clone();
        let v = with_boot_ctx(b, |ctx| apply_filters(ctx, &ltag, Value::Object(labels.clone()), &[]));
        let mut merged = default_labels;
        if let Value::Object(m) = v {
            for (k, v) in m {
                merged.insert(k, v);
            }
        }
        labels = merged;
    }
    let label = labels.get("name").cloned().unwrap_or(Value::Null);
    a.insert("labels".into(), Value::Object(labels.clone()));
    a.insert("label".into(), label.clone());

    let b_ = |k: &str| a.get(k).is_some_and(rf_core::php::truthy);
    PostType {
        name: name.to_string(),
        label: str_or_empty(Some(&label)),
        labels: labels
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), rf_core::php::to_php_string(v)))
            .collect(),
        description: str_or_empty(a.get("description")),
        public: b_("public"),
        hierarchical,
        exclude_from_search: b_("exclude_from_search"),
        publicly_queryable: b_("publicly_queryable"),
        show_ui: b_("show_ui"),
        show_in_menu: a["show_in_menu"].clone(),
        show_in_nav_menus: b_("show_in_nav_menus"),
        show_in_admin_bar: b_("show_in_admin_bar"),
        menu_position: a.get("menu_position").and_then(|v| if v.is_null() { None } else { Some(rf_core::php::value_intval(v)) }),
        menu_icon: a.get("menu_icon").and_then(|v| v.as_str().map(str::to_string)),
        capability_type: capability_type_vec,
        map_meta_cap,
        cap,
        supports: IndexMap::new(),
        taxonomies: match a.get("taxonomies") {
            Some(Value::Array(v)) => v.iter().map(rf_core::php::to_php_string).collect(),
            Some(Value::Object(m)) => m.values().map(rf_core::php::to_php_string).collect(),
            _ => Vec::new(),
        },
        has_archive: a["has_archive"].clone(),
        rewrite: a["rewrite"].clone(),
        rewrite_raw,
        query_var: a["query_var"].clone(),
        can_export: b_("can_export"),
        delete_with_user: a.get("delete_with_user").and_then(|v| if v.is_null() { None } else { Some(rf_core::php::truthy(v)) }),
        template: a["template"].clone(),
        template_lock: a["template_lock"].clone(),
        builtin: b_("_builtin"),
        edit_link: str_or_empty(a.get("_edit_link")),
        show_in_rest: b_("show_in_rest"),
        rest_base: str_or_empty(a.get("rest_base")),
        rest_namespace: str_or_empty(a.get("rest_namespace")),
        rest_controller_class: str_or_empty(a.get("rest_controller_class")),
        autosave_rest_controller_class: str_or_empty(a.get("autosave_rest_controller_class")),
        revisions_rest_controller_class: str_or_empty(a.get("revisions_rest_controller_class")),
        late_route_registration: b_("late_route_registration"),
        embeddable: b_("embeddable"),
        args: a,
    }
}

/// `add_post_type_support( $post_type, $feature, ...$args )` on a feature map.
fn add_support_in(
    features: &mut IndexMap<String, IndexMap<String, Value>>,
    post_type: &str,
    feature: &str,
    args: Option<Value>,
) {
    let v = match args {
        Some(a) => Value::Array(vec![a]),
        None => Value::Bool(true),
    };
    features.entry(post_type.to_string()).or_default().insert(feature.to_string(), v);
}

/// `WP_Post_Type::add_supports()`.
fn add_supports(pt: &mut PostType, features: &mut IndexMap<String, IndexMap<String, Value>>) {
    let supports = pt.args.get("supports").cloned().unwrap_or(json!([]));
    if rf_core::php::truthy(&supports) {
        let items: Vec<(String, Value)> = match &supports {
            Value::Array(v) => v.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
            Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            other => vec![("0".into(), other.clone())],
        };
        for (k, v) in items {
            match v {
                Value::Array(_) | Value::Object(_) => add_support_in(features, &pt.name, &k, Some(v)),
                other => add_support_in(features, &pt.name, &rf_core::php::to_php_string(&other), None),
            }
        }
        pt.args.shift_remove("supports");
        let f = features.entry(pt.name.clone()).or_default();
        if f.contains_key("editor") && !f.contains_key("autosave") {
            f.insert("autosave".into(), Value::Bool(true));
        }
    } else if supports != Value::Bool(false) {
        for feat in ["title", "editor", "autosave"] {
            add_support_in(features, &pt.name, feat, None);
        }
    }
    pt.supports = features.get(&pt.name).cloned().unwrap_or_default();
}

/// `register_post_type( $post_type, $args )` at boot. Returns the error for invalid names.
pub fn register_post_type(b: &mut AppBuilder, post_type: &str, args: Value) -> Result<(), WpError> {
    let name = crate::posts::formatting::sanitize_key_raw(post_type);
    if name.is_empty() || name.len() > 20 {
        return Err(WpError::new(
            "post_type_length_invalid",
            "Post type names must be between 1 and 20 characters in length.",
        ));
    }
    let mut meta_caps = std::mem::take(b.registry::<PostTypeMetaCaps>());
    let mut pt = build_post_type(b, &name, args, &mut meta_caps);
    *b.registry::<PostTypeMetaCaps>() = meta_caps;
    {
        let feats = b.registry::<PostTypeFeatures>();
        add_supports(&mut pt, &mut feats.features);
    }
    // add_hooks(): future_{$post_type} → _future_post_hook (priority 5).
    b.hooks.add_action(&format!("future_{name}"), "_future_post_hook", 5, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        if id > 0 {
            crate::posts::insert::_future_post_hook(ctx, id);
        }
    });
    let value = pt.to_value();
    b.registry::<PostTypeRegistry>().types.insert(name.clone(), pt);
    // register_taxonomies(): handled by the taxonomy registry (object_type lists).
    let tag = format!("registered_post_type_{name}");
    if hooks_have(&b.hooks, "registered_post_type") || hooks_have(&b.hooks, &tag) {
        with_boot_ctx(b, |ctx| {
            do_action(ctx, "registered_post_type", &[json!(name), value.clone()]);
            do_action(ctx, &tag, &[json!(name), value]);
        });
    }
    Ok(())
}

/// `unregister_post_type( $post_type )` at boot (built-in types cannot be removed).
pub fn unregister_post_type(b: &mut AppBuilder, post_type: &str) -> Result<(), WpError> {
    let pt = match b.registry::<PostTypeRegistry>().types.get(post_type) {
        Some(p) => p.clone(),
        None => return Err(WpError::new("invalid_post_type", "Invalid post type.")),
    };
    if pt.builtin {
        return Err(WpError::new("invalid_post_type", "Unregistering a built-in post type is not allowed"));
    }
    b.registry::<PostTypeFeatures>().features.shift_remove(post_type);
    {
        let mc = b.registry::<PostTypeMetaCaps>();
        for c in pt.cap.values() {
            mc.caps.shift_remove(c);
        }
    }
    b.hooks.remove_filter(&format!("future_{post_type}"), "_future_post_hook", Some(5));
    b.registry::<PostTypeRegistry>().types.shift_remove(post_type);
    if hooks_have(&b.hooks, "unregistered_post_type") {
        with_boot_ctx(b, |ctx| do_action(ctx, "unregistered_post_type", &[json!(post_type)]));
    }
    Ok(())
}

/// Boot-time `add_post_type_support( $post_type, $feature, $args )`.
pub fn add_post_type_support_boot(b: &mut AppBuilder, post_type: &str, features: &[&str], args: Option<Value>) {
    let feats = b.registry::<PostTypeFeatures>();
    for f in features {
        add_support_in(&mut feats.features, post_type, f, args.clone());
    }
    let snapshot = feats.features.get(post_type).cloned();
    if let (Some(pt), Some(s)) = (b.registry::<PostTypeRegistry>().types.get_mut(post_type), snapshot) {
        pt.supports = s;
    }
}

/// Boot-time `remove_post_type_support( $post_type, $feature )`.
pub fn remove_post_type_support_boot(b: &mut AppBuilder, post_type: &str, feature: &str) {
    let feats = b.registry::<PostTypeFeatures>();
    if let Some(m) = feats.features.get_mut(post_type) {
        m.shift_remove(feature);
    }
    let snapshot = feats.features.get(post_type).cloned();
    if let (Some(pt), Some(s)) = (b.registry::<PostTypeRegistry>().types.get_mut(post_type), snapshot) {
        pt.supports = s;
    }
}

fn with_features<T>(ctx: &Ctx, f: impl FnOnce(&IndexMap<String, IndexMap<String, Value>>) -> T) -> T {
    if let Some(rc) = ctx.state.try_get::<RequestPostTypeFeatures>()
        && let Some(m) = &rc.borrow().0 {
            return f(m);
        }
    static EMPTY: once_cell::sync::Lazy<IndexMap<String, IndexMap<String, Value>>> =
        once_cell::sync::Lazy::new(IndexMap::new);
    match ctx.reg::<PostTypeFeatures>() {
        Some(r) => f(&r.features),
        None => f(&EMPTY),
    }
}

fn mutate_features(ctx: &Ctx, f: impl FnOnce(&mut IndexMap<String, IndexMap<String, Value>>)) {
    let rc = ctx.st::<RequestPostTypeFeatures>();
    let mut st = rc.borrow_mut();
    if st.0.is_none() {
        st.0 = Some(ctx.reg::<PostTypeFeatures>().map(|r| r.features.clone()).unwrap_or_default());
    }
    if let Some(m) = st.0.as_mut() {
        f(m);
    }
}

/// `add_post_type_support( $post_type, $feature, ...$args )` for the current request.
pub fn add_post_type_support(ctx: &Ctx, post_type: &str, features: &[&str], args: Option<Value>) {
    mutate_features(ctx, |m| {
        for f in features {
            add_support_in(m, post_type, f, args.clone());
        }
    });
}

/// `remove_post_type_support( $post_type, $feature )` for the current request.
pub fn remove_post_type_support(ctx: &Ctx, post_type: &str, feature: &str) {
    mutate_features(ctx, |m| {
        if let Some(f) = m.get_mut(post_type) {
            f.shift_remove(feature);
        }
    });
}

/// `get_all_post_type_supports( $post_type )`.
pub fn get_all_post_type_supports(ctx: &Ctx, post_type: &str) -> IndexMap<String, Value> {
    with_features(ctx, |m| m.get(post_type).cloned().unwrap_or_default())
}

/// `post_type_supports( $post_type, $feature )`.
pub fn post_type_supports(ctx: &Ctx, post_type: &str, feature: &str) -> bool {
    with_features(ctx, |m| m.get(post_type).and_then(|f| f.get(feature)).is_some_and(|v| !v.is_null()))
}

/// `get_post_types_by_support( $feature, $operator )`.
pub fn get_post_types_by_support(ctx: &Ctx, features: &[&str], operator: &str) -> Vec<String> {
    let args: Map<String, Value> = features.iter().map(|f| (f.to_string(), Value::Bool(true))).collect();
    with_features(ctx, |m| {
        m.iter()
            .filter(|(_, f)| {
                let obj = Value::Object(f.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
                object_matches(&obj, &args, operator)
            })
            .map(|(k, _)| k.clone())
            .collect()
    })
}

/// `get_post_type_object( $post_type )`.
pub fn get_post_type_object<'a>(ctx: &'a Ctx, name: &str) -> Option<&'a PostType> {
    ctx.reg::<PostTypeRegistry>().and_then(|r| r.types.get(name))
}

/// `post_type_exists( $post_type )`.
pub fn post_type_exists(ctx: &Ctx, name: &str) -> bool {
    get_post_type_object(ctx, name).is_some()
}

/// `is_post_type_hierarchical( $post_type )`.
pub fn is_post_type_hierarchical(ctx: &Ctx, name: &str) -> bool {
    get_post_type_object(ctx, name).is_some_and(|p| p.hierarchical)
}

/// `get_post_types( $args, 'names', $operator )`. `args` is an object of property → value
/// (or a query string), matched with PHP loose comparison.
pub fn get_post_types(ctx: &Ctx, args: &Value, operator: &str) -> Vec<String> {
    get_post_types_objects(ctx, args, operator).into_iter().map(|p| p.name.clone()).collect()
}

/// `get_post_types( $args, 'objects', $operator )`.
pub fn get_post_types_objects<'a>(ctx: &'a Ctx, args: &Value, operator: &str) -> Vec<&'a PostType> {
    let args = args_map(args);
    let Some(reg) = ctx.reg::<PostTypeRegistry>() else { return Vec::new() };
    reg.types
        .values()
        .filter(|p| args.is_empty() || object_matches_with(|k| p.prop(k), &args, operator))
        .collect()
}

/// `is_post_type_viewable( $post_type )`.
pub fn is_post_type_viewable(ctx: &Ctx, post_type: &str) -> bool {
    let Some(pt) = get_post_type_object(ctx, post_type) else { return false };
    is_post_type_object_viewable(ctx, pt)
}

/// `is_post_type_viewable( $post_type_object )`.
pub fn is_post_type_object_viewable(ctx: &Ctx, pt: &PostType) -> bool {
    let viewable = pt.publicly_queryable || (pt.builtin && pt.public);
    if !rf_core::hooks::has_filter(ctx, "is_post_type_viewable") {
        return viewable;
    }
    apply_filters(ctx, "is_post_type_viewable", Value::Bool(viewable), &[pt.to_value()]) == Value::Bool(true)
}

/// `get_post_statuses()` with translated names (`__( 'Draft' )` ...).
pub fn get_post_statuses_i18n(ctx: &Ctx) -> IndexMap<String, String> {
    get_post_statuses().into_iter().map(|(k, v)| (k.to_string(), rf_core::l10n::__(ctx, v, "default"))).collect()
}

/// `get_page_statuses()` with translated names.
pub fn get_page_statuses_i18n(ctx: &Ctx) -> IndexMap<String, String> {
    get_page_statuses().into_iter().map(|(k, v)| (k.to_string(), rf_core::l10n::__(ctx, v, "default"))).collect()
}

/// `get_post_statuses()` (untranslated English; see [`get_post_statuses_i18n`]).
pub fn get_post_statuses() -> IndexMap<&'static str, &'static str> {
    IndexMap::from([("draft", "Draft"), ("pending", "Pending Review"), ("private", "Private"), ("publish", "Published")])
}

/// `get_page_statuses()` (untranslated English; see [`get_page_statuses_i18n`]).
pub fn get_page_statuses() -> IndexMap<&'static str, &'static str> {
    IndexMap::from([("draft", "Draft"), ("private", "Private"), ("publish", "Published")])
}

/// `_wp_privacy_statuses()`.
pub fn _wp_privacy_statuses() -> IndexMap<&'static str, &'static str> {
    IndexMap::from([
        ("request-pending", "Pending"),
        ("request-confirmed", "Confirmed"),
        ("request-failed", "Failed"),
        ("request-completed", "Completed"),
    ])
}

// ---------------------------------------------------------------------------------------
// Post statuses
// ---------------------------------------------------------------------------------------

const STATUS_PROPS: &[&str] = &[
    "label",
    "label_count",
    "exclude_from_search",
    "_builtin",
    "public",
    "internal",
    "protected",
    "private",
    "publicly_queryable",
    "show_in_admin_status_list",
    "show_in_admin_all_list",
    "date_floating",
];

impl PostStatus {
    /// As the PHP object stored in `$wp_post_statuses` (`json_encode` fidelity).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("label".into(), json!(self.label));
        m.insert(
            "label_count".into(),
            json!({"0": self.label_count.0, "1": self.label_count.1, "singular": self.label_count.0,
                   "plural": self.label_count.1, "context": null, "domain": null}),
        );
        m.insert("exclude_from_search".into(), json!(self.exclude_from_search));
        m.insert("_builtin".into(), json!(self.builtin));
        m.insert("public".into(), json!(self.public));
        m.insert("internal".into(), json!(self.internal));
        m.insert("protected".into(), json!(self.protected));
        m.insert("private".into(), json!(self.private));
        m.insert("publicly_queryable".into(), json!(self.publicly_queryable));
        m.insert("show_in_admin_status_list".into(), json!(self.show_in_admin_status_list));
        m.insert("show_in_admin_all_list".into(), json!(self.show_in_admin_all_list));
        m.insert("date_floating".into(), json!(self.date_floating));
        for (k, v) in &self.extra {
            m.insert(k.clone(), v.clone());
        }
        m.insert("name".into(), json!(self.name));
        Value::Object(m)
    }
}

/// `register_post_status( $post_status, $args )` on a status registry.
pub fn build_post_status(post_status: &str, args: &Value) -> PostStatus {
    let a = args_map(args);
    let name = crate::posts::formatting::sanitize_key_raw(post_status);
    let get = |k: &str| a.get(k).filter(|v| !v.is_null());
    let tb = |k: &str| get(k).map(rf_core::php::truthy);
    let public = tb("public");
    let internal = tb("internal");
    let protected = tb("protected");
    let private = tb("private");
    let internal = if public.is_none() && internal.is_none() && protected.is_none() && private.is_none() {
        true
    } else {
        internal.unwrap_or(false)
    };
    let public = public.unwrap_or(false);
    let label = match a.get("label") {
        None | Some(Value::Bool(false)) => name.clone(),
        Some(v) => rf_core::php::to_php_string(v),
    };
    let label_count = match a.get("label_count") {
        Some(Value::Array(v)) if v.len() >= 2 => {
            (rf_core::php::to_php_string(&v[0]), rf_core::php::to_php_string(&v[1]))
        }
        Some(Value::Object(m)) => (
            m.get("singular").or_else(|| m.get("0")).map(rf_core::php::to_php_string).unwrap_or_default(),
            m.get("plural").or_else(|| m.get("1")).map(rf_core::php::to_php_string).unwrap_or_default(),
        ),
        _ => (label.clone(), label.clone()),
    };
    let mut extra = Map::new();
    for (k, v) in &a {
        if !STATUS_PROPS.contains(&k.as_str()) && k != "name" {
            extra.insert(k.clone(), v.clone());
        }
    }
    PostStatus {
        name,
        label,
        label_count,
        exclude_from_search: tb("exclude_from_search").unwrap_or(internal),
        builtin: tb("_builtin").unwrap_or(false),
        public,
        internal,
        protected: protected.unwrap_or(false),
        private: private.unwrap_or(false),
        publicly_queryable: tb("publicly_queryable").unwrap_or(public),
        show_in_admin_status_list: tb("show_in_admin_status_list").unwrap_or(!internal),
        show_in_admin_all_list: tb("show_in_admin_all_list").unwrap_or(!internal),
        date_floating: tb("date_floating").unwrap_or(false),
        extra,
    }
}

/// `register_post_status( $post_status, $args )` at boot.
pub fn register_post_status(b: &mut AppBuilder, post_status: &str, args: Value) -> PostStatus {
    let s = build_post_status(post_status, &args);
    b.registry::<PostStatusRegistry>().statuses.insert(s.name.clone(), s.clone());
    s
}

/// `get_post_status_object( $post_status )`.
pub fn get_post_status_object<'a>(ctx: &'a Ctx, status: &str) -> Option<&'a PostStatus> {
    ctx.reg::<PostStatusRegistry>().and_then(|r| r.statuses.get(status))
}

/// `get_post_stati( $args, 'names', $operator )`.
pub fn get_post_stati(ctx: &Ctx, args: &Value, operator: &str) -> Vec<String> {
    get_post_stati_objects(ctx, args, operator).into_iter().map(|s| s.name.clone()).collect()
}

/// `get_post_stati( $args, 'objects', $operator )`.
pub fn get_post_stati_objects<'a>(ctx: &'a Ctx, args: &Value, operator: &str) -> Vec<&'a PostStatus> {
    let args = args_map(args);
    let Some(reg) = ctx.reg::<PostStatusRegistry>() else { return Vec::new() };
    reg.statuses
        .values()
        .filter(|s| args.is_empty() || object_matches(&s.to_value(), &args, operator))
        .collect()
}

/// `is_post_status_viewable( $post_status )`.
pub fn is_post_status_viewable(ctx: &Ctx, status: &str) -> bool {
    let Some(s) = get_post_status_object(ctx, status) else { return false };
    if s.internal || s.protected {
        return false;
    }
    let viewable = s.publicly_queryable || (s.builtin && s.public);
    if !rf_core::hooks::has_filter(ctx, "is_post_status_viewable") {
        return viewable;
    }
    apply_filters(ctx, "is_post_status_viewable", Value::Bool(viewable), &[s.to_value()]) == Value::Bool(true)
}

/// `$post_type_meta_caps` lookup: the core meta cap a custom cap maps to (`edit_page` → `edit_post`).
pub fn post_type_meta_cap(ctx: &Ctx, cap: &str) -> Option<String> {
    ctx.reg::<PostTypeMetaCaps>().and_then(|m| m.caps.get(cap).cloned())
}

// ---------------------------------------------------------------------------------------
// create_initial_post_types
// ---------------------------------------------------------------------------------------

/// `create_initial_post_types()`: all core post types and statuses with their exact args.
pub fn create_initial_post_types(b: &mut AppBuilder) {
    let reg = |b: &mut AppBuilder, name: &str, args: Value| {
        if let Err(e) = register_post_type(b, name, args) {
            tracing::error!("register_post_type({name}): {e}");
        }
    };
    reg(
        b,
        "post",
        json!({
            "labels": {"name_admin_bar": "Post"},
            "public": true, "_builtin": true, "_edit_link": "post.php?post=%d",
            "capability_type": "post", "map_meta_cap": true, "menu_position": 5,
            "menu_icon": "dashicons-admin-post", "hierarchical": false, "rewrite": false,
            "query_var": false, "delete_with_user": true,
            "supports": {"0": "title", "editor": {"notes": true}, "1": "author", "2": "thumbnail", "3": "excerpt",
                         "4": "trackbacks", "5": "custom-fields", "6": "comments", "7": "revisions", "8": "post-formats"},
            "show_in_rest": true, "rest_base": "posts", "rest_controller_class": "WP_REST_Posts_Controller"
        }),
    );
    reg(
        b,
        "page",
        json!({
            "labels": {"name_admin_bar": "Page"},
            "public": true, "publicly_queryable": false, "_builtin": true, "_edit_link": "post.php?post=%d",
            "capability_type": "page", "map_meta_cap": true, "menu_position": 20,
            "menu_icon": "dashicons-admin-page", "hierarchical": true, "rewrite": false,
            "query_var": false, "delete_with_user": true,
            "supports": {"0": "title", "editor": {"notes": true}, "1": "author", "2": "thumbnail",
                         "3": "page-attributes", "4": "custom-fields", "5": "comments", "6": "revisions"},
            "show_in_rest": true, "rest_base": "pages", "rest_controller_class": "WP_REST_Posts_Controller"
        }),
    );
    let attachment_pages = boot_option(b, "wp_attachment_pages_enabled")
        .map(|v| rf_core::php::to_php_string(&v) == "1")
        .unwrap_or(false);
    reg(
        b,
        "attachment",
        json!({
            "labels": {
                "name": "Media", "name_admin_bar": "Media", "add_new": "Add Media File",
                "add_new_item": "Add Media File", "edit_item": "Edit Media",
                "view_item": if attachment_pages { "View Attachment Page" } else { "View Media File" },
                "attributes": "Attachment Attributes"
            },
            "public": true, "show_ui": true, "_builtin": true, "_edit_link": "post.php?post=%d",
            "capability_type": "post", "capabilities": {"create_posts": "upload_files"},
            "map_meta_cap": true, "menu_icon": "dashicons-admin-media", "hierarchical": false,
            "rewrite": false, "query_var": false, "show_in_nav_menus": false, "delete_with_user": true,
            "supports": ["title", "author", "comments"],
            "show_in_rest": true, "rest_base": "media", "rest_controller_class": "WP_REST_Attachments_Controller"
        }),
    );
    add_post_type_support_boot(b, "attachment:audio", &["thumbnail"], None);
    add_post_type_support_boot(b, "attachment:video", &["thumbnail"], None);
    reg(
        b,
        "revision",
        json!({
            "labels": {"name": "Revisions", "singular_name": "Revision"},
            "public": false, "_builtin": true, "_edit_link": "revision.php?revision=%d",
            "capability_type": "post", "map_meta_cap": true, "hierarchical": false, "rewrite": false,
            "query_var": false, "can_export": false, "delete_with_user": true, "supports": ["author"]
        }),
    );
    reg(
        b,
        "nav_menu_item",
        json!({
            "labels": {"name": "Navigation Menu Items", "singular_name": "Navigation Menu Item"},
            "public": false, "_builtin": true, "hierarchical": false, "rewrite": false,
            "delete_with_user": false, "query_var": false, "map_meta_cap": true,
            "capability_type": ["edit_theme_options", "edit_theme_options"],
            "capabilities": {
                "edit_post": "edit_post", "read_post": "read_post", "delete_post": "delete_post",
                "edit_posts": "edit_theme_options", "edit_others_posts": "edit_theme_options",
                "delete_posts": "edit_theme_options", "publish_posts": "edit_theme_options",
                "read_private_posts": "edit_theme_options", "read": "read",
                "delete_private_posts": "edit_theme_options", "delete_published_posts": "edit_theme_options",
                "delete_others_posts": "edit_theme_options", "edit_private_posts": "edit_theme_options",
                "edit_published_posts": "edit_theme_options"
            },
            "show_in_rest": true, "rest_base": "menu-items", "rest_controller_class": "WP_REST_Menu_Items_Controller"
        }),
    );
    reg(
        b,
        "custom_css",
        json!({
            "labels": {"name": "Custom CSS", "singular_name": "Custom CSS"},
            "public": false, "hierarchical": false, "rewrite": false, "query_var": false,
            "delete_with_user": false, "can_export": true, "_builtin": true,
            "supports": ["title", "revisions"],
            "capabilities": {
                "delete_posts": "edit_theme_options", "delete_post": "edit_theme_options",
                "delete_published_posts": "edit_theme_options", "delete_private_posts": "edit_theme_options",
                "delete_others_posts": "edit_theme_options", "edit_post": "edit_css", "edit_posts": "edit_css",
                "edit_others_posts": "edit_css", "edit_published_posts": "edit_css", "read_post": "read",
                "read_private_posts": "read", "publish_posts": "edit_theme_options"
            }
        }),
    );
    reg(
        b,
        "customize_changeset",
        json!({
            "labels": {
                "name": "Changesets", "singular_name": "Changeset", "add_new": "Add Changeset",
                "add_new_item": "Add Changeset", "new_item": "New Changeset", "edit_item": "Edit Changeset",
                "view_item": "View Changeset", "all_items": "All Changesets", "search_items": "Search Changesets",
                "not_found": "No changesets found.", "not_found_in_trash": "No changesets found in Trash."
            },
            "public": false, "_builtin": true, "map_meta_cap": true, "hierarchical": false, "rewrite": false,
            "query_var": false, "can_export": false, "delete_with_user": false, "supports": ["title", "author"],
            "capability_type": "customize_changeset",
            "capabilities": {
                "create_posts": "customize", "delete_others_posts": "customize", "delete_post": "customize",
                "delete_posts": "customize", "delete_private_posts": "customize",
                "delete_published_posts": "customize", "edit_others_posts": "customize", "edit_post": "customize",
                "edit_posts": "customize", "edit_private_posts": "customize",
                "edit_published_posts": "do_not_allow", "publish_posts": "customize", "read": "read",
                "read_post": "customize", "read_private_posts": "customize"
            }
        }),
    );
    reg(
        b,
        "oembed_cache",
        json!({
            "labels": {"name": "oEmbed Responses", "singular_name": "oEmbed Response"},
            "public": false, "hierarchical": false, "rewrite": false, "query_var": false,
            "delete_with_user": false, "can_export": false, "_builtin": true, "supports": []
        }),
    );
    reg(
        b,
        "user_request",
        json!({
            "labels": {"name": "User Requests", "singular_name": "User Request"},
            "public": false, "_builtin": true, "hierarchical": false, "rewrite": false, "query_var": false,
            "can_export": false, "delete_with_user": false, "supports": []
        }),
    );
    reg(
        b,
        "wp_block",
        json!({
            "labels": {
                "name": "Patterns", "singular_name": "Pattern", "add_new": "Add Pattern",
                "add_new_item": "Add Pattern", "new_item": "New Pattern", "edit_item": "Edit Block Pattern",
                "view_item": "View Pattern", "view_items": "View Patterns", "all_items": "All Patterns",
                "search_items": "Search Patterns", "not_found": "No patterns found.",
                "not_found_in_trash": "No patterns found in Trash.", "filter_items_list": "Filter patterns list",
                "items_list_navigation": "Patterns list navigation", "items_list": "Patterns list",
                "item_published": "Pattern published.", "item_published_privately": "Pattern published privately.",
                "item_reverted_to_draft": "Pattern reverted to draft.", "item_scheduled": "Pattern scheduled.",
                "item_updated": "Pattern updated."
            },
            "public": false, "_builtin": true, "show_ui": true, "show_in_menu": false, "rewrite": false,
            "show_in_rest": true, "rest_base": "blocks", "rest_controller_class": "WP_REST_Blocks_Controller",
            "capability_type": "block",
            "capabilities": {
                "read": "edit_posts", "create_posts": "publish_posts", "edit_posts": "edit_posts",
                "edit_published_posts": "edit_published_posts", "delete_published_posts": "delete_published_posts",
                "delete_posts": "delete_posts", "edit_others_posts": "edit_others_posts",
                "delete_others_posts": "delete_others_posts"
            },
            "map_meta_cap": true,
            "supports": ["title", "excerpt", "editor", "revisions", "custom-fields"]
        }),
    );
    let template_edit_link = format!("site-editor.php?{}", "p=/%s/%s&canvas=edit");
    let theme_caps = json!({
        "create_posts": "edit_theme_options", "delete_posts": "edit_theme_options",
        "delete_others_posts": "edit_theme_options", "delete_private_posts": "edit_theme_options",
        "delete_published_posts": "edit_theme_options", "edit_posts": "edit_theme_options",
        "edit_others_posts": "edit_theme_options", "edit_private_posts": "edit_theme_options",
        "edit_published_posts": "edit_theme_options", "publish_posts": "edit_theme_options",
        "read": "edit_theme_options", "read_private_posts": "edit_theme_options"
    });
    reg(
        b,
        "wp_template",
        json!({
            "labels": {
                "name": "Templates", "singular_name": "Template", "add_new": "Add Template",
                "add_new_item": "Add Template", "new_item": "New Template", "edit_item": "Edit Template",
                "view_item": "View Template", "all_items": "Templates", "search_items": "Search Templates",
                "parent_item_colon": "Parent Template:", "not_found": "No templates found.",
                "not_found_in_trash": "No templates found in Trash.", "archives": "Template archives",
                "insert_into_item": "Insert into template", "uploaded_to_this_item": "Uploaded to this template",
                "filter_items_list": "Filter templates list", "items_list_navigation": "Templates list navigation",
                "items_list": "Templates list", "item_updated": "Template updated."
            },
            "description": "Templates to include in your theme.",
            "public": false, "_builtin": true, "_edit_link": template_edit_link.clone(), "has_archive": false,
            "show_ui": false, "show_in_menu": false, "show_in_rest": true, "rewrite": false,
            "rest_base": "templates", "rest_controller_class": "WP_REST_Templates_Controller",
            "autosave_rest_controller_class": "WP_REST_Template_Autosaves_Controller",
            "revisions_rest_controller_class": "WP_REST_Template_Revisions_Controller",
            "late_route_registration": true, "capability_type": ["template", "templates"],
            "capabilities": theme_caps.clone(), "map_meta_cap": true,
            "supports": ["title", "slug", "excerpt", "editor", "revisions", "author"]
        }),
    );
    reg(
        b,
        "wp_template_part",
        json!({
            "labels": {
                "name": "Template Parts", "singular_name": "Template Part", "add_new": "Add Template Part",
                "add_new_item": "Add Template Part", "new_item": "New Template Part",
                "edit_item": "Edit Template Part", "view_item": "View Template Part", "all_items": "Template Parts",
                "search_items": "Search Template Parts", "parent_item_colon": "Parent Template Part:",
                "not_found": "No template parts found.", "not_found_in_trash": "No template parts found in Trash.",
                "archives": "Template part archives", "insert_into_item": "Insert into template part",
                "uploaded_to_this_item": "Uploaded to this template part",
                "filter_items_list": "Filter template parts list",
                "items_list_navigation": "Template parts list navigation", "items_list": "Template parts list",
                "item_updated": "Template part updated."
            },
            "description": "Template parts to include in your templates.",
            "public": false, "_builtin": true, "_edit_link": template_edit_link, "has_archive": false,
            "show_ui": false, "show_in_menu": false, "show_in_rest": true, "rewrite": false,
            "rest_base": "template-parts", "rest_controller_class": "WP_REST_Templates_Controller",
            "autosave_rest_controller_class": "WP_REST_Template_Autosaves_Controller",
            "revisions_rest_controller_class": "WP_REST_Template_Revisions_Controller",
            "late_route_registration": true, "map_meta_cap": true, "capabilities": theme_caps,
            "supports": ["title", "slug", "excerpt", "editor", "revisions", "author"]
        }),
    );
    reg(
        b,
        "wp_global_styles",
        json!({
            "label": "Global Styles", "description": "Global styles to include in themes.",
            "public": false, "_builtin": true, "_edit_link": "/site-editor.php?canvas=edit", "show_ui": false,
            "show_in_rest": true, "rewrite": false, "rest_base": "global-styles",
            "rest_controller_class": "WP_REST_Global_Styles_Controller",
            "revisions_rest_controller_class": "WP_REST_Global_Styles_Revisions_Controller",
            "late_route_registration": true,
            "capabilities": {
                "read": "edit_posts", "create_posts": "edit_theme_options", "edit_posts": "edit_theme_options",
                "edit_published_posts": "edit_theme_options", "delete_published_posts": "edit_theme_options",
                "edit_others_posts": "edit_theme_options", "delete_others_posts": "edit_theme_options"
            },
            "map_meta_cap": true, "supports": ["title", "editor", "revisions"]
        }),
    );
    remove_post_type_support_boot(b, "wp_global_styles", "autosave");
    let navigation_edit_link = format!("site-editor.php?{}", "p=/wp_navigation/%s&canvas=edit");
    reg(
        b,
        "wp_navigation",
        json!({
            "labels": {
                "name": "Navigation Menus", "singular_name": "Navigation Menu", "add_new": "Add Navigation Menu",
                "add_new_item": "Add Navigation Menu", "new_item": "New Navigation Menu",
                "edit_item": "Edit Navigation Menu", "view_item": "View Navigation Menu",
                "all_items": "Navigation Menus", "search_items": "Search Navigation Menus",
                "parent_item_colon": "Parent Navigation Menu:", "not_found": "No Navigation Menu found.",
                "not_found_in_trash": "No Navigation Menu found in Trash.", "archives": "Navigation Menu archives",
                "insert_into_item": "Insert into Navigation Menu",
                "uploaded_to_this_item": "Uploaded to this Navigation Menu",
                "filter_items_list": "Filter Navigation Menu list",
                "items_list_navigation": "Navigation Menus list navigation", "items_list": "Navigation Menus list",
                "item_updated": "Navigation Menu updated."
            },
            "description": "Navigation menus that can be inserted into your site.",
            "public": false, "_builtin": true, "_edit_link": navigation_edit_link, "has_archive": false,
            "show_ui": true, "show_in_menu": false, "show_in_admin_bar": false, "show_in_rest": true,
            "rewrite": false, "map_meta_cap": true,
            "capabilities": {
                "edit_others_posts": "edit_theme_options", "delete_posts": "edit_theme_options",
                "publish_posts": "edit_theme_options", "create_posts": "edit_theme_options",
                "read_private_posts": "edit_theme_options", "delete_private_posts": "edit_theme_options",
                "delete_published_posts": "edit_theme_options", "delete_others_posts": "edit_theme_options",
                "edit_private_posts": "edit_theme_options", "edit_published_posts": "edit_theme_options",
                "edit_posts": "edit_theme_options"
            },
            "rest_base": "navigation", "rest_controller_class": "WP_REST_Posts_Controller",
            "supports": ["title", "editor", "revisions"]
        }),
    );
    let font_caps = json!({
        "read": "edit_theme_options", "read_private_posts": "edit_theme_options",
        "create_posts": "edit_theme_options", "publish_posts": "edit_theme_options",
        "edit_posts": "edit_theme_options", "edit_others_posts": "edit_theme_options",
        "edit_published_posts": "edit_theme_options", "delete_posts": "edit_theme_options",
        "delete_others_posts": "edit_theme_options", "delete_published_posts": "edit_theme_options"
    });
    reg(
        b,
        "wp_font_family",
        json!({
            "labels": {"name": "Font Families", "singular_name": "Font Family"},
            "public": false, "_builtin": true, "hierarchical": false, "capabilities": font_caps.clone(),
            "map_meta_cap": true, "query_var": false, "rewrite": false, "show_in_rest": true,
            "rest_base": "font-families", "rest_controller_class": "WP_REST_Font_Families_Controller",
            "supports": ["title"]
        }),
    );
    reg(
        b,
        "wp_font_face",
        json!({
            "labels": {"name": "Font Faces", "singular_name": "Font Face"},
            "public": false, "_builtin": true, "hierarchical": false, "capabilities": font_caps,
            "map_meta_cap": true, "query_var": false, "rewrite": false, "show_in_rest": true,
            "rest_base": "font-families/(?P<font_family_id>[\\d]+)/font-faces",
            "rest_controller_class": "WP_REST_Font_Faces_Controller", "supports": ["title"]
        }),
    );

    let st = |b: &mut AppBuilder, name: &str, args: Value| {
        register_post_status(b, name, args);
    };
    let lc = |s: &str, p: &str| json!([s, p]);
    st(b, "publish", json!({"label": "Published", "public": true, "_builtin": true,
        "label_count": lc("Published <span class=\"count\">(%s)</span>", "Published <span class=\"count\">(%s)</span>")}));
    st(b, "future", json!({"label": "Scheduled", "protected": true, "_builtin": true,
        "label_count": lc("Scheduled <span class=\"count\">(%s)</span>", "Scheduled <span class=\"count\">(%s)</span>")}));
    st(b, "draft", json!({"label": "Draft", "protected": true, "_builtin": true,
        "label_count": lc("Draft <span class=\"count\">(%s)</span>", "Drafts <span class=\"count\">(%s)</span>"),
        "date_floating": true}));
    st(b, "pending", json!({"label": "Pending", "protected": true, "_builtin": true,
        "label_count": lc("Pending <span class=\"count\">(%s)</span>", "Pending <span class=\"count\">(%s)</span>"),
        "date_floating": true}));
    st(b, "private", json!({"label": "Private", "private": true, "_builtin": true,
        "label_count": lc("Private <span class=\"count\">(%s)</span>", "Private <span class=\"count\">(%s)</span>")}));
    st(b, "trash", json!({"label": "Trash", "internal": true, "_builtin": true,
        "label_count": lc("Trash <span class=\"count\">(%s)</span>", "Trash <span class=\"count\">(%s)</span>"),
        "show_in_admin_status_list": true}));
    st(b, "auto-draft", json!({"label": "auto-draft", "internal": true, "_builtin": true, "date_floating": true}));
    st(b, "inherit", json!({"label": "inherit", "internal": true, "_builtin": true, "exclude_from_search": false}));
    st(b, "request-pending", json!({"label": "Pending", "internal": true, "_builtin": true,
        "label_count": lc("Pending <span class=\"count\">(%s)</span>", "Pending <span class=\"count\">(%s)</span>"),
        "exclude_from_search": false}));
    st(b, "request-confirmed", json!({"label": "Confirmed", "internal": true, "_builtin": true,
        "label_count": lc("Confirmed <span class=\"count\">(%s)</span>", "Confirmed <span class=\"count\">(%s)</span>"),
        "exclude_from_search": false}));
    st(b, "request-failed", json!({"label": "Failed", "internal": true, "_builtin": true,
        "label_count": lc("Failed <span class=\"count\">(%s)</span>", "Failed <span class=\"count\">(%s)</span>"),
        "exclude_from_search": false}));
    st(b, "request-completed", json!({"label": "Completed", "internal": true, "_builtin": true,
        "label_count": lc("Completed <span class=\"count\">(%s)</span>", "Completed <span class=\"count\">(%s)</span>"),
        "exclude_from_search": false}));
}

/// Install the content registries and the post/meta/revision default hooks
/// (`default-filters.php`), then `create_initial_post_types()` and
/// `wp_create_initial_post_meta()`.
pub fn register(b: &mut AppBuilder) {
    b.registry::<PostTypeRegistry>();
    b.registry::<PostStatusRegistry>();
    b.registry::<PostTypeFeatures>();
    b.registry::<PostTypeMetaCaps>();
    b.registry::<crate::types::MetaRegistry>();
    crate::posts::register_default_hooks(b);
    crate::posts::site_editor::register_default_hooks(b);
    crate::meta::register_default_hooks(b);
    crate::revisions::register_default_hooks(b);
    crate::attachments::register_default_hooks(b);
    create_initial_post_types(b);
    crate::meta::wp_create_initial_post_meta(b);
}
