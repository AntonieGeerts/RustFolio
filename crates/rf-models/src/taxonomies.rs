//! Taxonomy registry (wp-includes/taxonomy.php registration half, class-wp-taxonomy.php).
//! OWNER: people agent.
//!
//! * At boot, [`register`] fills the shared [`TaxonomyRegistry`] with the core taxonomies
//!   (`create_initial_taxonomies()`) and plugins add theirs with [`register_taxonomy_boot`].
//! * Per request, the taxonomy objects are materialized lazily (the first time any API here
//!   is used) by re-running `create_initial_taxonomies()` and `WP_Taxonomy::set_props()` for
//!   the boot-registered ones, exactly like WordPress does on every `init`. Rewrite and
//!   query-var settings therefore follow the current options / `is_admin()`, and all
//!   registration filters and actions fire per request. Runtime [`register_taxonomy`]
//!   calls modify only the current request.
//!
//! [`Taxonomy::props`] holds the PHP object (declaration order, exact values such as `null`
//! labels); [`taxonomy_to_value`] returns it.

use crate::types::{PostTypeRegistry, Taxonomy, TaxonomyRegistry};
use crate::users::util::{as_str_list, is_admin, sanitize_title_with_dashes, vs};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::truthy;
use rf_core::{AppBuilder, Ctx, RfResult, Value, WpError, json};
use serde_json::Map;
use std::rc::Rc;

/// `EP_NONE`.
pub const EP_NONE: i64 = 0;
/// `EP_CATEGORIES`.
pub const EP_CATEGORIES: i64 = 512;
/// `EP_TAGS`.
pub const EP_TAGS: i64 = 1024;

/// Raw boot registrations of non-core taxonomies: name → (object_type, args).
#[derive(Debug, Clone, Default)]
pub struct TaxonomyBootArgs {
    pub entries: IndexMap<String, (Value, Value)>,
}

/// Per-request taxonomy objects (`$wp_taxonomies`).
#[derive(Default)]
pub struct TaxonomyState {
    loaded: bool,
    loading: bool,
    pub taxonomies: IndexMap<String, Rc<Taxonomy>>,
}

const DECLARED_PROPS: [&str; 29] = [
    "name",
    "label",
    "labels",
    "description",
    "public",
    "publicly_queryable",
    "hierarchical",
    "show_ui",
    "show_in_menu",
    "show_in_nav_menus",
    "show_tagcloud",
    "show_in_quick_edit",
    "show_admin_column",
    "meta_box_cb",
    "meta_box_sanitize_cb",
    "object_type",
    "cap",
    "rewrite",
    "query_var",
    "update_count_callback",
    "show_in_rest",
    "rest_base",
    "rest_namespace",
    "rest_controller_class",
    "rest_controller",
    "default_term",
    "sort",
    "args",
    "_builtin",
];

/// `WP_Taxonomy::get_default_labels()`: key → (non-hierarchical, hierarchical); `None` = null.
pub fn get_default_labels() -> Vec<(&'static str, Option<&'static str>, Option<&'static str>)> {
    let name_d = "The name is how it appears on your site.";
    let slug_d = "The &#8220;slug&#8221; is the URL-friendly version of the name. It is usually all lowercase and contains only letters, numbers, and hyphens.";
    let parent_d = "Assign a parent term to create a hierarchy. The term Jazz, for example, would be the parent of Bebop and Big Band.";
    let desc_d = "The description is not prominent by default; however, some themes may show it.";
    vec![
        ("name", Some("Tags"), Some("Categories")),
        ("singular_name", Some("Tag"), Some("Category")),
        ("search_items", Some("Search Tags"), Some("Search Categories")),
        ("popular_items", Some("Popular Tags"), None),
        ("all_items", Some("All Tags"), Some("All Categories")),
        ("parent_item", None, Some("Parent Category")),
        ("parent_item_colon", None, Some("Parent Category:")),
        ("name_field_description", Some(name_d), Some(name_d)),
        ("slug_field_description", Some(slug_d), Some(slug_d)),
        ("parent_field_description", None, Some(parent_d)),
        ("desc_field_description", Some(desc_d), Some(desc_d)),
        ("edit_item", Some("Edit Tag"), Some("Edit Category")),
        ("view_item", Some("View Tag"), Some("View Category")),
        ("update_item", Some("Update Tag"), Some("Update Category")),
        ("add_new_item", Some("Add Tag"), Some("Add Category")),
        ("new_item_name", Some("New Tag Name"), Some("New Category Name")),
        ("separate_items_with_commas", Some("Separate tags with commas"), None),
        ("add_or_remove_items", Some("Add or remove tags"), None),
        ("choose_from_most_used", Some("Choose from the most used tags"), None),
        ("not_found", Some("No tags found."), Some("No categories found.")),
        ("no_terms", Some("No tags"), Some("No categories")),
        ("filter_by_item", None, Some("Filter by category")),
        ("items_list_navigation", Some("Tags list navigation"), Some("Categories list navigation")),
        ("items_list", Some("Tags list"), Some("Categories list")),
        ("most_used", Some("Most Used"), Some("Most Used")),
        ("back_to_items", Some("&larr; Go to Tags"), Some("&larr; Go to Categories")),
        ("item_link", Some("Tag Link"), Some("Category Link")),
        ("item_link_description", Some("A link to a tag."), Some("A link to a category.")),
    ]
}

fn optv(s: Option<&str>) -> Value {
    s.map(|s| json!(s)).unwrap_or(Value::Null)
}

/// `get_option()` that tolerates offline (DB-less) boot contexts.
fn opt(ctx: &Ctx, name: &str) -> Value {
    if ctx.app.has_db() { rf_core::options::get_option(ctx, name) } else { Value::Bool(false) }
}

/// `get_taxonomy_labels( $tax )`: `props` must hold `name`, `hierarchical`, `labels`,
/// `label` and optionally `helps` / `no_tagcloud`. Updates `props["labels"]` to the raw
/// (object-cast) labels like PHP and returns the final labels.
pub fn get_taxonomy_labels(ctx: &Ctx, props: &mut Map<String, Value>) -> Map<String, Value> {
    let mut raw: Map<String, Value> = match props.get("labels") {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        _ => Map::new(),
    };
    if let Some(h) = props.get("helps").filter(|v| !v.is_null())
        && !raw.get("separate_items_with_commas").is_some_and(truthy) {
            raw.insert("separate_items_with_commas".into(), h.clone());
        }
    if let Some(n) = props.get("no_tagcloud").filter(|v| !v.is_null())
        && !raw.get("not_found").is_some_and(truthy) {
            raw.insert("not_found".into(), n.clone());
        }
    let mut defaults: Vec<(&str, Value, Value)> = get_default_labels().into_iter().map(|(k, a, b)| (k, optv(a), optv(b))).collect();
    defaults.push(("menu_name", json!("Tags"), json!("Categories")));
    let name = props.get("name").map(vs).unwrap_or_default();
    let hierarchical = props.get("hierarchical").is_some_and(truthy);
    let label = props.get("label").cloned();
    let mut labels = crate::post_types::get_custom_object_labels(&mut raw, label.as_ref(), &name, hierarchical, &defaults);
    if !raw.get("template_name").is_some_and(|v| !v.is_null())
        && let Some(s) = labels.get("singular_name").filter(|v| !v.is_null()).cloned() {
            labels.insert("template_name".into(), json!(format!("{} Archives", vs(&s))));
        }
    props.insert("labels".into(), Value::Object(raw));
    let filtered = apply_filters(ctx, &format!("taxonomy_labels_{name}"), Value::Object(labels.clone()), &[]);
    if let Value::Object(f) = filtered {
        for (k, v) in f {
            labels.insert(k, v);
        }
    }
    labels
}

/// `wp_parse_args()` for a rewrite arg (PHP turns `true` into `['1' => '']`).
fn parse_rewrite(rewrite: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("with_front".into(), json!(true));
    out.insert("hierarchical".into(), json!(false));
    out.insert("ep_mask".into(), json!(EP_NONE));
    let extra = match rewrite {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        other => match rf_core::http::parse_str(&rf_core::php::to_php_string(other)) {
            Value::Object(m) => m,
            _ => Map::new(),
        },
    };
    for (k, v) in extra {
        out.insert(k, v);
    }
    out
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

fn object_type_list(object_type: &Value) -> Vec<String> {
    match object_type {
        Value::Null => vec![],
        Value::Array(_) | Value::Object(_) => as_str_list(object_type),
        other => vec![vs(other)],
    }
}

/// `new WP_Taxonomy( $taxonomy, $object_type, $args )` (`set_props()` + labels).
pub fn build_taxonomy(ctx: &Ctx, name: &str, object_type: &Value, args: &Value) -> Taxonomy {
    let ot_list = json!(object_type_list(object_type));
    let mut args = Value::Object(args_map(args));
    args = apply_filters(ctx, "register_taxonomy_args", args, &[json!(name), ot_list.clone()]);
    args = apply_filters(ctx, &format!("register_{name}_taxonomy_args"), args, &[json!(name), ot_list]);
    let user = args_map(&args);
    let mut a: Map<String, Value> = serde_json::from_value(json!({
        "labels": [], "description": "", "public": true, "publicly_queryable": null,
        "hierarchical": false, "show_ui": null, "show_in_menu": null, "show_in_nav_menus": null,
        "show_tagcloud": null, "show_in_quick_edit": null, "show_admin_column": false,
        "meta_box_cb": null, "meta_box_sanitize_cb": null, "capabilities": [], "rewrite": true,
        "query_var": name, "update_count_callback": "", "show_in_rest": false, "rest_base": false,
        "rest_namespace": false, "rest_controller_class": false, "default_term": null, "sort": null,
        "args": null, "_builtin": false
    }))
    .unwrap_or_default();
    for (k, v) in user {
        a.insert(k, v);
    }
    if a["publicly_queryable"].is_null() {
        let p = a["public"].clone();
        a.insert("publicly_queryable".into(), p);
    }
    let admin = is_admin(ctx);
    if a["query_var"] != Value::Bool(false) && (admin || a["publicly_queryable"] != Value::Bool(false)) {
        if a["query_var"] == Value::Bool(true) {
            a.insert("query_var".into(), json!(name));
        } else {
            let qv = sanitize_title_with_dashes(&rf_core::php::to_php_string(&a["query_var"]), "display");
            a.insert("query_var".into(), json!(qv));
        }
    } else {
        a.insert("query_var".into(), json!(false));
    }
    let permalinks = truthy(&opt(ctx, "permalink_structure"));
    if a["rewrite"] != Value::Bool(false) && (admin || permalinks) {
        let mut rw = parse_rewrite(&a["rewrite"]);
        if !rw.get("slug").is_some_and(truthy) {
            rw.insert("slug".into(), json!(sanitize_title_with_dashes(name, "display")));
        }
        a.insert("rewrite".into(), Value::Object(rw));
    }
    if a["show_ui"].is_null() {
        let p = a["public"].clone();
        a.insert("show_ui".into(), p);
    }
    if a["show_in_menu"].is_null() || !truthy(&a["show_ui"]) {
        let p = a["show_ui"].clone();
        a.insert("show_in_menu".into(), p);
    }
    if a["show_in_nav_menus"].is_null() {
        let p = a["public"].clone();
        a.insert("show_in_nav_menus".into(), p);
    }
    for k in ["show_tagcloud", "show_in_quick_edit"] {
        if a[k].is_null() {
            let p = a["show_ui"].clone();
            a.insert(k.into(), p);
        }
    }
    if a["rest_namespace"] == Value::Bool(false) && truthy(&a["show_in_rest"]) {
        a.insert("rest_namespace".into(), json!("wp/v2"));
    }
    let mut cap: Map<String, Value> = Map::new();
    for (k, v) in [("manage_terms", "manage_categories"), ("edit_terms", "manage_categories"), ("delete_terms", "manage_categories"), ("assign_terms", "edit_posts")] {
        cap.insert(k.into(), json!(v));
    }
    if let Some(Value::Object(c)) = a.get("capabilities") {
        for (k, v) in c {
            cap.insert(k.clone(), v.clone());
        }
    }
    a.shift_remove("capabilities");
    // `cap` is a new key: appended (array_merge semantics).
    a.insert("cap".into(), Value::Object(cap));
    let mut ot: Vec<String> = Vec::new();
    for o in object_type_list(object_type) {
        if !ot.contains(&o) {
            ot.push(o);
        }
    }
    a.insert("object_type".into(), json!(ot));
    if a["meta_box_cb"].is_null() {
        let cb = if truthy(&a["hierarchical"]) { "post_categories_meta_box" } else { "post_tags_meta_box" };
        a.insert("meta_box_cb".into(), json!(cb));
    }
    a.insert("name".into(), json!(name));
    if a["meta_box_sanitize_cb"].is_null() {
        let cb = if a["meta_box_cb"].as_str() == Some("post_categories_meta_box") {
            "taxonomy_meta_box_sanitize_cb_checkboxes"
        } else {
            "taxonomy_meta_box_sanitize_cb_input"
        };
        a.insert("meta_box_sanitize_cb".into(), json!(cb));
    }
    if truthy(&a["default_term"]) {
        let dt = if a["default_term"].is_object() { a["default_term"].clone() } else { json!({"name": a["default_term"].clone()}) };
        let mut m: Map<String, Value> = Map::new();
        m.insert("name".into(), json!(""));
        m.insert("slug".into(), json!(""));
        m.insert("description".into(), json!(""));
        for (k, v) in args_map(&dt) {
            m.insert(k, v);
        }
        a.insert("default_term".into(), Value::Object(m));
    }

    // Assign properties: declared ones in declaration order, dynamic ones appended.
    let mut props: Map<String, Value> = Map::new();
    for p in DECLARED_PROPS {
        props.insert(p.into(), Value::Null);
    }
    props.insert("labels".into(), json!([]));
    props.insert("description".into(), json!(""));
    props.insert("public".into(), json!(true));
    props.insert("publicly_queryable".into(), json!(true));
    props.insert("hierarchical".into(), json!(false));
    props.insert("show_ui".into(), json!(true));
    props.insert("show_in_menu".into(), json!(true));
    props.insert("show_in_nav_menus".into(), json!(true));
    props.insert("show_tagcloud".into(), json!(true));
    props.insert("show_in_quick_edit".into(), json!(true));
    props.insert("show_admin_column".into(), json!(false));
    props.insert("meta_box_cb".into(), json!(false));
    props.insert("object_type".into(), Value::Null);
    props.insert("query_var".into(), Value::Null);
    props.insert("update_count_callback".into(), json!(""));
    props.insert("show_in_rest".into(), Value::Null);
    props.insert("_builtin".into(), Value::Null);
    for (k, v) in a {
        props.insert(k, v);
    }
    let labels = get_taxonomy_labels(ctx, &mut props);
    let label = labels.get("name").cloned().unwrap_or(Value::Null);
    props.insert("labels".into(), Value::Object(labels));
    props.insert("label".into(), label);
    taxonomy_from_props(props)
}

/// Build the typed [`Taxonomy`] view of a props map.
pub fn taxonomy_from_props(props: Map<String, Value>) -> Taxonomy {
    let b = |k: &str| props.get(k).is_some_and(truthy);
    let s = |k: &str| props.get(k).filter(|v| !v.is_null() && **v != Value::Bool(false)).map(vs).unwrap_or_default();
    let labels: IndexMap<String, String> = props
        .get("labels")
        .and_then(Value::as_object)
        .map(|m| m.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), vs(v))).collect())
        .unwrap_or_default();
    let cap: IndexMap<String, String> =
        props.get("cap").and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| (k.clone(), vs(v))).collect()).unwrap_or_default();
    Taxonomy {
        name: s("name"),
        label: s("label"),
        labels,
        description: s("description"),
        public: b("public"),
        publicly_queryable: b("publicly_queryable"),
        hierarchical: b("hierarchical"),
        show_ui: b("show_ui"),
        show_in_menu: b("show_in_menu"),
        show_in_nav_menus: b("show_in_nav_menus"),
        show_tagcloud: b("show_tagcloud"),
        show_in_quick_edit: b("show_in_quick_edit"),
        show_admin_column: b("show_admin_column"),
        meta_box_cb: props.get("meta_box_cb").cloned().unwrap_or(Value::Null),
        object_type: props.get("object_type").map(as_str_list).unwrap_or_default(),
        cap,
        rewrite: props.get("rewrite").cloned().unwrap_or(Value::Bool(false)),
        query_var: props.get("query_var").cloned().unwrap_or(Value::Bool(false)),
        update_count_callback: s("update_count_callback"),
        show_in_rest: b("show_in_rest"),
        rest_base: s("rest_base"),
        rest_namespace: s("rest_namespace"),
        rest_controller_class: s("rest_controller_class"),
        default_term: props.get("default_term").cloned().unwrap_or(Value::Null),
        sort: props.get("sort").filter(|v| !v.is_null()).map(truthy),
        builtin: b("_builtin"),
        args: props.get("args").and_then(Value::as_object).cloned().unwrap_or_default(),
        props,
    }
}

/// The PHP `WP_Taxonomy` object as JSON (property order and values as in PHP).
pub fn taxonomy_to_value(t: &Taxonomy) -> Value {
    Value::Object(t.props.clone())
}

// ---------------------------------------------------------------------------------------
// Per-request state
// ---------------------------------------------------------------------------------------

fn ensure_loaded(ctx: &Ctx) {
    let st = ctx.st::<TaxonomyState>();
    {
        let s = st.borrow();
        if s.loaded || s.loading {
            return;
        }
    }
    st.borrow_mut().loading = true;
    create_initial_taxonomies(ctx);
    let boot = ctx.reg::<TaxonomyBootArgs>().cloned().unwrap_or_default();
    for (name, (ot, args)) in &boot.entries {
        if let Err(e) = register_taxonomy(ctx, name, ot, args) {
            tracing::error!("register_taxonomy({name}): {}", e.get_error_message());
        }
    }
    // `WP_Post_Type::register_taxonomies()` for post types registered with `taxonomies`.
    if let Some(reg) = ctx.reg::<PostTypeRegistry>() {
        for (pt, obj) in &reg.types {
            for tax in &obj.taxonomies {
                register_taxonomy_for_object_type(ctx, tax, pt);
            }
        }
    }
    let mut s = st.borrow_mut();
    s.loading = false;
    s.loaded = true;
}

/// All registered taxonomy objects for this request (`$wp_taxonomies`).
pub fn wp_taxonomies(ctx: &Ctx) -> IndexMap<String, Rc<Taxonomy>> {
    ensure_loaded(ctx);
    ctx.st::<TaxonomyState>().borrow().taxonomies.clone()
}

fn current_theme_supports_post_formats(ctx: &Ctx) -> bool {
    crate::posts::insert::current_theme_supports(ctx, "post-formats", &[])
}

fn using_index_permalinks(ctx: &Ctx) -> bool {
    let ps = rf_core::php::to_php_string(&opt(ctx, "permalink_structure"));
    !ps.is_empty() && ps.trim_start_matches('/').starts_with("index.php")
}

/// The core taxonomy registrations (name, object_type, args) of `create_initial_taxonomies()`
/// after `init` (rewrite settings depend on the `category_base` / `tag_base` options).
pub fn initial_taxonomy_args(ctx: &Ctx) -> Vec<(&'static str, Value, Value)> {
    let cat_base = opt(ctx, "category_base");
    let tag_base = opt(ctx, "tag_base");
    let idx = using_index_permalinks(ctx);
    let pf_base = apply_filters(ctx, "post_format_rewrite_base", json!("type"), &[]);
    let cat_rw = json!({
        "hierarchical": true,
        "slug": if truthy(&cat_base) { cat_base.clone() } else { json!("category") },
        "with_front": !truthy(&cat_base) || idx,
        "ep_mask": EP_CATEGORIES,
    });
    let tag_rw = json!({
        "hierarchical": false,
        "slug": if truthy(&tag_base) { tag_base.clone() } else { json!("tag") },
        "with_front": !truthy(&tag_base) || idx,
        "ep_mask": EP_TAGS,
    });
    let pf_rw = if truthy(&pf_base) { json!({"slug": pf_base}) } else { json!(false) };
    vec![
        (
            "category",
            json!("post"),
            json!({
                "hierarchical": true, "query_var": "category_name", "rewrite": cat_rw, "public": true,
                "show_ui": true, "show_admin_column": true, "_builtin": true,
                "capabilities": {"manage_terms": "manage_categories", "edit_terms": "edit_categories",
                    "delete_terms": "delete_categories", "assign_terms": "assign_categories"},
                "show_in_rest": true, "rest_base": "categories", "rest_controller_class": "WP_REST_Terms_Controller"
            }),
        ),
        (
            "post_tag",
            json!("post"),
            json!({
                "hierarchical": false, "query_var": "tag", "rewrite": tag_rw, "public": true,
                "show_ui": true, "show_admin_column": true, "_builtin": true,
                "capabilities": {"manage_terms": "manage_post_tags", "edit_terms": "edit_post_tags",
                    "delete_terms": "delete_post_tags", "assign_terms": "assign_post_tags"},
                "show_in_rest": true, "rest_base": "tags", "rest_controller_class": "WP_REST_Terms_Controller"
            }),
        ),
        (
            "nav_menu",
            json!("nav_menu_item"),
            json!({
                "public": false, "hierarchical": false,
                "labels": {"name": "Navigation Menus", "singular_name": "Navigation Menu"},
                "query_var": false, "rewrite": false, "show_ui": false, "_builtin": true, "show_in_nav_menus": false,
                "capabilities": {"manage_terms": "edit_theme_options", "edit_terms": "edit_theme_options",
                    "delete_terms": "edit_theme_options", "assign_terms": "edit_theme_options"},
                "show_in_rest": true, "rest_base": "menus", "rest_controller_class": "WP_REST_Menus_Controller"
            }),
        ),
        (
            "link_category",
            json!("link"),
            json!({
                "hierarchical": false,
                "labels": {
                    "name": "Link Categories", "singular_name": "Link Category",
                    "search_items": "Search Link Categories", "popular_items": null,
                    "all_items": "All Link Categories", "edit_item": "Edit Link Category",
                    "update_item": "Update Link Category", "add_new_item": "Add Link Category",
                    "new_item_name": "New Link Category Name", "separate_items_with_commas": null,
                    "add_or_remove_items": null, "choose_from_most_used": null,
                    "back_to_items": "&larr; Go to Link Categories"
                },
                "capabilities": {"manage_terms": "manage_links", "edit_terms": "manage_links",
                    "delete_terms": "manage_links", "assign_terms": "manage_links"},
                "query_var": false, "rewrite": false, "public": false, "show_ui": true, "_builtin": true
            }),
        ),
        (
            "post_format",
            json!("post"),
            json!({
                "public": true, "hierarchical": false,
                "labels": {"name": "Formats", "singular_name": "Format"},
                "query_var": true, "rewrite": pf_rw, "show_ui": false, "_builtin": true,
                "show_in_nav_menus": current_theme_supports_post_formats(ctx)
            }),
        ),
        (
            "wp_theme",
            json!(["wp_template", "wp_template_part", "wp_global_styles"]),
            json!({
                "public": false, "hierarchical": false,
                "labels": {"name": "Themes", "singular_name": "Theme"},
                "query_var": false, "rewrite": false, "show_ui": false, "_builtin": true,
                "show_in_nav_menus": false, "show_in_rest": false
            }),
        ),
        (
            "wp_template_part_area",
            json!(["wp_template_part"]),
            json!({
                "public": false, "hierarchical": false,
                "labels": {"name": "Template Part Areas", "singular_name": "Template Part Area"},
                "query_var": false, "rewrite": false, "show_ui": false, "_builtin": true,
                "show_in_nav_menus": false, "show_in_rest": false
            }),
        ),
        (
            "wp_pattern_category",
            json!(["wp_block"]),
            json!({
                "public": false, "publicly_queryable": false, "hierarchical": false,
                "labels": {
                    "name": "Pattern Categories", "singular_name": "Pattern Category",
                    "add_new_item": "Add Category", "add_or_remove_items": "Add or remove pattern categories",
                    "back_to_items": "&larr; Go to Pattern Categories",
                    "choose_from_most_used": "Choose from the most used pattern categories",
                    "edit_item": "Edit Pattern Category", "item_link": "Pattern Category Link",
                    "item_link_description": "A link to a pattern category.",
                    "items_list": "Pattern Categories list",
                    "items_list_navigation": "Pattern Categories list navigation",
                    "new_item_name": "New Pattern Category Name", "no_terms": "No pattern categories",
                    "not_found": "No pattern categories found.", "popular_items": "Popular Pattern Categories",
                    "search_items": "Search Pattern Categories",
                    "separate_items_with_commas": "Separate pattern categories with commas",
                    "update_item": "Update Pattern Category", "view_item": "View Pattern Category"
                },
                "query_var": false, "rewrite": false, "show_ui": true, "_builtin": true,
                "show_in_nav_menus": false, "show_in_rest": true, "show_admin_column": true, "show_tagcloud": false
            }),
        ),
    ]
}

/// `create_initial_taxonomies()` for the current request.
pub fn create_initial_taxonomies(ctx: &Ctx) {
    for (name, ot, args) in initial_taxonomy_args(ctx) {
        if let Err(e) = register_taxonomy(ctx, name, &ot, &args) {
            tracing::error!("register_taxonomy({name}): {}", e.get_error_message());
        }
    }
}

/// `register_taxonomy( $taxonomy, $object_type, $args )` at request time.
pub fn register_taxonomy(ctx: &Ctx, taxonomy: &str, object_type: &Value, args: &Value) -> Result<Rc<Taxonomy>, WpError> {
    if taxonomy.is_empty() || taxonomy.len() > 32 {
        return Err(WpError::new("taxonomy_length_invalid", "Taxonomy names must be between 1 and 32 characters in length."));
    }
    let st = ctx.st::<TaxonomyState>();
    if !st.borrow().loading {
        ensure_loaded(ctx);
    }
    let tax = Rc::new(build_taxonomy(ctx, taxonomy, object_type, args));
    st.borrow_mut().taxonomies.insert(taxonomy.to_string(), tax.clone());
    // Add default term.
    if let Some(dt) = tax.default_term.as_object().filter(|_| truthy(&tax.default_term)) {
        let name = dt.get("name").map(vs).unwrap_or_default();
        match crate::terms::term_exists(ctx, &json!(name), taxonomy, None) {
            Ok(Some(t)) => {
                let _ = rf_core::options::update_option(ctx, &format!("default_term_{taxonomy}"), json!(t.term_id), None);
            }
            Ok(None) => {
                let slug = crate::users::util::sanitize_title(ctx, &dt.get("slug").map(vs).unwrap_or_default(), "", "save");
                let r = crate::terms::wp_insert_term_unslashed(
                    ctx,
                    &name,
                    taxonomy,
                    &json!({"slug": slug, "description": dt.get("description").cloned().unwrap_or(json!(""))}),
                );
                if let Ok(Ok((term_id, _))) = r {
                    let _ = rf_core::options::update_option(ctx, &format!("default_term_{taxonomy}"), json!(term_id), None);
                }
            }
            Err(e) => tracing::error!("register_taxonomy({taxonomy}) default term: {e}"),
        }
    }
    let arr = taxonomy_to_value(&tax);
    do_action(ctx, "registered_taxonomy", &[json!(taxonomy), object_type.clone(), arr.clone()]);
    do_action(ctx, &format!("registered_taxonomy_{taxonomy}"), &[json!(taxonomy), object_type.clone(), arr]);
    Ok(tax)
}

/// `unregister_taxonomy( $taxonomy )` (current request only).
pub fn unregister_taxonomy(ctx: &Ctx, taxonomy: &str) -> Result<(), WpError> {
    let Some(t) = get_taxonomy(ctx, taxonomy) else {
        return Err(WpError::new("invalid_taxonomy", "Invalid taxonomy."));
    };
    if t.builtin {
        return Err(WpError::new("invalid_taxonomy", "Unregistering a built-in taxonomy is not allowed."));
    }
    ctx.st::<TaxonomyState>().borrow_mut().taxonomies.shift_remove(taxonomy);
    do_action(ctx, "unregistered_taxonomy", &[json!(taxonomy)]);
    Ok(())
}

/// `get_taxonomy( $taxonomy )`.
pub fn get_taxonomy(ctx: &Ctx, taxonomy: &str) -> Option<Rc<Taxonomy>> {
    ensure_loaded(ctx);
    ctx.st::<TaxonomyState>().borrow().taxonomies.get(taxonomy).cloned()
}

/// `taxonomy_exists( $taxonomy )`.
pub fn taxonomy_exists(ctx: &Ctx, taxonomy: &str) -> bool {
    ensure_loaded(ctx);
    ctx.st::<TaxonomyState>().borrow().taxonomies.contains_key(taxonomy)
}

/// `is_taxonomy_hierarchical( $taxonomy )`.
pub fn is_taxonomy_hierarchical(ctx: &Ctx, taxonomy: &str) -> bool {
    get_taxonomy(ctx, taxonomy).is_some_and(|t| t.hierarchical)
}

/// `is_taxonomy_viewable( $taxonomy )`.
pub fn is_taxonomy_viewable(ctx: &Ctx, taxonomy: &str) -> bool {
    let Some(t) = get_taxonomy(ctx, taxonomy) else { return false };
    truthy(&apply_filters(ctx, "is_taxonomy_viewable", json!(t.publicly_queryable), &[taxonomy_to_value(&t)]))
}

/// `get_taxonomies( $args, 'names', $operator )`.
pub fn get_taxonomies(ctx: &Ctx, args: &Value, operator: &str) -> Vec<String> {
    get_taxonomies_objects(ctx, args, operator).into_iter().map(|t| t.name.clone()).collect()
}

/// `get_taxonomies( $args, 'objects', $operator )`.
pub fn get_taxonomies_objects(ctx: &Ctx, args: &Value, operator: &str) -> Vec<Rc<Taxonomy>> {
    let filter = args_map(args);
    wp_taxonomies(ctx)
        .into_values()
        .filter(|t| crate::post_types::object_matches(&Value::Object(t.props.clone()), &filter, operator))
        .collect()
}

/// `get_object_taxonomies( $object_type, 'names' )` for one or more object types.
pub fn get_object_taxonomies(ctx: &Ctx, object_types: &[&str]) -> Vec<String> {
    get_object_taxonomies_objects(ctx, object_types).into_iter().map(|t| t.name.clone()).collect()
}

/// `get_object_taxonomies( $object_type, 'objects' )`.
pub fn get_object_taxonomies_objects(ctx: &Ctx, object_types: &[&str]) -> Vec<Rc<Taxonomy>> {
    wp_taxonomies(ctx).into_values().filter(|t| t.object_type.iter().any(|o| object_types.contains(&o.as_str()))).collect()
}

/// `get_object_taxonomies( $post )` for a post: attachments use `get_attachment_taxonomies()`.
pub fn get_post_object_taxonomies(ctx: &Ctx, post: &crate::types::Post) -> Vec<String> {
    if post.post_type != "attachment" {
        return get_object_taxonomies(ctx, &[post.post_type.as_str()]);
    }
    get_attachment_taxonomies(ctx, post)
}

/// `get_attachment_taxonomies( $attachment, 'names' )`.
pub fn get_attachment_taxonomies(ctx: &Ctx, post: &crate::types::Post) -> Vec<String> {
    let filename = post.guid.rsplit('/').next().unwrap_or("").to_string();
    let mut objects: Vec<String> = vec!["attachment".into()];
    if !filename.is_empty()
        && let Some((_, ext)) = filename.rsplit_once('.') {
            objects.push(format!("attachment:{ext}"));
        }
    if !post.post_mime_type.is_empty() {
        if let Some((major, _minor)) = post.post_mime_type.split_once('/') {
            objects.push(format!("attachment:{major}"));
            objects.push(format!("attachment:{}", post.post_mime_type));
        } else {
            objects.push(format!("attachment:{}", post.post_mime_type));
        }
    }
    let mut out = Vec::new();
    for t in wp_taxonomies(ctx).values() {
        for o in &objects {
            if t.object_type.contains(o) && !out.contains(&t.name) {
                out.push(t.name.clone());
                break;
            }
        }
    }
    out
}

fn modify_tax(ctx: &Ctx, taxonomy: &str, f: impl FnOnce(&mut Taxonomy)) {
    let st = ctx.st::<TaxonomyState>();
    let mut s = st.borrow_mut();
    if let Some(t) = s.taxonomies.get_mut(taxonomy) {
        let mut tt = (**t).clone();
        f(&mut tt);
        tt.props.insert("object_type".into(), json!(tt.object_type));
        *t = Rc::new(tt);
    }
}

/// `register_taxonomy_for_object_type( $taxonomy, $object_type )`.
pub fn register_taxonomy_for_object_type(ctx: &Ctx, taxonomy: &str, object_type: &str) -> bool {
    let st = ctx.st::<TaxonomyState>();
    if !st.borrow().loading {
        ensure_loaded(ctx);
    }
    if !st.borrow().taxonomies.contains_key(taxonomy) {
        return false;
    }
    if crate::post_types::get_post_type_object(ctx, object_type).is_none() {
        return false;
    }
    modify_tax(ctx, taxonomy, |t| {
        if !t.object_type.iter().any(|o| o == object_type) {
            t.object_type.push(object_type.to_string());
        }
        t.object_type.retain(|o| !o.is_empty() && o != "0");
    });
    do_action(ctx, "registered_taxonomy_for_object_type", &[json!(taxonomy), json!(object_type)]);
    true
}

/// `unregister_taxonomy_from_object_type( $taxonomy, $object_type )`.
pub fn unregister_taxonomy_from_object_type(ctx: &Ctx, taxonomy: &str, object_type: &str) -> bool {
    let Some(t) = get_taxonomy(ctx, taxonomy) else { return false };
    if crate::post_types::get_post_type_object(ctx, object_type).is_none() {
        return false;
    }
    if !t.object_type.iter().any(|o| o == object_type) {
        return false;
    }
    modify_tax(ctx, taxonomy, |t| t.object_type.retain(|o| o != object_type));
    do_action(ctx, "unregistered_taxonomy_for_object_type", &[json!(taxonomy), json!(object_type)]);
    true
}

/// `is_object_in_taxonomy( $object_type, $taxonomy )`.
pub fn is_object_in_taxonomy(ctx: &Ctx, object_type: &str, taxonomy: &str) -> bool {
    get_object_taxonomies(ctx, &[object_type]).iter().any(|t| t == taxonomy)
}

// ---------------------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------------------

/// Boot-time `register_taxonomy()` for plugins: recorded for per-request materialization and
/// also stored (processed with a boot context) in the shared [`TaxonomyRegistry`].
pub fn register_taxonomy_boot(b: &mut AppBuilder, taxonomy: &str, object_type: Value, args: Value) -> Result<(), WpError> {
    if taxonomy.is_empty() || taxonomy.len() > 32 {
        return Err(WpError::new("taxonomy_length_invalid", "Taxonomy names must be between 1 and 32 characters in length."));
    }
    let tax = boot_build(b, taxonomy, &object_type, &args);
    b.registry::<TaxonomyRegistry>().taxonomies.insert(taxonomy.to_string(), tax);
    b.registry::<TaxonomyBootArgs>().entries.insert(taxonomy.to_string(), (object_type, args));
    Ok(())
}

fn boot_build(b: &AppBuilder, taxonomy: &str, object_type: &Value, args: &Value) -> Taxonomy {
    crate::post_types::with_boot_ctx(b, |ctx| build_taxonomy(ctx, taxonomy, object_type, args))
}

/// Boot: the shared registry with the core taxonomies (for code reading
/// `ctx.reg::<TaxonomyRegistry>()` directly) and the default taxonomy hooks.
pub fn register(b: &mut AppBuilder) {
    b.registry::<TaxonomyRegistry>();
    b.registry::<TaxonomyBootArgs>();
    let initial = crate::post_types::with_boot_ctx(b, |ctx| {
        initial_taxonomy_args(ctx).into_iter().map(|(n, ot, a)| (n, build_taxonomy(ctx, n, &ot, &a))).collect::<Vec<_>>()
    });
    for (name, tax) in initial {
        b.registry::<TaxonomyRegistry>().taxonomies.insert(name.to_string(), tax);
    }
}

/// `get_taxonomy()` result as a WP-style `RfResult` (`invalid_taxonomy` error).
pub fn require_taxonomy(ctx: &Ctx, taxonomy: &str) -> RfResult<Result<Rc<Taxonomy>, WpError>> {
    Ok(get_taxonomy(ctx, taxonomy).ok_or_else(|| WpError::new("invalid_taxonomy", "Invalid taxonomy.")))
}
