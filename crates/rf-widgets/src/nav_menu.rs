//! wp-includes/nav-menu.php: nav menu objects, locations and items.
//!
//! Menus are `nav_menu` terms ([`Term`]); menu items are `WP_Post` objects decorated by
//! [`wp_setup_nav_menu_item`], represented as PHP-object-like [`Value`] maps (the post
//! fields of [`rf_models::Post::to_value`] plus `db_id`, `menu_item_parent`, `object_id`,
//! `object`, `type`, `type_label`, `title`, `url`, `target`, `attr_title`, `description`,
//! `classes`, `xfn`, `_invalid`), so the `wp_get_nav_menu_items`, `nav_menu_css_class` ...
//! filters see what PHP passes. `$_wp_registered_nav_menus` lives in request state.

#![allow(clippy::result_large_err)] // WpError is the PHP WP_Error; boxing it would only add noise.

use crate::state;
use crate::util::{__, _x, get, get_s, isset, not_empty, s, sprintf, to_map, values};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, WpError, json};
use rf_models::{Post, Term};

/// A term object as a PHP value.
pub fn term_value(t: &Term) -> Value {
    rf_models::terms::term_to_value(t)
}

/// A `WP_Term` back from a (filtered) PHP value.
pub fn term_from_value(v: &Value) -> Option<Term> {
    if !v.is_object() {
        return None;
    }
    let m = to_map(v);
    Some(Term {
        term_id: value_intval(m.get("term_id").unwrap_or(&Value::Null)).max(0) as u64,
        name: m.get("name").map(s).unwrap_or_default(),
        slug: m.get("slug").map(s).unwrap_or_default(),
        term_group: value_intval(m.get("term_group").unwrap_or(&Value::Null)),
        term_taxonomy_id: value_intval(m.get("term_taxonomy_id").unwrap_or(&Value::Null)).max(0) as u64,
        taxonomy: m.get("taxonomy").map(s).unwrap_or_default(),
        description: m.get("description").map(s).unwrap_or_default(),
        parent: value_intval(m.get("parent").unwrap_or(&Value::Null)).max(0) as u64,
        count: value_intval(m.get("count").unwrap_or(&Value::Null)),
        filter: m.get("filter").map(s).unwrap_or_else(|| "raw".into()),
        object_id: None,
    })
}

/// `wp_get_nav_menu_object( $menu )`: by term object, ID, slug or name.
pub fn wp_get_nav_menu_object(ctx: &Ctx, menu: &Value) -> Option<Term> {
    let mut menu_obj: Option<Term> = if menu.is_object() { term_from_value(menu) } else { None };
    if truthy(menu) && menu_obj.is_none() {
        let id = value_intval(menu);
        if id > 0 {
            menu_obj = rf_models::terms::get_term(ctx, id as u64, "nav_menu").ok().flatten();
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "slug", menu, "nav_menu").ok().flatten();
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "name", menu, "nav_menu").ok().flatten();
        }
    }
    let v = menu_obj.as_ref().map(term_value).unwrap_or(Value::Bool(false));
    let r = apply_filters(ctx, "wp_get_nav_menu_object", v, std::slice::from_ref(menu));
    term_from_value(&r)
}

/// `is_nav_menu( $menu )`.
pub fn is_nav_menu(ctx: &Ctx, menu: &Value) -> bool {
    if !truthy(menu) {
        return false;
    }
    wp_get_nav_menu_object(ctx, menu).is_some_and(|m| m.taxonomy == "nav_menu")
}

/// `register_nav_menus( $locations )`.
pub fn register_nav_menus(ctx: &Ctx, locations: &[(&str, &str)]) {
    rf_theme::add_theme_support(ctx, "menus", vec![]);
    if locations.iter().any(|(k, _)| k.parse::<i64>().is_ok()) {
        crate::api::_doing_it_wrong(ctx, "register_nav_menus", &__(ctx, "Nav menu locations must be strings."), "5.3.0");
    }
    state::with_mut(ctx, |st| {
        let m = st.registered_nav_menus.get_or_insert_with(Map::new);
        for (k, v) in locations {
            m.insert(k.to_string(), json!(v));
        }
    });
}

/// `register_nav_menu( $location, $description )`.
pub fn register_nav_menu(ctx: &Ctx, location: &str, description: &str) {
    register_nav_menus(ctx, &[(location, description)]);
}

/// `unregister_nav_menu( $location )`.
pub fn unregister_nav_menu(ctx: &Ctx, location: &str) -> bool {
    let (removed, empty) = state::with_mut(ctx, |st| match st.registered_nav_menus.as_mut() {
        Some(m) if m.contains_key(location) => {
            m.shift_remove(location);
            (true, m.is_empty())
        }
        _ => (false, false),
    });
    if removed && empty {
        rf_theme::supports::_remove_theme_support(ctx, "menus");
    }
    removed
}

/// `get_registered_nav_menus()`.
pub fn get_registered_nav_menus(ctx: &Ctx) -> Map<String, Value> {
    state::with(ctx, |st| st.registered_nav_menus.clone().unwrap_or_default())
}

/// `get_nav_menu_locations()`.
pub fn get_nav_menu_locations(ctx: &Ctx) -> Map<String, Value> {
    match rf_theme::get_theme_mod(ctx, "nav_menu_locations", Value::Bool(false)) {
        v @ (Value::Object(_) | Value::Array(_)) => to_map(&v),
        _ => Map::new(),
    }
}

/// `has_nav_menu( $location )`.
pub fn has_nav_menu(ctx: &Ctx, location: &str) -> bool {
    let mut has = false;
    if get_registered_nav_menus(ctx).contains_key(location) {
        has = get_nav_menu_locations(ctx).get(location).is_some_and(truthy);
    }
    rf_core::hooks::apply_filters_bool(ctx, "has_nav_menu", has, &[json!(location)])
}

/// `wp_get_nav_menu_name( $location )`.
pub fn wp_get_nav_menu_name(ctx: &Ctx, location: &str) -> String {
    let mut name = String::new();
    if let Some(id) = get_nav_menu_locations(ctx).get(location)
        && let Some(menu) = wp_get_nav_menu_object(ctx, id)
        && !menu.name.is_empty()
        && menu.name != "0"
    {
        name = menu.name;
    }
    s(&apply_filters(ctx, "wp_get_nav_menu_name", json!(name), &[json!(location)]))
}

/// `is_nav_menu_item( $menu_item_id )`.
pub fn is_nav_menu_item(ctx: &Ctx, id: u64) -> bool {
    rf_models::posts::get_post_type(ctx, id).ok().flatten().as_deref() == Some("nav_menu_item")
}

/// `wp_create_nav_menu( $menu_name )`.
pub fn wp_create_nav_menu(ctx: &Ctx, menu_name: &str) -> Result<u64, WpError> {
    wp_update_nav_menu_object(ctx, 0, &json!({"menu-name": menu_name}))
}

/// `wp_delete_nav_menu( $menu )`: `Ok(false)` when there is no such menu.
pub fn wp_delete_nav_menu(ctx: &Ctx, menu: &Value) -> Result<bool, WpError> {
    let Some(menu) = wp_get_nav_menu_object(ctx, menu) else {
        return Ok(false);
    };
    if let Ok(Ok(objects)) = rf_models::terms::get_objects_in_term(ctx, &[menu.term_id as i64], &["nav_menu"], "ASC") {
        for item in objects {
            let _ = rf_models::posts::delete::wp_delete_post(ctx, item, false);
        }
    }
    let result = rf_models::terms::wp_delete_term(ctx, menu.term_id, "nav_menu", &json!({})).unwrap_or(Ok(false));
    let mut locations = get_nav_menu_locations(ctx);
    for (_, v) in locations.iter_mut() {
        if value_intval(v) == menu.term_id as i64 && v.is_number() {
            *v = json!(0);
        }
    }
    let _ = rf_theme::set_theme_mod(ctx, "nav_menu_locations", Value::Object(locations));
    if matches!(result, Ok(true)) {
        rf_core::hooks::do_action(ctx, "wp_delete_nav_menu", &[json!(menu.term_id)]);
    }
    result
}

fn menu_exists_error(ctx: &Ctx, name: &str) -> WpError {
    WpError::new(
        "menu_exists",
        sprintf(&__(ctx, "The menu name %s conflicts with another menu name. Please try another."), &[&format!("<strong>{}</strong>", crate::util::esc_html(ctx, name))]),
    )
}

/// `wp_update_nav_menu_object( $menu_id, $menu_data )` (data with `menu-name`,
/// `description`, `parent`).
pub fn wp_update_nav_menu_object(ctx: &Ctx, menu_id: u64, menu_data: &Value) -> Result<u64, WpError> {
    let menu = wp_get_nav_menu_object(ctx, &json!(menu_id));
    let name = get_s(menu_data, "menu-name");
    let args = json!({
        "description": get_s(menu_data, "description"),
        "name": name,
        "parent": if isset(menu_data, "parent") { value_intval(get(menu_data, "parent")) } else { 0 },
        "slug": null,
    });
    let existing = rf_models::terms::get_term_by(ctx, "name", get(menu_data, "menu-name"), "nav_menu").ok().flatten();
    if let Some(e) = &existing
        && e.term_id != menu_id
    {
        return Err(menu_exists_error(ctx, &name));
    }
    let Some(menu) = menu else {
        if existing.is_some() {
            return Err(menu_exists_error(ctx, &name));
        }
        let (term_id, _) = rf_models::terms::wp_insert_term_unslashed(ctx, &name, "nav_menu", &args).map_err(|e| WpError::new("db_error", e.to_string()))??;
        rf_core::hooks::do_action(ctx, "wp_create_nav_menu", &[json!(term_id), menu_data.clone()]);
        return Ok(term_id);
    };
    let (term_id, _) = rf_models::terms::wp_update_term_unslashed(ctx, menu.term_id, "nav_menu", &args).map_err(|e| WpError::new("db_error", e.to_string()))??;
    rf_core::hooks::do_action(ctx, "wp_update_nav_menu", &[json!(term_id), menu_data.clone()]);
    Ok(term_id)
}

/// `wp_update_nav_menu_item( $menu_id, $menu_item_db_id, $menu_item_data, $fire_after_hooks )`.
pub fn wp_update_nav_menu_item(ctx: &Ctx, menu_id: u64, menu_item_db_id: u64, menu_item_data: &Value, fire_after_hooks: bool) -> Result<u64, WpError> {
    if menu_item_db_id != 0 && !is_nav_menu_item(ctx, menu_item_db_id) {
        return Err(WpError::new("update_nav_menu_item_failed", __(ctx, "The given object ID is not that of a menu item.")));
    }
    let menu = wp_get_nav_menu_object(ctx, &json!(menu_id));
    if menu.is_none() && menu_id != 0 {
        return Err(WpError::new("invalid_menu_id", __(ctx, "Invalid menu ID.")));
    }
    let defaults = json!({
        "menu-item-db-id": menu_item_db_id, "menu-item-object-id": 0, "menu-item-object": "", "menu-item-parent-id": 0,
        "menu-item-position": 0, "menu-item-type": "custom", "menu-item-title": "", "menu-item-url": "",
        "menu-item-description": "", "menu-item-attr-title": "", "menu-item-target": "", "menu-item-classes": "",
        "menu-item-xfn": "", "menu-item-status": "", "menu-item-post-date": "", "menu-item-post-date-gmt": "",
    });
    let mut a = crate::util::parse_args(menu_item_data, &defaults);
    let g = |a: &Map<String, Value>, k: &str| a.get(k).cloned().unwrap_or(Value::Null);
    if menu_id == 0 {
        a.insert("menu-item-position".into(), json!(1));
    } else if value_intval(&g(&a, "menu-item-position")) == 0 {
        let items = wp_get_nav_menu_items(ctx, &json!(menu_id), &json!({"post_status": "publish,draft"})).unwrap_or_default();
        let pos = match items.last() {
            Some(last) if isset(last, "menu_order") => json!(1 + value_intval(get(last, "menu_order"))),
            _ => json!(items.len().saturating_sub(1)),
        };
        a.insert("menu-item-position".into(), pos);
    }
    let mut original_parent: i64 = if menu_item_db_id > 0 { value_intval(&rf_models::posts::get_post_field(ctx, "post_parent", menu_item_db_id, "raw").unwrap_or(Value::Null)) } else { 0 };
    let item_type = s(&g(&a, "menu-item-type"));
    if item_type == "custom" {
        a.insert("menu-item-url".into(), json!(crate::util::trim(&s(&g(&a, "menu-item-url")))));
    } else {
        a.insert("menu-item-url".into(), json!(""));
        let mut original_title = String::new();
        let object_id = value_intval(&g(&a, "menu-item-object-id")).max(0) as u64;
        let object = s(&g(&a, "menu-item-object"));
        match item_type.as_str() {
            "taxonomy" => {
                if let Ok(Some(t)) = rf_models::terms::get_term(ctx, object_id, &object) {
                    original_parent = t.parent as i64;
                    original_title = t.name;
                }
            }
            "post_type" => {
                if let Ok(Some(p)) = rf_models::posts::get_post(ctx, object_id) {
                    original_parent = p.post_parent as i64;
                    original_title = p.post_title;
                }
            }
            "post_type_archive" => {
                if let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &object) {
                    original_title = pt.labels.get("archives").cloned().unwrap_or_default();
                }
            }
            _ => {}
        }
        if rf_formatting::phpfn::stripslashes(&s(&g(&a, "menu-item-title"))) == original_title {
            a.insert("menu-item-title".into(), json!(""));
        }
        if s(&g(&a, "menu-item-title")).is_empty() && s(&g(&a, "menu-item-description")).is_empty() {
            a.insert("menu-item-description".into(), json!(" "));
        }
    }
    let mut post = Map::new();
    post.insert("menu_order".into(), g(&a, "menu-item-position"));
    post.insert("ping_status".into(), json!(0));
    post.insert("post_content".into(), g(&a, "menu-item-description"));
    post.insert("post_excerpt".into(), g(&a, "menu-item-attr-title"));
    post.insert("post_parent".into(), json!(original_parent));
    post.insert("post_title".into(), g(&a, "menu-item-title"));
    post.insert("post_type".into(), json!("nav_menu_item"));
    if let Some(d) = rf_models::posts::insert::wp_resolve_post_date(ctx, &s(&g(&a, "menu-item-post-date")), &s(&g(&a, "menu-item-post-date-gmt"))) {
        post.insert("post_date".into(), json!(d));
    }
    let update = menu_item_db_id != 0;
    let mut db_id = menu_item_db_id;
    let status = s(&g(&a, "menu-item-status"));
    let dberr = |e: rf_core::RfError| WpError::new("db_insert_error", e.to_string());
    if !update {
        post.insert("ID".into(), json!(0));
        post.insert("post_status".into(), json!(if status == "publish" { "publish" } else { "draft" }));
        db_id = rf_models::posts::insert::wp_insert_post(ctx, &Value::Object(post.clone()), fire_after_hooks).map_err(dberr)??;
        if db_id == 0 {
            return Ok(0);
        }
        rf_core::hooks::do_action(ctx, "wp_add_nav_menu_item", &[json!(menu_id), json!(db_id), Value::Object(a.clone())]);
    }
    if let Some(menu) = &menu
        && menu_id != 0
    {
        let in_term = update && matches!(rf_models::terms::is_object_in_term(ctx, db_id, "nav_menu", &[json!(menu.term_id)]), Ok(Ok(true)));
        if !in_term {
            rf_models::terms::wp_set_object_terms(ctx, db_id, &[json!(menu.term_id)], "nav_menu", false).map_err(dberr)??;
        }
    }
    if item_type == "custom" {
        a.insert("menu-item-object-id".into(), json!(db_id));
        a.insert("menu-item-object".into(), json!("custom"));
    }
    if value_intval(&g(&a, "menu-item-parent-id")) == db_id as i64 {
        a.insert("menu-item-parent-id".into(), json!(0));
    }
    let key = |v: &Value| rf_formatting::sanitize::sanitize_key(ctx, &s(v));
    let meta = |k: &str, v: Value| {
        let _ = rf_models::meta::update_post_meta(ctx, db_id, k, v, &Value::Null);
    };
    meta("_menu_item_type", json!(key(&g(&a, "menu-item-type"))));
    meta("_menu_item_menu_item_parent", json!(value_intval(&g(&a, "menu-item-parent-id")).to_string()));
    meta("_menu_item_object_id", json!(value_intval(&g(&a, "menu-item-object-id")).to_string()));
    meta("_menu_item_object", json!(key(&g(&a, "menu-item-object"))));
    meta("_menu_item_target", json!(key(&g(&a, "menu-item-target"))));
    let classes: Vec<Value> = s(&g(&a, "menu-item-classes")).split(' ').map(|c| json!(rf_formatting::sanitize::sanitize_html_class(ctx, c, ""))).collect();
    let xfn: Vec<String> = s(&g(&a, "menu-item-xfn")).split(' ').map(|c| rf_formatting::sanitize::sanitize_html_class(ctx, c, "")).collect();
    a.insert("menu-item-classes".into(), json!(classes));
    a.insert("menu-item-xfn".into(), json!(xfn.join(" ")));
    meta("_menu_item_classes", json!(classes));
    meta("_menu_item_xfn", json!(xfn.join(" ")));
    meta("_menu_item_url", json!(rf_formatting::escape::sanitize_url(ctx, &s(&g(&a, "menu-item-url")), None)));
    if menu_id == 0 {
        meta("_menu_item_orphaned", json!(ctx.time().to_string()));
    } else if truthy(&rf_models::meta::get_post_meta(ctx, db_id, "_menu_item_orphaned", false).unwrap_or(Value::Null)) {
        let _ = rf_models::meta::delete_post_meta(ctx, db_id, "_menu_item_orphaned", &Value::Null);
    }
    if update {
        post.insert("ID".into(), json!(db_id));
        post.insert("post_status".into(), json!(if status == "draft" { "draft" } else { "publish" }));
        rf_models::posts::insert::wp_update_post(ctx, &Value::Object(post), true).map_err(dberr)??;
    }
    rf_core::hooks::do_action(ctx, "wp_update_nav_menu_item", &[json!(menu_id), json!(db_id), Value::Object(a)]);
    Ok(db_id)
}

/// `wp_get_nav_menus( $args )`.
pub fn wp_get_nav_menus(ctx: &Ctx, args: &Value) -> Vec<Term> {
    let a = rf_core::util::wp_parse_args(args, &json!({"taxonomy": "nav_menu", "hide_empty": false, "orderby": "name"}));
    let terms: Vec<Term> = match rf_models::terms::query::get_terms(ctx, &a) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(v))) => v,
        _ => vec![],
    };
    let v = apply_filters(ctx, "wp_get_nav_menus", Value::Array(terms.iter().map(term_value).collect()), &[a]);
    values(&v).iter().filter_map(term_from_value).collect()
}

/// `wp_get_nav_menu_items( $menu, $args )`: `None` = `false` (no such menu).
pub fn wp_get_nav_menu_items(ctx: &Ctx, menu: &Value, args: &Value) -> Option<Vec<Value>> {
    let menu = wp_get_nav_menu_object(ctx, menu)?;
    if !rf_models::taxonomies::taxonomy_exists(ctx, "nav_menu") {
        return None;
    }
    let defaults = json!({
        "order": "ASC", "orderby": "menu_order", "post_type": "nav_menu_item", "post_status": "publish",
        "output": "ARRAY_A", "output_key": "menu_order", "nopaging": true, "update_menu_item_cache": true,
        "tax_query": [{"taxonomy": "nav_menu", "field": "term_taxonomy_id", "terms": menu.term_taxonomy_id}],
    });
    let a = rf_core::util::wp_parse_args(args, &defaults);
    let posts = if menu.count > 0 { rf_query::query::get_posts(ctx, &a) } else { vec![] };
    if truthy(get(&a, "update_menu_item_cache")) {
        update_menu_item_cache(ctx, &posts);
    }
    let mut items: Vec<Value> = posts.iter().map(|p| wp_setup_nav_menu_item(ctx, p.to_value())).collect();
    if !ctx.is_admin() {
        items.retain(|i| !not_empty(i, "_invalid"));
    }
    if get(&a, "output") == &json!("ARRAY_A") {
        let key = get_s(&a, "output_key");
        crate::util::wp_list_sort_asc(&mut items, &key);
        for (i, item) in items.iter_mut().enumerate() {
            if let Value::Object(m) = item {
                m.insert(key.clone(), json!(i + 1));
            }
        }
    }
    let v = apply_filters(ctx, "wp_get_nav_menu_items", Value::Array(items), &[term_value(&menu), a]);
    Some(values(&v))
}

/// `update_menu_item_cache( $menu_items )`.
pub fn update_menu_item_cache(ctx: &Ctx, items: &[Post]) {
    let mut post_ids = vec![];
    let mut term_ids = vec![];
    for item in items {
        if item.post_type != "nav_menu_item" {
            continue;
        }
        let object_id = value_intval(&rf_models::meta::get_post_meta(ctx, item.id, "_menu_item_object_id", true).unwrap_or(Value::Null));
        let ty = s(&rf_models::meta::get_post_meta(ctx, item.id, "_menu_item_type", true).unwrap_or(Value::Null));
        if ty == "post_type" {
            post_ids.push(object_id.max(0) as u64);
        } else if ty == "taxonomy" {
            term_ids.push(object_id.max(0) as u64);
        }
    }
    if !post_ids.is_empty() {
        let _ = rf_models::posts::_prime_post_caches(ctx, &post_ids, false);
    }
    if !term_ids.is_empty() {
        let _ = rf_models::terms::_prime_term_caches(ctx, &term_ids, true);
    }
}

fn post_meta_s(ctx: &Ctx, id: u64, key: &str) -> Value {
    rf_models::meta::get_post_meta(ctx, id, key, true).unwrap_or(json!(""))
}

fn permalink(ctx: &Ctx, id: u64) -> Value {
    rf_rewrite::links::get_permalink(ctx, rf_rewrite::links::PostArg::Id(id), false).map(Value::String).unwrap_or(Value::Bool(false))
}

/// `get_post_states( $post )` (wp-admin/includes/template.php).
pub fn get_post_states(ctx: &Ctx, post: &Post) -> Map<String, Value> {
    let mut states = Map::new();
    // `$_REQUEST['post_status']` (POST overrides GET).
    let req_status = {
        let p = get(&ctx.req.post, "post_status");
        s(if p.is_null() { get(&ctx.req.get, "post_status") } else { p })
    };
    let mut n = 0usize;
    let mut push = |states: &mut Map<String, Value>, v: String| {
        while states.contains_key(&n.to_string()) {
            n += 1;
        }
        states.insert(n.to_string(), json!(v));
    };
    if !post.post_password.is_empty() {
        states.insert("protected".into(), json!(_x(ctx, "Password protected", "post status")));
    }
    if post.post_status == "private" && req_status != "private" {
        states.insert("private".into(), json!(_x(ctx, "Private", "post status")));
    }
    let changeset = || truthy(&rf_models::meta::get_post_meta(ctx, post.id, "_customize_changeset_uuid", true).unwrap_or(Value::Null));
    if post.post_status == "draft" {
        if changeset() {
            push(&mut states, __(ctx, "Customization Draft"));
        } else if req_status != "draft" {
            states.insert("draft".into(), json!(_x(ctx, "Draft", "post status")));
        }
    } else if post.post_status == "trash" && changeset() {
        push(&mut states, _x(ctx, "Customization Draft", "post status"));
    }
    if post.post_status == "pending" && req_status != "pending" {
        states.insert("pending".into(), json!(_x(ctx, "Pending", "post status")));
    }
    if rf_models::posts::is_sticky(ctx, post.id) {
        states.insert("sticky".into(), json!(_x(ctx, "Sticky", "post status")));
    }
    if post.post_status == "future" {
        states.insert("scheduled".into(), json!(_x(ctx, "Scheduled", "post status")));
    }
    let opt_i = |k: &str| value_intval(&rf_core::options::get_option(ctx, k));
    if s(&rf_core::options::get_option(ctx, "show_on_front")) == "page" {
        if opt_i("page_on_front") == post.id as i64 {
            states.insert("page_on_front".into(), json!(_x(ctx, "Front Page", "page label")));
        }
        if opt_i("page_for_posts") == post.id as i64 {
            states.insert("page_for_posts".into(), json!(_x(ctx, "Posts Page", "page label")));
        }
    }
    if opt_i("wp_page_for_privacy_policy") == post.id as i64 {
        states.insert("page_for_privacy_policy".into(), json!(_x(ctx, "Privacy Policy Page", "page label")));
    }
    to_map(&apply_filters(ctx, "display_post_states", Value::Object(states), &[post.to_value()]))
}

/// `wp_setup_nav_menu_item( $menu_item )` on a post / term / menu item value.
pub fn wp_setup_nav_menu_item(ctx: &Ctx, menu_item: Value) -> Value {
    let pre = apply_filters(ctx, "pre_wp_setup_nav_menu_item", Value::Null, std::slice::from_ref(&menu_item));
    if !pre.is_null() {
        return pre;
    }
    let mut m = to_map(&menu_item);
    let has = |m: &Map<String, Value>, k: &str| m.get(k).is_some_and(|v| !v.is_null());
    let gs = |m: &Map<String, Value>, k: &str| m.get(k).map(s).unwrap_or_default();
    let no_title = |ctx: &Ctx, id: &Value| sprintf(&__(ctx, "#%d (no title)"), &[&value_intval(id).to_string()]);
    if has(&m, "post_type") {
        let id = value_intval(m.get("ID").unwrap_or(&Value::Null)).max(0) as u64;
        if gs(&m, "post_type") == "nav_menu_item" {
            m.insert("db_id".into(), json!(id));
            for (prop, key) in [("menu_item_parent", "_menu_item_menu_item_parent"), ("object_id", "_menu_item_object_id"), ("object", "_menu_item_object"), ("type", "_menu_item_type")] {
                if !has(&m, prop) {
                    m.insert(prop.into(), post_meta_s(ctx, id, key));
                }
            }
            let ty = gs(&m, "type");
            let object = gs(&m, "object");
            let object_id = value_intval(m.get("object_id").unwrap_or(&Value::Null)).max(0) as u64;
            let post_title = gs(&m, "post_title");
            if ty == "post_type" {
                if let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &object) {
                    m.insert("type_label".into(), json!(obj.labels.get("singular_name").cloned().unwrap_or_default()));
                    if ctx.is_admin()
                        && let Ok(Some(menu_post)) = rf_models::posts::get_post(ctx, object_id)
                    {
                        let states = get_post_states(ctx, &menu_post);
                        if !states.is_empty() {
                            let joined = states.values().map(s).collect::<Vec<_>>().join(", ");
                            m.insert("type_label".into(), json!(rf_formatting::text::wp_strip_all_tags(&joined, false)));
                        }
                    }
                } else {
                    m.insert("type_label".into(), json!(object));
                    m.insert("_invalid".into(), json!(true));
                }
                if rf_models::posts::get_post_status(ctx, object_id).ok().flatten().as_deref() == Some("trash") {
                    m.insert("_invalid".into(), json!(true));
                }
                let original_title = match rf_models::posts::get_post(ctx, object_id).ok().flatten() {
                    Some(orig) => {
                        m.insert("url".into(), permalink(ctx, orig.id));
                        s(&apply_filters(ctx, "the_title", json!(orig.post_title), &[json!(orig.id)]))
                    }
                    None => {
                        m.insert("url".into(), json!(""));
                        m.insert("_invalid".into(), json!(true));
                        String::new()
                    }
                };
                let original_title = if original_title.is_empty() { no_title(ctx, m.get("object_id").unwrap_or(&Value::Null)) } else { original_title };
                m.insert("title".into(), json!(if post_title.is_empty() { original_title } else { post_title }));
            } else if ty == "post_type_archive" {
                if let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &object) {
                    m.insert("title".into(), json!(if post_title.is_empty() { obj.labels.get("archives").cloned().unwrap_or_default() } else { post_title }));
                } else {
                    m.insert("_invalid".into(), json!(true));
                }
                m.insert("type_label".into(), json!(__(ctx, "Post Type Archive")));
                let url = rf_rewrite::links::get_post_type_archive_link(ctx, &object).map(Value::String).unwrap_or(Value::Bool(false));
                m.insert("url".into(), url);
            } else if ty == "taxonomy" {
                if let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &object) {
                    m.insert("type_label".into(), json!(tax.labels.get("singular_name").cloned().unwrap_or_default()));
                } else {
                    m.insert("type_label".into(), json!(object));
                    m.insert("_invalid".into(), json!(true));
                }
                let original_title = match rf_models::terms::get_term(ctx, object_id, &object).ok().flatten() {
                    Some(t) => {
                        let url = rf_rewrite::links::get_term_link(ctx, rf_rewrite::links::TermArg::Id(object_id), &object).unwrap_or_default();
                        m.insert("url".into(), json!(url));
                        t.name
                    }
                    None => {
                        m.insert("url".into(), json!(""));
                        m.insert("_invalid".into(), json!(true));
                        String::new()
                    }
                };
                let original_title = if original_title.is_empty() { no_title(ctx, m.get("object_id").unwrap_or(&Value::Null)) } else { original_title };
                m.insert("title".into(), json!(if post_title.is_empty() { original_title } else { post_title }));
            } else {
                m.insert("type_label".into(), json!(__(ctx, "Custom Link")));
                m.insert("title".into(), json!(post_title));
                if !has(&m, "url") {
                    m.insert("url".into(), post_meta_s(ctx, id, "_menu_item_url"));
                }
            }
            if !has(&m, "target") {
                m.insert("target".into(), post_meta_s(ctx, id, "_menu_item_target"));
            }
            if !has(&m, "attr_title") {
                let v = apply_filters(ctx, "nav_menu_attr_title", m.get("post_excerpt").cloned().unwrap_or(json!("")), &[]);
                m.insert("attr_title".into(), v);
            }
            if !has(&m, "description") {
                let trimmed = rf_formatting::text::wp_trim_words(ctx, &gs(&m, "post_content"), 200, None);
                m.insert("description".into(), apply_filters(ctx, "nav_menu_description", json!(trimmed), &[]));
            }
            if !has(&m, "classes") {
                let c = rf_models::meta::get_post_meta(ctx, id, "_menu_item_classes", true).unwrap_or(json!(""));
                let c = match c {
                    Value::Array(_) | Value::Object(_) => c,
                    Value::Null => json!([]),
                    other => json!([other]),
                };
                m.insert("classes".into(), c);
            }
            if !has(&m, "xfn") {
                m.insert("xfn".into(), post_meta_s(ctx, id, "_menu_item_xfn"));
            }
        } else {
            m.insert("db_id".into(), json!(0));
            m.insert("menu_item_parent".into(), json!(0));
            m.insert("object_id".into(), json!(id));
            m.insert("type".into(), json!("post_type"));
            let pt = gs(&m, "post_type");
            let obj = rf_models::post_types::get_post_type_object(ctx, &pt);
            m.insert("object".into(), json!(obj.map(|o| o.name.clone()).unwrap_or_default()));
            m.insert("type_label".into(), json!(obj.and_then(|o| o.labels.get("singular_name").cloned()).unwrap_or_default()));
            if gs(&m, "post_title").is_empty() {
                m.insert("post_title".into(), json!(no_title(ctx, &json!(id))));
            }
            m.insert("title".into(), m["post_title"].clone());
            m.insert("url".into(), permalink(ctx, id));
            m.insert("target".into(), json!(""));
            m.insert("attr_title".into(), apply_filters(ctx, "nav_menu_attr_title", json!(""), &[]));
            m.insert("description".into(), apply_filters(ctx, "nav_menu_description", json!(""), &[]));
            m.insert("classes".into(), json!([]));
            m.insert("xfn".into(), json!(""));
        }
    } else if has(&m, "taxonomy") {
        let term_id = value_intval(m.get("term_id").unwrap_or(&Value::Null)).max(0) as u64;
        let taxonomy = gs(&m, "taxonomy");
        m.insert("ID".into(), m.get("term_id").cloned().unwrap_or(Value::Null));
        m.insert("db_id".into(), json!(0));
        m.insert("menu_item_parent".into(), json!(0));
        m.insert("object_id".into(), json!(term_id));
        m.insert("post_parent".into(), json!(value_intval(m.get("parent").unwrap_or(&Value::Null))));
        m.insert("type".into(), json!("taxonomy"));
        let tax = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy);
        m.insert("object".into(), json!(tax.as_ref().map(|t| t.name.clone()).unwrap_or_default()));
        m.insert("type_label".into(), json!(tax.as_ref().and_then(|t| t.labels.get("singular_name").cloned()).unwrap_or_default()));
        m.insert("title".into(), m.get("name").cloned().unwrap_or(json!("")));
        let url = term_from_value(&menu_item).and_then(|t| rf_rewrite::links::get_term_link(ctx, rf_rewrite::links::TermArg::Term(&t), &taxonomy)).unwrap_or_default();
        m.insert("url".into(), json!(url));
        m.insert("target".into(), json!(""));
        m.insert("attr_title".into(), json!(""));
        m.insert("description".into(), rf_models::terms::get_term_field(ctx, "description", term_id, &taxonomy, "display").unwrap_or(json!("")));
        m.insert("classes".into(), json!([]));
        m.insert("xfn".into(), json!(""));
    }
    apply_filters(ctx, "wp_setup_nav_menu_item", Value::Object(m), &[])
}

/// `wp_get_associated_nav_menu_items( $object_id, $object_type, $taxonomy )`.
pub fn wp_get_associated_nav_menu_items(ctx: &Ctx, object_id: u64, object_type: &str, taxonomy: &str) -> Vec<u64> {
    let q = rf_query::query::WpQuery::empty();
    let posts = match q.query(ctx, &json!({"meta_key": "_menu_item_object_id", "meta_value": object_id, "post_status": "any", "post_type": "nav_menu_item", "posts_per_page": -1})) {
        Ok(rf_query::query::PostsResult::Posts(p)) => p,
        _ => vec![],
    };
    let mut ids: Vec<u64> = vec![];
    for p in posts {
        if !is_nav_menu_item(ctx, p.id) {
            continue;
        }
        let ty = s(&post_meta_s(ctx, p.id, "_menu_item_type"));
        let ok = (object_type == "post_type" && ty == "post_type") || (object_type == "taxonomy" && ty == "taxonomy" && s(&post_meta_s(ctx, p.id, "_menu_item_object")) == taxonomy);
        if ok && !ids.contains(&p.id) {
            ids.push(p.id);
        }
    }
    ids
}

/// `_wp_delete_post_menu_item( $object_id )` (on `delete_post`).
pub fn _wp_delete_post_menu_item(ctx: &Ctx, object_id: u64) {
    for id in wp_get_associated_nav_menu_items(ctx, object_id, "post_type", "") {
        let _ = rf_models::posts::delete::wp_delete_post(ctx, id, true);
    }
}

/// `_wp_delete_tax_menu_item( $object_id, $tt_id, $taxonomy )` (on `delete_term`).
pub fn _wp_delete_tax_menu_item(ctx: &Ctx, object_id: u64, taxonomy: &str) {
    for id in wp_get_associated_nav_menu_items(ctx, object_id, "taxonomy", taxonomy) {
        let _ = rf_models::posts::delete::wp_delete_post(ctx, id, true);
    }
}

/// `_wp_auto_add_pages_to_menu( $new_status, $old_status, $post )`.
pub fn _wp_auto_add_pages_to_menu(ctx: &Ctx, new_status: &str, old_status: &str, post: &Value) {
    if new_status != "publish" || old_status == "publish" || get_s(post, "post_type") != "page" {
        return;
    }
    if not_empty(post, "post_parent") {
        return;
    }
    let opt = rf_core::options::get_option(ctx, "nav_menu_options");
    let auto_add = match &opt {
        Value::Object(_) | Value::Array(_) if isset(&opt, "auto_add") => get(&opt, "auto_add").clone(),
        _ => return,
    };
    if !truthy(&auto_add) || !(auto_add.is_array() || auto_add.is_object()) {
        return;
    }
    let post_id = value_intval(get(post, "ID"));
    let args = json!({"menu-item-object-id": post_id, "menu-item-object": get_s(post, "post_type"), "menu-item-type": "post_type", "menu-item-status": "publish"});
    'menus: for menu_id in values(&auto_add) {
        let Some(items) = wp_get_nav_menu_items(ctx, &menu_id, &json!({"post_status": "publish,draft"})) else {
            continue;
        };
        for item in &items {
            if post_id == value_intval(get(item, "object_id")) {
                continue 'menus;
            }
        }
        let _ = wp_update_nav_menu_item(ctx, value_intval(&menu_id).max(0) as u64, 0, &args, true);
    }
}

/// `_wp_menus_changed()` (on `after_switch_theme`).
pub fn _wp_menus_changed(ctx: &Ctx) {
    let old = rf_core::options::get_option_or(ctx, "theme_switch_menu_locations", json!([]));
    let new = get_nav_menu_locations(ctx);
    let mapped = wp_map_nav_menu_locations(ctx, new, to_map(&old));
    let _ = rf_theme::set_theme_mod(ctx, "nav_menu_locations", Value::Object(mapped));
    let _ = rf_core::options::delete_option(ctx, "theme_switch_menu_locations");
}

/// `wp_map_nav_menu_locations( $new_nav_menu_locations, $old_nav_menu_locations )`.
pub fn wp_map_nav_menu_locations(ctx: &Ctx, new: Map<String, Value>, mut old: Map<String, Value>) -> Map<String, Value> {
    let registered = get_registered_nav_menus(ctx);
    let mut new: Map<String, Value> = new.into_iter().filter(|(k, _)| registered.contains_key(k)).collect();
    if old.is_empty() {
        return new;
    }
    if old.len() == 1 && registered.len() == 1 {
        if let (Some(k), Some((_, v))) = (registered.keys().next(), old.iter().next_back().map(|(a, b)| (a.clone(), b.clone()))) {
            new.insert(k.clone(), v);
        }
        return new;
    }
    for location in registered.keys() {
        if let Some(v) = old.shift_remove(location) {
            new.insert(location.clone(), v);
        }
    }
    if old.is_empty() {
        return new;
    }
    let groups: [&[&str]; 3] = [&["primary", "menu-1", "main", "header", "navigation", "top"], &["secondary", "menu-2", "footer", "subsidiary", "bottom"], &["social"]];
    // Integer keys (`is_numeric`) only match an identical slug (never, the slugs are not numeric).
    let matches = |loc: &str, slug: &str| {
        if loc.parse::<i64>().is_ok_and(|n| n.to_string() == loc) {
            return false;
        }
        crate::api::stripos(loc, slug) || crate::api::stripos(slug, loc)
    };
    for group in groups {
        for outer_slug in group {
            // PHP reuses `$slug` in the inner loop (see `wp_map_sidebars_widgets()`).
            let mut slug: &str = outer_slug;
            'new_loc: for new_location in registered.keys() {
                if !matches(new_location, slug) {
                    continue;
                }
                let olds: Vec<String> = old.keys().cloned().collect();
                for location in olds {
                    for inner_slug in group {
                        slug = inner_slug;
                        if !matches(&location, slug) {
                            continue;
                        }
                        if old.get(&location).is_some_and(truthy) {
                            let v = old.shift_remove(&location).unwrap_or(Value::Null);
                            new.insert(new_location.clone(), v);
                            continue 'new_loc;
                        }
                    }
                }
            }
        }
    }
    new
}

/// `_wp_reset_invalid_menu_item_parent( $menu_item_data )`.
pub fn _wp_reset_invalid_menu_item_parent(data: Value) -> Value {
    let Value::Object(mut m) = data else {
        return data;
    };
    let id = m.get("ID").map(value_intval).unwrap_or(0);
    let parent = m.get("menu_item_parent").map(value_intval).unwrap_or(0);
    if id != 0 && parent != 0 && id == parent {
        m.insert("menu_item_parent".into(), json!(0));
    }
    Value::Object(m)
}

/// `_wp_check_split_terms_in_menus( $term_id, $new_term_id, $term_taxonomy_id, $taxonomy )`
/// (taxonomy.php, on `split_shared_term`).
pub fn _wp_check_split_terms_in_menus(ctx: &Ctx, term_id: u64, new_term_id: u64, taxonomy: &str) {
    let db = ctx.db();
    let pm = db.postmeta();
    let sql = format!(
        "SELECT m1.post_id\n\t\tFROM {pm} AS m1\n\t\t\tINNER JOIN {pm} AS m2 ON ( m2.post_id = m1.post_id )\n\t\t\tINNER JOIN {pm} AS m3 ON ( m3.post_id = m1.post_id )\n\t\tWHERE ( m1.meta_key = '_menu_item_type' AND m1.meta_value = 'taxonomy' )\n\t\t\tAND ( m2.meta_key = '_menu_item_object' AND m2.meta_value = ? )\n\t\t\tAND ( m3.meta_key = '_menu_item_object_id' AND m3.meta_value = ? )"
    );
    let ids = db.get_col(&sql, (taxonomy, term_id as i64)).unwrap_or_default();
    for id in ids {
        if let Ok(id) = id.parse::<u64>() {
            let _ = rf_models::meta::update_post_meta(ctx, id, "_menu_item_object_id", json!(new_term_id), &json!(term_id));
        }
    }
}

/// `_wp_check_split_nav_menu_terms( $term_id, $new_term_id, $term_taxonomy_id, $taxonomy )`.
pub fn _wp_check_split_nav_menu_terms(ctx: &Ctx, term_id: u64, new_term_id: u64, taxonomy: &str) {
    if taxonomy != "nav_menu" {
        return;
    }
    let mut locations = get_nav_menu_locations(ctx);
    for v in locations.values_mut() {
        if v.as_i64() == Some(term_id as i64) {
            *v = json!(new_term_id);
        }
    }
    let _ = rf_theme::set_theme_mod(ctx, "nav_menu_locations", Value::Object(locations));
}

/// `WP_Classic_To_Block_Menu_Converter::convert( wp_get_nav_menu_object( $menu_id ) )` —
/// the serialized `core/navigation-link` / `core/navigation-submenu` blocks of a classic
/// menu (`None` = `WP_Error`). Wire into `rf_blocklib_site::slots::SiteBlockSlots::classic_menu_to_blocks`.
pub fn classic_menu_to_blocks(ctx: &Ctx, menu_id: u64) -> Option<String> {
    let menu = wp_get_nav_menu_object(ctx, &json!(menu_id))?;
    if menu.taxonomy != "nav_menu" {
        return None;
    }
    let mut items = wp_get_nav_menu_items(ctx, &json!(menu.term_id), &json!({"update_post_term_cache": false})).unwrap_or_default();
    if items.is_empty() {
        return Some(String::new());
    }
    crate::nav_menu_template::_wp_menu_item_classes_by_context(ctx, &mut items);
    let mut by_parent: indexmap::IndexMap<String, Vec<Value>> = indexmap::IndexMap::new();
    for item in &items {
        by_parent.entry(s(get(item, "menu_item_parent"))).or_default().push(item.clone());
    }
    fn to_blocks(items: &[Value], by_parent: &indexmap::IndexMap<String, Vec<Value>>) -> Vec<rf_blocks::ParsedBlock> {
        let mut blocks = vec![];
        for item in items {
            let classes = values(get(item, "classes"));
            let class_name = if truthy(get(item, "classes")) { json!(classes.iter().map(s).collect::<Vec<_>>().join(" ")) } else { Value::Null };
            let id = if !get(item, "object_id").is_null() && get_s(item, "object") != "custom" { get(item, "object_id").clone() } else { Value::Null };
            let target = get(item, "target");
            let opens = !target.is_null() && s(target) == "_blank";
            let xfn = get(item, "xfn");
            let rel = if !xfn.is_null() && !s(xfn).is_empty() { xfn.clone() } else { Value::Null };
            let kind = if get(item, "type").is_null() { "custom".to_string() } else { get_s(item, "type").replace('_', "-") };
            let key = s(get(item, "ID"));
            let children = by_parent.get(&key);
            let mut attrs = Map::new();
            attrs.insert("className".into(), class_name);
            attrs.insert("description".into(), get(item, "description").clone());
            attrs.insert("id".into(), id);
            attrs.insert("kind".into(), json!(kind));
            attrs.insert("label".into(), get(item, "title").clone());
            attrs.insert("opensInNewTab".into(), json!(opens));
            attrs.insert("rel".into(), rel);
            attrs.insert("title".into(), get(item, "attr_title").clone());
            attrs.insert("type".into(), get(item, "object").clone());
            attrs.insert("url".into(), get(item, "url").clone());
            let inner = children.map(|c| to_blocks(c, by_parent)).unwrap_or_default();
            let inner_content: Vec<Option<String>> = inner.iter().map(|b| Some(rf_blocks::serialize::serialize_block(b))).collect();
            blocks.push(rf_blocks::ParsedBlock {
                block_name: Some(if children.is_some() { "core/navigation-submenu" } else { "core/navigation-link" }.to_string()),
                attrs: Value::Object(attrs),
                inner_blocks: inner,
                inner_html: String::new(),
                inner_content,
            });
        }
        blocks
    }
    let first = by_parent.get("0").cloned().unwrap_or_default();
    Some(rf_blocks::serialize::serialize_blocks(&to_blocks(&first, &by_parent)))
}
