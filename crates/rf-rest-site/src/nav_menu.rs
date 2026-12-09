//! The parts of wp-includes/nav-menu.php the menu controllers need
//! (`register_nav_menus()`, `get_nav_menu_locations()`, `wp_get_nav_menu_object()`,
//! `wp_setup_nav_menu_item()`, `wp_update_nav_menu_object()`, `wp_delete_nav_menu()`,
//! `wp_update_nav_menu_item()`).
//!
//! nav-menu.php is not ported by any wave-1/2 crate; `$_wp_registered_nav_menus` lives in
//! request state ([`RegisteredNavMenus`]), filled by [`register_nav_menus`].

use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::{Post, Term};
use indexmap::IndexMap;
use std::sync::Arc;

/// `$_wp_registered_nav_menus` (used when no [`NavMenusSlot`] registry is installed).
#[derive(Default)]
pub struct RegisteredNavMenus(pub IndexMap<String, String>);

/// `(ctx, locations)` — `register_nav_menus()`.
pub type RegisterNavMenusFn = Arc<dyn Fn(&Ctx, &[(&str, &str)]) + Send + Sync>;
/// `(ctx, location) -> removed` — `unregister_nav_menu()`.
pub type UnregisterNavMenuFn = Arc<dyn Fn(&Ctx, &str) -> bool + Send + Sync>;
/// `(ctx) -> locations` — `get_registered_nav_menus()`.
pub type RegisteredNavMenusFn = Arc<dyn Fn(&Ctx) -> IndexMap<String, String> + Send + Sync>;

/// The shared `$_wp_registered_nav_menus` registry (rf-widgets' nav-menu.php port, wired by
/// the integrator so that themes, the REST API, the Customizer and the menus share one).
/// Every `None` falls back to this module's request state.
#[derive(Default, Clone)]
pub struct NavMenusSlot {
    pub register_nav_menus: Option<RegisterNavMenusFn>,
    pub unregister_nav_menu: Option<UnregisterNavMenuFn>,
    pub get_registered_nav_menus: Option<RegisteredNavMenusFn>,
}

fn nav_menus_slot(ctx: &Ctx) -> Option<&NavMenusSlot> {
    ctx.reg::<NavMenusSlot>()
}

/// `register_nav_menus( $locations )` (also declares `menus` theme support in PHP).
pub fn register_nav_menus(ctx: &Ctx, locations: &[(&str, &str)]) {
    if let Some(f) = nav_menus_slot(ctx).and_then(|s| s.register_nav_menus.clone()) {
        return f(ctx, locations);
    }
    let st = ctx.st::<RegisteredNavMenus>();
    let mut st = st.borrow_mut();
    for (k, v) in locations {
        st.0.insert((*k).to_string(), (*v).to_string());
    }
}

/// `unregister_nav_menu( $location )`.
pub fn unregister_nav_menu(ctx: &Ctx, location: &str) -> bool {
    if let Some(f) = nav_menus_slot(ctx).and_then(|s| s.unregister_nav_menu.clone()) {
        return f(ctx, location);
    }
    ctx.st::<RegisteredNavMenus>().borrow_mut().0.shift_remove(location).is_some()
}

/// `get_registered_nav_menus()`.
pub fn get_registered_nav_menus(ctx: &Ctx) -> IndexMap<String, String> {
    if let Some(f) = nav_menus_slot(ctx).and_then(|s| s.get_registered_nav_menus.clone()) {
        return f(ctx);
    }
    ctx.st::<RegisteredNavMenus>().borrow().0.clone()
}

/// `get_nav_menu_locations()`.
pub fn get_nav_menu_locations(ctx: &Ctx) -> Map<String, Value> {
    match rf_theme::mods::get_theme_mod(ctx, "nav_menu_locations", Value::Bool(false)) {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    }
}

/// Menu ID assigned to a location value (PHP `(int)`).
pub fn loc_id(v: &Value) -> u64 {
    rf_rest::util::int(v).max(0) as u64
}

/// `wp_get_nav_menu_object( $menu )` for an ID, slug or name, through the
/// `wp_get_nav_menu_object` filter.
pub fn wp_get_nav_menu_object(ctx: &Ctx, menu: &Value) -> RfResult<Option<Term>> {
    let mut menu_obj = None;
    if truthy(menu) {
        let id = rf_rest::util::int(menu);
        if id > 0 {
            menu_obj = rf_models::terms::get_term(ctx, id as u64, "nav_menu")?;
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "slug", menu, "nav_menu")?;
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "name", menu, "nav_menu")?;
        }
    }
    if !has_filter(ctx, "wp_get_nav_menu_object") {
        return Ok(menu_obj);
    }
    let v = match &menu_obj {
        Some(t) => serde_json::to_value(t).unwrap_or(Value::Bool(false)),
        None => Value::Bool(false),
    };
    let v = apply_filters(ctx, "wp_get_nav_menu_object", v, std::slice::from_ref(menu));
    Ok(if v.is_object() { serde_json::from_value(v).ok() } else { None })
}

/// `wp_get_nav_menu_items( $menu, array( 'post_status' => $post_status ) )` (`ARRAY_A`
/// output: sorted by and renumbered in `menu_order`; invalid items removed outside
/// wp-admin), then the `wp_get_nav_menu_items` filter. Filter callbacks receive the items
/// as [`NavMenuItem::to_value`]; returned objects are matched back to the items by `ID`
/// (unknown IDs are dropped: the REST controllers only read existing posts).
pub fn wp_get_nav_menu_items(ctx: &Ctx, menu: &Value, post_status: &str) -> RfResult<Option<Vec<NavMenuItem>>> {
    let Some(menu) = wp_get_nav_menu_object(ctx, menu)? else { return Ok(None) };
    if rf_models::taxonomies::get_taxonomy(ctx, "nav_menu").is_none() {
        return Ok(None);
    }
    let args = json!({
        "order": "ASC",
        "orderby": "menu_order",
        "post_type": "nav_menu_item",
        "post_status": post_status,
        "output": "ARRAY_A",
        "output_key": "menu_order",
        "nopaging": true,
        "update_menu_item_cache": true,
        "tax_query": [{"taxonomy": "nav_menu", "field": "term_taxonomy_id", "terms": menu.term_taxonomy_id}],
    });
    let posts = if menu.count > 0 {
        rf_query::query::get_posts(ctx, &args)
    } else {
        Vec::new()
    };
    let mut items = Vec::with_capacity(posts.len());
    for p in &posts {
        let item = wp_setup_nav_menu_item(ctx, p)?;
        if ctx.is_admin() || !item.invalid {
            items.push(item);
        }
    }
    // wp_list_sort() by menu_order (stable), then renumber 1..n.
    items.sort_by_key(|i| i.post.menu_order);
    for (n, item) in items.iter_mut().enumerate() {
        item.post.menu_order = n as i64 + 1;
    }
    if has_filter(ctx, "wp_get_nav_menu_items") {
        let values = Value::Array(items.iter().map(NavMenuItem::to_value).collect());
        let menu_value = serde_json::to_value(&menu).unwrap_or(Value::Null);
        let filtered = apply_filters(ctx, "wp_get_nav_menu_items", values, &[menu_value, args]);
        let by_id: std::collections::HashMap<u64, NavMenuItem> = items.into_iter().map(|i| (i.post.id, i)).collect();
        items = rf_rest::util::to_map(&filtered)
            .values()
            .filter_map(|v| by_id.get(&rf_rest::util::absint(v.get("ID")?)).cloned().map(|i| i.with_value(v)))
            .collect();
    }
    Ok(Some(items))
}

/// A `nav_menu_item` post decorated by `wp_setup_nav_menu_item()`.
#[derive(Clone, Debug, Default)]
pub struct NavMenuItem {
    pub post: Post,
    pub db_id: u64,
    pub menu_item_parent: String,
    pub object_id: String,
    pub object: String,
    pub type_: String,
    pub type_label: String,
    /// A string, or `false` (`get_post_type_archive_link()` of a type without archive).
    pub url: Value,
    pub title: String,
    pub target: String,
    pub attr_title: String,
    pub description: String,
    pub classes: Vec<Value>,
    pub xfn: String,
    pub invalid: bool,
}

impl NavMenuItem {
    /// The decorated `WP_Post` object as PHP sees it (post fields plus the menu item
    /// properties), for the `pre_wp_setup_nav_menu_item` / `wp_setup_nav_menu_item` filters.
    pub fn to_value(&self) -> Value {
        let mut v = self.post.to_value();
        if let Value::Object(o) = &mut v {
            o.insert("db_id".into(), json!(self.db_id));
            o.insert("menu_item_parent".into(), json!(self.menu_item_parent));
            o.insert("object_id".into(), json!(self.object_id));
            o.insert("object".into(), json!(self.object));
            o.insert("type".into(), json!(self.type_));
            o.insert("type_label".into(), json!(self.type_label));
            if self.invalid {
                o.insert("_invalid".into(), json!(true));
            }
            o.insert("url".into(), self.url.clone());
            o.insert("title".into(), json!(self.title));
            o.insert("target".into(), json!(self.target));
            o.insert("attr_title".into(), json!(self.attr_title));
            o.insert("description".into(), json!(self.description));
            o.insert("classes".into(), Value::Array(self.classes.clone()));
            o.insert("xfn".into(), json!(self.xfn));
        }
        v
    }

    /// Read back a (filtered) object built by [`NavMenuItem::to_value`]; properties missing
    /// from `v` keep the values of `self`.
    pub fn with_value(mut self, v: &Value) -> NavMenuItem {
        let Some(o) = v.as_object() else { return self };
        let s = |k: &str, cur: &mut String| {
            if let Some(x) = o.get(k) {
                *cur = to_php_string(x);
            }
        };
        s("menu_item_parent", &mut self.menu_item_parent);
        s("object_id", &mut self.object_id);
        s("object", &mut self.object);
        s("type", &mut self.type_);
        s("type_label", &mut self.type_label);
        s("title", &mut self.title);
        s("target", &mut self.target);
        s("attr_title", &mut self.attr_title);
        s("description", &mut self.description);
        s("xfn", &mut self.xfn);
        s("post_title", &mut self.post.post_title);
        s("post_content", &mut self.post.post_content);
        s("post_excerpt", &mut self.post.post_excerpt);
        s("post_status", &mut self.post.post_status);
        if let Some(x) = o.get("db_id") {
            self.db_id = rf_rest::util::absint(x);
        }
        if let Some(x) = o.get("menu_order") {
            self.post.menu_order = rf_rest::util::int(x);
        }
        if let Some(x) = o.get("url") {
            self.url = x.clone();
        }
        if let Some(x) = o.get("classes") {
            self.classes = match x {
                Value::Array(a) => a.clone(),
                Value::Object(m) => m.values().cloned().collect(),
                other => vec![other.clone()],
            };
        }
        self.invalid = o.get("_invalid").is_some_and(truthy);
        self
    }
}

fn meta(ctx: &Ctx, id: u64, key: &str) -> RfResult<String> {
    rf_models::meta::get_post_meta_str(ctx, id, key)
}

fn no_title(ctx: &Ctx, id: &str) -> String {
    crate::base::t(ctx, "#%d (no title)").replace("%d", &rf_rest::util::int(&json!(id)).to_string())
}

/// `wp_setup_nav_menu_item( $menu_item )` for a `nav_menu_item` post (`get_post_states()`
/// is admin-only and not loaded during REST requests, as in PHP).
pub fn wp_setup_nav_menu_item(ctx: &Ctx, post: &Post) -> RfResult<NavMenuItem> {
    if has_filter(ctx, "pre_wp_setup_nav_menu_item") {
        let pre = apply_filters(ctx, "pre_wp_setup_nav_menu_item", Value::Null, &[post.to_value()]);
        if !pre.is_null() {
            let base = NavMenuItem { post: post.clone(), db_id: post.id, url: json!(""), ..Default::default() };
            return Ok(base.with_value(&pre));
        }
    }
    let m = setup_nav_menu_item_fields(ctx, post)?;
    if !has_filter(ctx, "wp_setup_nav_menu_item") {
        return Ok(m);
    }
    let v = apply_filters(ctx, "wp_setup_nav_menu_item", m.to_value(), &[]);
    Ok(m.with_value(&v))
}

/// The `nav_menu_item` branch of `wp_setup_nav_menu_item()`.
fn setup_nav_menu_item_fields(ctx: &Ctx, post: &Post) -> RfResult<NavMenuItem> {
    let id = post.id;
    let mut m = NavMenuItem {
        post: post.clone(),
        db_id: id,
        menu_item_parent: meta(ctx, id, "_menu_item_menu_item_parent")?,
        object_id: meta(ctx, id, "_menu_item_object_id")?,
        object: meta(ctx, id, "_menu_item_object")?,
        type_: meta(ctx, id, "_menu_item_type")?,
        url: json!(""),
        ..Default::default()
    };
    let object_id = rf_rest::util::int(&json!(m.object_id)).max(0) as u64;
    match m.type_.as_str() {
        "post_type" => {
            match rf_models::post_types::get_post_type_object(ctx, &m.object) {
                Some(o) => m.type_label = o.labels.get("singular_name").cloned().unwrap_or_default(),
                None => {
                    m.type_label = m.object.clone();
                    m.invalid = true;
                }
            }
            let original = if object_id > 0 { rf_models::posts::get_post(ctx, object_id)? } else { None };
            if original.as_ref().is_some_and(|p| p.post_status == "trash") {
                m.invalid = true;
            }
            let original_title = match &original {
                Some(o) => {
                    m.url = json!(rf_models::posts::get_permalink(ctx, o)?);
                    to_php_string(&apply_filters(ctx, "the_title", json!(o.post_title), &[json!(o.id)]))
                }
                None => {
                    m.invalid = true;
                    String::new()
                }
            };
            let original_title = if original_title.is_empty() { no_title(ctx, &m.object_id) } else { original_title };
            m.title = if post.post_title.is_empty() { original_title } else { post.post_title.clone() };
        }
        "post_type_archive" => {
            match rf_models::post_types::get_post_type_object(ctx, &m.object) {
                Some(o) => {
                    m.title = if post.post_title.is_empty() { o.labels.get("archives").cloned().unwrap_or_default() } else { post.post_title.clone() };
                }
                None => m.invalid = true,
            }
            m.type_label = crate::base::t(ctx, "Post Type Archive");
            m.url = rf_rewrite::links::get_post_type_archive_link(ctx, &m.object).map_or(Value::Bool(false), Value::String);
        }
        "taxonomy" => {
            match rf_models::taxonomies::get_taxonomy(ctx, &m.object) {
                Some(o) => m.type_label = o.labels.get("singular_name").cloned().unwrap_or_default(),
                None => {
                    m.type_label = m.object.clone();
                    m.invalid = true;
                }
            }
            let original = if object_id > 0 { rf_models::terms::get_term(ctx, object_id, &m.object)? } else { None };
            let original_title = match &original {
                Some(t) => {
                    m.url = json!(rf_rest::bridges::get_term_link(ctx, t));
                    t.name.clone()
                }
                None => {
                    m.invalid = true;
                    String::new()
                }
            };
            let original_title = if original_title.is_empty() { no_title(ctx, &m.object_id) } else { original_title };
            m.title = if post.post_title.is_empty() { original_title } else { post.post_title.clone() };
        }
        _ => {
            m.type_label = crate::base::t(ctx, "Custom Link");
            m.title = post.post_title.clone();
            m.url = json!(meta(ctx, id, "_menu_item_url")?);
        }
    }
    m.target = meta(ctx, id, "_menu_item_target")?;
    m.attr_title = to_php_string(&apply_filters(ctx, "nav_menu_attr_title", json!(post.post_excerpt), &[]));
    let desc = rf_formatting::text::wp_trim_words(ctx, &post.post_content, 200, None);
    m.description = to_php_string(&apply_filters(ctx, "nav_menu_description", json!(desc), &[]));
    m.classes = match rf_models::meta::get_post_meta(ctx, id, "_menu_item_classes", true)? {
        Value::Array(a) => a,
        Value::Object(o) => o.into_iter().map(|(_, v)| v).collect(),
        Value::Null => vec![],
        Value::String(s) if s.is_empty() => vec![json!("")],
        other => vec![other],
    };
    m.xfn = meta(ctx, id, "_menu_item_xfn")?;
    Ok(m)
}

/// `is_nav_menu_item( $menu_item_id )`.
pub fn is_nav_menu_item(ctx: &Ctx, id: u64) -> RfResult<bool> {
    Ok(rf_models::posts::get_post(ctx, id)?.is_some_and(|p| p.post_type == "nav_menu_item"))
}

fn menu_exists_error(ctx: &Ctx, name: &str) -> WpError {
    let msg = crate::base::t(ctx, "The menu name %s conflicts with another menu name. Please try another.")
        .replace("%s", &format!("<strong>{}</strong>", rf_formatting::escape::esc_html(ctx, name)));
    WpError::new("menu_exists", msg)
}

/// `wp_update_nav_menu_object( $menu_id, $menu_data )`.
pub fn wp_update_nav_menu_object(ctx: &Ctx, menu_id: u64, data: &Map<String, Value>) -> RfResult<Result<u64, WpError>> {
    let menu = if menu_id > 0 { wp_get_nav_menu_object(ctx, &json!(menu_id))? } else { None };
    let name = data.get("menu-name").map(to_php_string).unwrap_or_default();
    let args = json!({
        "description": data.get("description").map(to_php_string).unwrap_or_default(),
        "name": name,
        "parent": data.get("parent").map(rf_rest::util::int).unwrap_or(0),
        "slug": null,
    });
    if let Some(existing) = rf_models::terms::get_term_by(ctx, "name", &json!(name), "nav_menu")?
        && existing.term_id != menu_id
    {
        return Ok(Err(menu_exists_error(ctx, &name)));
    }
    let Some(menu) = menu else {
        let r = rf_models::terms::wp_insert_term(ctx, &name, "nav_menu", &args)?;
        return Ok(match r {
            Ok((term_id, _)) => {
                do_action(ctx, "wp_create_nav_menu", &[json!(term_id), Value::Object(data.clone())]);
                Ok(term_id)
            }
            Err(e) => Err(e),
        });
    };
    let r = rf_models::terms::wp_update_term(ctx, menu.term_id, "nav_menu", &args)?;
    Ok(match r {
        Ok((term_id, _)) => {
            do_action(ctx, "wp_update_nav_menu", &[json!(term_id), Value::Object(data.clone())]);
            Ok(term_id)
        }
        Err(e) => Err(e),
    })
}

/// `wp_delete_nav_menu( $menu )`.
pub fn wp_delete_nav_menu(ctx: &Ctx, menu: &Term) -> RfResult<bool> {
    if let Ok(items) = rf_models::terms::get_objects_in_term(ctx, &[menu.term_id as i64], &["nav_menu"], "ASC")? {
        for item in items {
            rf_models::posts::delete::wp_delete_post(ctx, item, false)?;
        }
    }
    let result = rf_models::terms::wp_delete_term(ctx, menu.term_id, "nav_menu", &json!({}))?;
    let mut locations = get_nav_menu_locations(ctx);
    for v in locations.values_mut() {
        if loc_id(v) == menu.term_id && v.is_number() {
            *v = json!(0);
        }
    }
    rf_theme::mods::set_theme_mod(ctx, "nav_menu_locations", Value::Object(locations))?;
    let ok = matches!(result, Ok(true));
    if ok {
        do_action(ctx, "wp_delete_nav_menu", &[json!(menu.term_id)]);
    }
    Ok(ok)
}

/// `wp_update_nav_menu_item( $menu_id, $menu_item_db_id, $menu_item_data, $fire_after_hooks )`.
pub fn wp_update_nav_menu_item(
    ctx: &Ctx,
    menu_id: u64,
    menu_item_db_id: u64,
    data: &Map<String, Value>,
    fire_after_hooks: bool,
) -> RfResult<Result<u64, WpError>> {
    if menu_item_db_id > 0 && !is_nav_menu_item(ctx, menu_item_db_id)? {
        return Ok(Err(WpError::new("update_nav_menu_item_failed", crate::base::t(ctx, "The given object ID is not that of a menu item."))));
    }
    let menu = if menu_id > 0 { wp_get_nav_menu_object(ctx, &json!(menu_id))? } else { None };
    if menu.is_none() && menu_id != 0 {
        return Ok(Err(WpError::new("invalid_menu_id", crate::base::t(ctx, "Invalid menu ID."))));
    }
    let mut args: Map<String, Value> = Map::new();
    for (k, v) in [
        ("menu-item-db-id", json!(menu_item_db_id)),
        ("menu-item-object-id", json!(0)),
        ("menu-item-object", json!("")),
        ("menu-item-parent-id", json!(0)),
        ("menu-item-position", json!(0)),
        ("menu-item-type", json!("custom")),
        ("menu-item-title", json!("")),
        ("menu-item-url", json!("")),
        ("menu-item-description", json!("")),
        ("menu-item-attr-title", json!("")),
        ("menu-item-target", json!("")),
        ("menu-item-classes", json!("")),
        ("menu-item-xfn", json!("")),
        ("menu-item-status", json!("")),
        ("menu-item-post-date", json!("")),
        ("menu-item-post-date-gmt", json!("")),
    ] {
        args.insert(k.into(), v);
    }
    for (k, v) in data {
        args.insert(k.clone(), v.clone());
    }
    let s = |args: &Map<String, Value>, k: &str| args.get(k).map(to_php_string).unwrap_or_default();
    let i = |args: &Map<String, Value>, k: &str| args.get(k).map(rf_rest::util::int).unwrap_or(0);
    if menu_id == 0 {
        args.insert("menu-item-position".into(), json!(1));
    } else if i(&args, "menu-item-position") == 0 {
        let mut items = wp_get_nav_menu_items(ctx, &json!(menu_id), "publish,draft")?.unwrap_or_default();
        let position = match items.pop() {
            Some(last) => 1 + last.post.menu_order,
            None => items.len() as i64,
        };
        args.insert("menu-item-position".into(), json!(position));
    }
    let mut original_parent: u64 = if menu_item_db_id > 0 {
        rf_models::posts::get_post(ctx, menu_item_db_id)?.map(|p| p.post_parent).unwrap_or(0)
    } else {
        0
    };
    let ty = s(&args, "menu-item-type");
    if ty == "custom" {
        let u = s(&args, "menu-item-url").trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']).to_string();
        args.insert("menu-item-url".into(), json!(u));
    } else {
        args.insert("menu-item-url".into(), json!(""));
        let mut original_title = String::new();
        let oid = i(&args, "menu-item-object-id").max(0) as u64;
        if ty == "taxonomy" {
            if let Some(t) = rf_models::terms::get_term(ctx, oid, &s(&args, "menu-item-object"))? {
                original_parent = t.parent;
                original_title = t.name;
            }
        } else if ty == "post_type" {
            if let Some(p) = rf_models::posts::get_post(ctx, oid)? {
                original_parent = p.post_parent;
                original_title = p.post_title;
            }
        } else if ty == "post_type_archive"
            && let Some(o) = rf_models::post_types::get_post_type_object(ctx, &s(&args, "menu-item-object"))
        {
            original_title = o.labels.get("archives").cloned().unwrap_or_default();
        }
        if rf_formatting::escape::wp_unslash(&s(&args, "menu-item-title")) == original_title {
            args.insert("menu-item-title".into(), json!(""));
        }
        if s(&args, "menu-item-title").is_empty() && s(&args, "menu-item-description").is_empty() {
            args.insert("menu-item-description".into(), json!(" "));
        }
    }
    let mut post = Map::new();
    post.insert("menu_order".into(), args["menu-item-position"].clone());
    post.insert("ping_status".into(), json!(0));
    post.insert("post_content".into(), args["menu-item-description"].clone());
    post.insert("post_excerpt".into(), args["menu-item-attr-title"].clone());
    post.insert("post_parent".into(), json!(original_parent));
    post.insert("post_title".into(), args["menu-item-title"].clone());
    post.insert("post_type".into(), json!("nav_menu_item"));
    if let Some(date) = rf_models::posts::insert::wp_resolve_post_date(ctx, &s(&args, "menu-item-post-date"), &s(&args, "menu-item-post-date-gmt")) {
        post.insert("post_date".into(), json!(date));
    }
    let update = menu_item_db_id != 0;
    let mut db_id = menu_item_db_id;
    if !update {
        post.insert("ID".into(), json!(0));
        post.insert("post_status".into(), json!(if s(&args, "menu-item-status") == "publish" { "publish" } else { "draft" }));
        match rf_models::posts::insert::wp_insert_post(ctx, &Value::Object(post.clone()), fire_after_hooks)? {
            Ok(id) if id > 0 => db_id = id,
            Ok(_) => return Ok(Ok(0)),
            Err(e) => return Ok(Err(e)),
        }
        do_action(ctx, "wp_add_nav_menu_item", &[json!(menu_id), json!(db_id), Value::Object(args.clone())]);
    }
    if let Some(menu) = &menu {
        let in_term = update
            && matches!(rf_models::terms::is_object_in_term(ctx, db_id, "nav_menu", &[json!(menu.term_id)])?, Ok(true));
        if !in_term
            && let Err(e) = rf_models::terms::wp_set_object_terms(ctx, db_id, &[json!(menu.term_id)], "nav_menu", false)?
        {
            return Ok(Err(e));
        }
    }
    if ty == "custom" {
        args.insert("menu-item-object-id".into(), json!(db_id));
        args.insert("menu-item-object".into(), json!("custom"));
    }
    if i(&args, "menu-item-parent-id") == db_id as i64 {
        args.insert("menu-item-parent-id".into(), json!(0));
    }
    let key = |v: String| json!(rf_formatting::sanitize::sanitize_key(ctx, &v));
    let upd = |k: &str, v: Value| rf_models::meta::update_post_meta(ctx, db_id, k, v, &Value::Null);
    upd("_menu_item_type", key(s(&args, "menu-item-type")))?;
    upd("_menu_item_menu_item_parent", json!(i(&args, "menu-item-parent-id").to_string()))?;
    upd("_menu_item_object_id", json!(i(&args, "menu-item-object-id").to_string()))?;
    upd("_menu_item_object", key(s(&args, "menu-item-object")))?;
    upd("_menu_item_target", key(s(&args, "menu-item-target")))?;
    let classes: Vec<Value> = s(&args, "menu-item-classes")
        .split(' ')
        .map(|c| json!(rf_formatting::sanitize::sanitize_html_class(ctx, c, "")))
        .collect();
    let xfn: Vec<String> = s(&args, "menu-item-xfn")
        .split(' ')
        .map(|c| rf_formatting::sanitize::sanitize_html_class(ctx, c, ""))
        .collect();
    upd("_menu_item_classes", Value::Array(classes))?;
    upd("_menu_item_xfn", json!(xfn.join(" ")))?;
    upd("_menu_item_url", json!(rf_formatting::escape::sanitize_url(ctx, &s(&args, "menu-item-url"), None)))?;
    if menu_id == 0 {
        upd("_menu_item_orphaned", json!(ctx.time().to_string()))?;
    } else if truthy(&rf_models::meta::get_post_meta(ctx, db_id, "_menu_item_orphaned", false)?) {
        rf_models::meta::delete_post_meta(ctx, db_id, "_menu_item_orphaned", &Value::Null)?;
    }
    if update {
        post.insert("ID".into(), json!(db_id));
        post.insert("post_status".into(), json!(if s(&args, "menu-item-status") == "draft" { "draft" } else { "publish" }));
        if let Err(e) = rf_models::posts::insert::wp_update_post(ctx, &Value::Object(post), true)? {
            return Ok(Err(e));
        }
    }
    do_action(ctx, "wp_update_nav_menu_item", &[json!(menu_id), json!(db_id), Value::Object(args)]);
    Ok(Ok(db_id))
}

/// Whether `rest_menu_read_access` grants read-only access.
pub fn rest_menu_read_access(ctx: &Ctx, request: &rf_rest::request::RestRequest) -> bool {
    has_filter(ctx, "rest_menu_read_access")
        && truthy(&apply_filters(ctx, "rest_menu_read_access", json!(false), &[request.summary_value(), Value::Null]))
}
