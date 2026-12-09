//! wp-includes/nav-menu-template.php (`wp_nav_menu()`, `_wp_menu_item_classes_by_context()`,
//! `walk_nav_menu_tree()`, the default nav-menu filters) and class-walker-nav-menu.php
//! (`Walker_Nav_Menu`).
//!
//! PHP passes walker objects / callables in the `walker` and `fallback_cb` arguments; here
//! they are names registered at boot in [`NavMenuCallbacks`] ([`register_nav_menu_walker`],
//! [`register_nav_menu_fallback`]). `wp_page_menu` is built in.

use crate::state;
use crate::util::{esc_attr, esc_url, get, get_s, not_empty, s, sprintf, to_map, values};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_query::walker::{Walker, WalkerFactory, walk};
use std::collections::HashMap;
use std::sync::Arc;

/// A `fallback_cb` callable: receives `(array) $args`, returns what `wp_nav_menu()` returns.
pub type NavMenuFallbackFn = Arc<dyn Fn(&Ctx, &Value) -> Value + Send + Sync>;

/// Named custom nav-menu walkers and fallbacks.
#[derive(Default, Clone)]
pub struct NavMenuCallbacks {
    pub walkers: HashMap<String, WalkerFactory<Value>>,
    pub fallbacks: HashMap<String, NavMenuFallbackFn>,
}

/// Register a named walker for `wp_nav_menu( array( 'walker' => $name ) )`.
pub fn register_nav_menu_walker(b: &mut AppBuilder, name: &str, f: WalkerFactory<Value>) {
    b.registry::<NavMenuCallbacks>().walkers.insert(name.to_string(), f);
}

/// Register a named `fallback_cb`.
pub fn register_nav_menu_fallback(b: &mut AppBuilder, name: &str, f: NavMenuFallbackFn) {
    b.registry::<NavMenuCallbacks>().fallbacks.insert(name.to_string(), f);
}

fn spacing(args: &Map<String, Value>) -> (&'static str, &'static str) {
    if args.get("item_spacing").map(s).as_deref() == Some("discard") { ("", "") } else { ("\t", "\n") }
}

/// The PHP args object as passed to filters (without the walker's `has_children`, which
/// PHP only sets on array arguments).
fn args_value(args: &Map<String, Value>) -> Value {
    let mut m = args.clone();
    m.shift_remove("has_children");
    Value::Object(m)
}

/// `Walker_Nav_Menu`.
pub struct WalkerNavMenu {
    privacy_policy_url: String,
}

impl WalkerNavMenu {
    /// `new Walker_Nav_Menu()`.
    pub fn new(ctx: &Ctx) -> WalkerNavMenu {
        WalkerNavMenu { privacy_policy_url: rf_rewrite::links::get_privacy_policy_url(ctx) }
    }

    /// `Walker_Nav_Menu::build_atts( $atts )`.
    pub fn build_atts(ctx: &Ctx, atts: &Value) -> String {
        let mut out = String::new();
        for (attr, value) in to_map(atts) {
            let scalar = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_));
            if value != Value::Bool(false) && value != json!("") && scalar {
                let v = if attr == "href" { esc_url(ctx, &s(&value)) } else { esc_attr(ctx, &s(&value)) };
                out.push_str(&format!(" {attr}=\"{v}\""));
            }
        }
        out
    }
}

impl Walker for WalkerNavMenu {
    type Elem = Value;

    fn id(&self, e: &Value) -> u64 {
        value_intval(get(e, "db_id")).max(0) as u64
    }

    fn parent(&self, e: &Value) -> u64 {
        value_intval(get(e, "menu_item_parent")).max(0) as u64
    }

    fn start_lvl(&mut self, ctx: &Ctx, out: &mut String, depth: i64, args: &Map<String, Value>, _extra: &[Value]) {
        let (t, n) = spacing(args);
        let indent = t.repeat(depth.max(0) as usize);
        let av = args_value(args);
        let classes = apply_filters(ctx, "nav_menu_submenu_css_class", json!(["sub-menu"]), &[av.clone(), json!(depth)]);
        let class_names = values(&classes).iter().map(s).collect::<Vec<_>>().join(" ");
        let atts = apply_filters(ctx, "nav_menu_submenu_attributes", json!({"class": class_names}), &[av, json!(depth)]);
        out.push_str(&format!("{n}{indent}<ul{}>{n}", Self::build_atts(ctx, &atts)));
    }

    fn end_lvl(&mut self, _ctx: &Ctx, out: &mut String, depth: i64, args: &Map<String, Value>, _extra: &[Value]) {
        let (t, n) = spacing(args);
        out.push_str(&format!("{}</ul>{n}", t.repeat(depth.max(0) as usize)));
    }

    fn start_el(&mut self, ctx: &Ctx, out: &mut String, item: &Value, depth: i64, args: &Map<String, Value>, _extra: &[Value]) {
        let (t, _) = spacing(args);
        let indent = if depth != 0 { t.repeat(depth.max(0) as usize) } else { String::new() };
        let mut classes: Vec<Value> = if not_empty(item, "classes") { values(get(item, "classes")) } else { vec![] };
        classes.push(json!(format!("menu-item-{}", get_s(item, "ID"))));
        let av = apply_filters(ctx, "nav_menu_item_args", args_value(args), &[item.clone(), json!(depth)]);
        let classes: Vec<Value> = classes.into_iter().filter(truthy).collect();
        let class_v = apply_filters(ctx, "nav_menu_css_class", Value::Array(classes), &[item.clone(), av.clone(), json!(depth)]);
        let class_names = values(&class_v).iter().map(s).collect::<Vec<_>>().join(" ");
        let id = apply_filters(ctx, "nav_menu_item_id", json!(format!("menu-item-{}", get_s(item, "ID"))), &[item.clone(), av.clone(), json!(depth)]);
        let li = json!({"id": if truthy(&id) { id.clone() } else { json!("") }, "class": class_names});
        let li = apply_filters(ctx, "nav_menu_item_attributes", li, &[item.clone(), av.clone(), json!(depth)]);
        out.push_str(&format!("{indent}<li{}>", Self::build_atts(ctx, &li)));
        let title = apply_filters(ctx, "the_title", get(item, "title").clone(), &[get(item, "ID").clone()]);
        let the_title_filtered = s(&title);
        let title = s(&apply_filters(ctx, "nav_menu_item_title", title, &[item.clone(), av.clone(), json!(depth)]));
        let mut atts = Map::new();
        atts.insert("target".into(), if not_empty(item, "target") { get(item, "target").clone() } else { json!("") });
        atts.insert("rel".into(), if not_empty(item, "xfn") { get(item, "xfn").clone() } else { json!("") });
        if not_empty(item, "url") {
            let url = get_s(item, "url");
            if self.privacy_policy_url == url {
                let rel = s(&atts["rel"]);
                atts.insert("rel".into(), json!(if rel.is_empty() || rel == "0" { "privacy-policy".to_string() } else { format!("{rel} privacy-policy") }));
            }
            atts.insert("href".into(), get(item, "url").clone());
        } else {
            atts.insert("href".into(), json!(""));
        }
        atts.insert("aria-current".into(), json!(if truthy(get(item, "current")) { "page" } else { "" }));
        let norm = |v: &str| crate::util::trim(&v.to_lowercase()).to_string();
        let attr_title = get_s(item, "attr_title");
        if not_empty(item, "attr_title") && norm(&attr_title) != norm(&get_s(item, "title")) && norm(&attr_title) != norm(&the_title_filtered) && norm(&attr_title) != norm(&title) {
            atts.insert("title".into(), get(item, "attr_title").clone());
        } else {
            atts.insert("title".into(), json!(""));
        }
        let atts = apply_filters(ctx, "nav_menu_link_attributes", Value::Object(atts), &[item.clone(), av.clone(), json!(depth)]);
        let a = |k: &str| get_s(&av, k);
        let item_output = format!("{}<a{}>{}{}{}</a>{}", a("before"), Self::build_atts(ctx, &atts), a("link_before"), title, a("link_after"), a("after"));
        out.push_str(&s(&apply_filters(ctx, "walker_nav_menu_start_el", json!(item_output), &[item.clone(), json!(depth), av])));
    }

    fn end_el(&mut self, _ctx: &Ctx, out: &mut String, _e: &Value, _depth: i64, args: &Map<String, Value>, _extra: &[Value]) {
        let (_, n) = spacing(args);
        out.push_str(&format!("</li>{n}"));
    }
}

/// `walk_nav_menu_tree( $items, $depth, $args )`.
pub fn walk_nav_menu_tree(ctx: &Ctx, items: &[Value], depth: i64, args: &Map<String, Value>) -> String {
    let mut a = args.clone();
    let custom = match args.get("walker") {
        Some(Value::String(name)) if !name.is_empty() => ctx.reg::<NavMenuCallbacks>().and_then(|r| r.walkers.get(name).cloned()),
        _ => None,
    };
    match custom {
        Some(f) => {
            let mut w = f();
            walk(&mut *w, ctx, items, depth, &mut a, &[])
        }
        None => walk(&mut WalkerNavMenu::new(ctx), ctx, items, depth, &mut a, &[]),
    }
}

/// `_wp_menu_item_classes_by_context( &$menu_items )`.
pub fn _wp_menu_item_classes_by_context(ctx: &Ctx, menu_items: &mut [Value]) {
    use rf_query::conditionals as c;
    let queried_object = c::get_queried_object(ctx);
    let queried_object_id = c::get_queried_object_id(ctx);
    let mut active_object = String::new();
    let mut active_ancestor_item_ids: Vec<i64> = vec![];
    let mut active_parent_item_ids: Vec<i64> = vec![];
    let mut active_parent_object_ids: Vec<i64> = vec![];
    let mut possible_taxonomy_ancestors: indexmap::IndexMap<String, Vec<i64>> = indexmap::IndexMap::new();
    let mut possible_object_parents: Vec<i64> = vec![];
    let home_page_id = value_intval(&rf_core::options::get_option(ctx, "page_for_posts"));
    let is_singular = c::is_singular(ctx, &Value::Null);
    let (q_post, q_term) = match &queried_object {
        Some(rf_query::query::QueriedObject::Post(p)) => (Some(p.clone()), None),
        Some(rf_query::query::QueriedObject::Term(t)) => (None, Some(t.clone())),
        _ => (None, None),
    };
    let walk_up = |desc: i64, term_to_ancestor: &mut HashMap<i64, i64>, out: &mut Vec<i64>| {
        let mut desc = desc;
        loop {
            out.push(desc);
            match term_to_ancestor.remove(&desc) {
                Some(a) => desc = a,
                None => desc = 0,
            }
            if desc == 0 {
                break;
            }
        }
    };
    let hierarchy_map = |tax: &str| -> HashMap<i64, i64> {
        let mut m = HashMap::new();
        if let Ok(h) = rf_models::terms::_get_term_hierarchy(ctx, tax) {
            for (ancestor, descs) in h {
                for d in descs {
                    m.insert(d as i64, ancestor as i64);
                }
            }
        }
        m
    };
    if let Some(p) = q_post.as_ref().filter(|p| is_singular && !p.post_type.is_empty() && !rf_models::post_types::is_post_type_hierarchical(ctx, &p.post_type)) {
        for taxonomy in rf_models::taxonomies::get_object_taxonomies(ctx, &[p.post_type.as_str()]) {
            if !rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) {
                continue;
            }
            let mut t2a = hierarchy_map(&taxonomy);
            let terms = match rf_models::terms::wp_get_object_terms(ctx, &[queried_object_id.max(0) as u64], &[taxonomy.as_str()], &json!({"fields": "ids"})) {
                Ok(Ok(rf_models::terms::query::TermsResult::Ids(ids))) => Some(ids),
                _ => None,
            };
            if let Some(terms) = terms {
                possible_object_parents.extend(terms.iter().map(|t| *t as i64));
                let list = possible_taxonomy_ancestors.entry(taxonomy.clone()).or_default();
                for desc in terms {
                    walk_up(desc as i64, &mut t2a, list);
                }
            }
        }
    } else if let Some(t) = q_term.as_ref().filter(|t| !t.taxonomy.is_empty() && rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &t.taxonomy)) {
        let mut t2a = hierarchy_map(&t.taxonomy);
        let list = possible_taxonomy_ancestors.entry(t.taxonomy.clone()).or_default();
        walk_up(t.term_id as i64, &mut t2a, list);
    }
    possible_object_parents.retain(|x| *x != 0);
    let front_page_url = rf_core::links::home_url(ctx, "");
    let front_page_id = value_intval(&rf_core::options::get_option(ctx, "page_on_front"));
    let privacy_policy_page_id = value_intval(&rf_core::options::get_option(ctx, "wp_page_for_privacy_policy"));
    let ancestors_of = |db_id: i64, list: &mut Vec<i64>| {
        let mut ancestor_id = db_id;
        loop {
            ancestor_id = if ancestor_id > 0 { value_intval(&rf_models::meta::get_post_meta(ctx, ancestor_id as u64, "_menu_item_menu_item_parent", true).unwrap_or(Value::Null)) } else { 0 };
            if ancestor_id == 0 || list.contains(&ancestor_id) {
                break;
            }
            list.push(ancestor_id);
        }
    };
    let is_home = c::is_home(ctx);
    let is_tax_view = c::is_category(ctx, &Value::Null) || c::is_tag(ctx, &Value::Null) || c::is_tax(ctx, &Value::Null, &Value::Null);
    for item in menu_items.iter_mut() {
        let Value::Object(m) = item else {
            continue;
        };
        m.insert("current".into(), json!(false));
        let gs = |m: &Map<String, Value>, k: &str| m.get(k).map(s).unwrap_or_default();
        let gi = |m: &Map<String, Value>, k: &str| m.get(k).map(value_intval).unwrap_or(0);
        let mut classes: Vec<Value> = m.get("classes").map(values).unwrap_or_default();
        let ty = gs(m, "type");
        let object = gs(m, "object");
        let object_id = gi(m, "object_id");
        classes.push(json!("menu-item"));
        classes.push(json!(format!("menu-item-type-{ty}")));
        classes.push(json!(format!("menu-item-object-{object}")));
        if ty == "post_type" && front_page_id == object_id {
            classes.push(json!("menu-item-home"));
        }
        if ty == "post_type" && privacy_policy_page_id == object_id {
            classes.push(json!("menu-item-privacy-policy"));
        }
        let q_tax = q_term.as_ref().map(|t| t.taxonomy.clone()).unwrap_or_default();
        if is_singular && ty == "taxonomy" && possible_object_parents.contains(&object_id) {
            active_parent_object_ids.push(object_id);
            active_parent_item_ids.push(gi(m, "db_id"));
            active_object = q_post.as_ref().map(|p| p.post_type.clone()).unwrap_or_default();
        } else if object_id == queried_object_id
            && ((home_page_id != 0 && ty == "post_type" && is_home && home_page_id == object_id) || (ty == "post_type" && is_singular) || (ty == "taxonomy" && is_tax_view && q_tax == object))
        {
            classes.push(json!("current-menu-item"));
            m.insert("current".into(), json!(true));
            ancestors_of(gi(m, "db_id"), &mut active_ancestor_item_ids);
            if ty == "post_type" && object == "page" {
                classes.push(json!("page_item"));
                classes.push(json!(format!("page-item-{}", gs(m, "object_id"))));
                classes.push(json!("current_page_item"));
            }
            active_parent_item_ids.push(gi(m, "menu_item_parent"));
            active_parent_object_ids.push(gi(m, "post_parent"));
            active_object = object.clone();
        } else if ty == "post_type_archive" && c::is_post_type_archive(ctx, &json!([object])) {
            classes.push(json!("current-menu-item"));
            m.insert("current".into(), json!(true));
            ancestors_of(gi(m, "db_id"), &mut active_ancestor_item_ids);
            active_parent_item_ids.push(gi(m, "menu_item_parent"));
        } else if object == "custom" && !ctx.req.host.is_empty() {
            let request_uri = ctx.request_uri();
            let mut root_relative_current = rf_core::util::untrailingslashit(&request_uri);
            if crate::slots::is_customize_preview(ctx) {
                root_relative_current = root_relative_current.split('?').find(|x| !x.is_empty()).unwrap_or("").to_string();
            }
            let host = ctx.req.host.clone();
            let current_url = rf_core::links::set_url_scheme(ctx, &format!("http://{host}{root_relative_current}"), None);
            let url = gs(m, "url");
            let raw_item_url = match url.find('#') {
                Some(p) if p > 0 => url[..p].to_string(),
                _ => url.clone(),
            };
            let item_url = rf_core::links::set_url_scheme(ctx, &rf_core::util::untrailingslashit(&raw_item_url), None);
            let indexless = rf_core::util::untrailingslashit(current_url.strip_suffix("index.php").unwrap_or(&current_url));
            let dec = |v: &str| rf_core::util::urldecode(v);
            let matches = [current_url.clone(), dec(&current_url), indexless.clone(), dec(&indexless), root_relative_current.clone(), dec(&root_relative_current)];
            let home = rf_core::links::home_url(ctx, "");
            if !raw_item_url.is_empty() && raw_item_url != "0" && matches.contains(&item_url) {
                classes.push(json!("current-menu-item"));
                m.insert("current".into(), json!(true));
                ancestors_of(gi(m, "db_id"), &mut active_ancestor_item_ids);
                if home == rf_core::util::untrailingslashit(&current_url) || home == rf_core::util::untrailingslashit(&indexless) {
                    classes.push(json!("current_page_item"));
                }
                active_parent_item_ids.push(gi(m, "menu_item_parent"));
                active_parent_object_ids.push(gi(m, "post_parent"));
                active_object = object.clone();
            } else if item_url == front_page_url && c::is_front_page(ctx) {
                classes.push(json!("current-menu-item"));
            }
            if rf_core::util::untrailingslashit(&item_url) == home {
                classes.push(json!("menu-item-home"));
            }
        }
        if home_page_id != 0 && ty == "post_type" && !c::is_page(ctx, &Value::Null) && home_page_id == object_id {
            classes.push(json!("current_page_parent"));
        }
        m.insert("classes".into(), array_unique(classes));
    }
    let uniq = |v: &mut Vec<i64>| {
        let mut seen = vec![];
        v.retain(|x| *x != 0 && !seen.contains(x) && {
            seen.push(*x);
            true
        });
    };
    uniq(&mut active_ancestor_item_ids);
    uniq(&mut active_parent_item_ids);
    uniq(&mut active_parent_object_ids);
    let q_ancestors: Vec<i64> = q_post.as_ref().map(|p| rf_models::posts::query::get_post_ancestors(ctx, p.id).unwrap_or_default().into_iter().map(|x| x as i64).collect()).unwrap_or_default();
    for item in menu_items.iter_mut() {
        let Value::Object(m) = item else {
            continue;
        };
        let gs = |m: &Map<String, Value>, k: &str| m.get(k).map(s).unwrap_or_default();
        let gi = |m: &Map<String, Value>, k: &str| m.get(k).map(value_intval).unwrap_or(0);
        let mut classes: Vec<Value> = m.get("classes").map(values).unwrap_or_default();
        m.insert("current_item_ancestor".into(), json!(false));
        m.insert("current_item_parent".into(), json!(false));
        let ty = gs(m, "type");
        let object = gs(m, "object");
        let object_id = gi(m, "object_id");
        let is_type_set = m.get("type").is_some_and(|v| !v.is_null());
        let post_cond = ty == "post_type"
            && q_post.as_ref().is_some_and(|p| !p.post_type.is_empty() && rf_models::post_types::is_post_type_hierarchical(ctx, &p.post_type) && q_ancestors.contains(&object_id) && object_id != p.id as i64);
        let tax_cond = ty == "taxonomy" && possible_taxonomy_ancestors.get(&object).is_some_and(|l| l.contains(&object_id)) && q_term.as_ref().is_none_or(|t| object_id != t.term_id as i64);
        if is_type_set && (post_cond || tax_cond) {
            match (&q_term, &q_post) {
                (Some(t), _) if !t.taxonomy.is_empty() => classes.push(json!(format!("current-{}-ancestor", t.taxonomy))),
                (_, Some(p)) => classes.push(json!(format!("current-{}-ancestor", p.post_type))),
                _ => classes.push(json!("current--ancestor")),
            }
        }
        let db_id = gi(m, "db_id");
        if active_ancestor_item_ids.contains(&db_id) {
            classes.push(json!("current-menu-ancestor"));
            m.insert("current_item_ancestor".into(), json!(true));
        }
        if active_parent_item_ids.contains(&db_id) {
            classes.push(json!("current-menu-parent"));
            m.insert("current_item_parent".into(), json!(true));
        }
        if active_parent_object_ids.contains(&object_id) {
            classes.push(json!(format!("current-{active_object}-parent")));
        }
        if ty == "post_type" && object == "page" {
            if classes.contains(&json!("current-menu-parent")) {
                classes.push(json!("current_page_parent"));
            }
            if classes.contains(&json!("current-menu-ancestor")) {
                classes.push(json!("current_page_ancestor"));
            }
        }
        m.insert("classes".into(), array_unique(classes));
    }
}

/// `array_unique( $classes )` (keeps the first key of each value: a list stays a list only
/// when nothing was removed, like PHP).
fn array_unique(classes: Vec<Value>) -> Value {
    let mut seen: Vec<String> = vec![];
    let mut pairs = vec![];
    for (i, c) in classes.into_iter().enumerate() {
        let k = s(&c);
        if !seen.contains(&k) {
            seen.push(k);
            pairs.push((i.to_string(), c));
        }
    }
    crate::util::from_pairs(pairs)
}

/// `wp_nav_menu( $args )`. Returns what PHP returns: `Value::Null` after echoing (`echo`
/// truthy), `false` when there is nothing to show, otherwise the markup (`echo` false), or
/// whatever a `fallback_cb` / `pre_wp_nav_menu` returns.
pub fn wp_nav_menu(ctx: &Ctx, args: &Value) -> Value {
    wp_nav_menu_inner(ctx, args).unwrap_or(Value::Bool(false))
}

fn wp_nav_menu_inner(ctx: &Ctx, args: &Value) -> Option<Value> {
    let defaults = json!({
        "menu": "", "container": "div", "container_class": "", "container_id": "", "container_aria_label": "",
        "menu_class": "menu", "menu_id": "", "echo": true, "fallback_cb": "wp_page_menu", "before": "", "after": "",
        "link_before": "", "link_after": "", "items_wrap": "<ul id=\"%1$s\" class=\"%2$s\">%3$s</ul>",
        "item_spacing": "preserve", "depth": 0, "walker": "", "theme_location": "",
    });
    let mut a = crate::util::parse_args(args, &defaults);
    if !matches!(a.get("item_spacing").map(s).as_deref(), Some("preserve") | Some("discard")) {
        a.insert("item_spacing".into(), json!("preserve"));
    }
    let mut a = to_map(&apply_filters(ctx, "wp_nav_menu_args", Value::Object(a), &[]));
    let echo = a.get("echo").is_some_and(truthy);
    let pre = apply_filters(ctx, "pre_wp_nav_menu", Value::Null, &[Value::Object(a.clone())]);
    if !pre.is_null() {
        if echo {
            ctx.echo(&s(&pre));
            return Some(Value::Null);
        }
        return Some(pre);
    }
    let g = |a: &Map<String, Value>, k: &str| a.get(k).cloned().unwrap_or(Value::Null);
    let mut menu = crate::nav_menu::wp_get_nav_menu_object(ctx, &g(&a, "menu"));
    let locations = crate::nav_menu::get_nav_menu_locations(ctx);
    let theme_location = s(&g(&a, "theme_location"));
    if menu.is_none() && !theme_location.is_empty() && theme_location != "0" && !locations.is_empty()
        && let Some(loc) = locations.get(&theme_location)
    {
        menu = crate::nav_menu::wp_get_nav_menu_object(ctx, loc);
    }
    // `$menu_items` (`None` = `false`, as wp_get_nav_menu_items() returns) and whether
    // it was assigned at all (`isset()`: `false` counts as set).
    let mut menu_items: Option<Vec<Value>> = None;
    let mut items_set = false;
    if menu.is_none() && (theme_location.is_empty() || theme_location == "0") {
        for m in crate::nav_menu::wp_get_nav_menus(ctx, &json!({})) {
            let items = crate::nav_menu::wp_get_nav_menu_items(ctx, &json!(m.term_id), &json!({"update_post_term_cache": false}));
            let non_empty = items.as_ref().is_some_and(|i| !i.is_empty());
            menu_items = items;
            items_set = true;
            if non_empty {
                menu = Some(m);
                break;
            }
        }
    }
    if !a.get("menu").is_some_and(truthy) {
        a.insert("menu".into(), menu.as_ref().map(crate::nav_menu::term_value).unwrap_or(Value::Bool(false)));
    }
    if let Some(m) = &menu
        && !items_set
    {
        menu_items = crate::nav_menu::wp_get_nav_menu_items(ctx, &json!(m.term_id), &json!({"update_post_term_cache": false}));
        items_set = true;
    }
    let items_empty = menu_items.as_ref().is_none_or(|i| i.is_empty());
    if menu.is_none() || (items_set && items_empty && (theme_location.is_empty() || theme_location == "0")) {
        let cb = g(&a, "fallback_cb");
        if truthy(&cb) {
            let name = s(&cb);
            if name == "wp_page_menu" {
                let html = rf_query::post_template::wp_page_menu(ctx, &Value::Object(a.clone()));
                return Some(if echo { Value::Null } else { json!(html) });
            }
            if let Some(f) = ctx.reg::<NavMenuCallbacks>().and_then(|r| r.fallbacks.get(&name).cloned()) {
                return Some(f(ctx, &Value::Object(a.clone())));
            }
        }
    }
    let menu = menu?;
    let mut nav_menu = String::new();
    let mut show_container = false;
    let container = g(&a, "container");
    if truthy(&container) {
        let allowed = apply_filters(ctx, "wp_nav_menu_container_allowedtags", json!(["div", "nav"]), &[]);
        if let Value::String(cn) = &container
            && values(&allowed).iter().any(|t| t == &json!(cn))
        {
            show_container = true;
            let class = if truthy(&g(&a, "container_class")) { format!(" class=\"{}\"", esc_attr(ctx, &s(&g(&a, "container_class")))) } else { format!(" class=\"menu-{}-container\"", menu.slug) };
            let id = if truthy(&g(&a, "container_id")) { format!(" id=\"{}\"", esc_attr(ctx, &s(&g(&a, "container_id")))) } else { String::new() };
            let aria = if cn == "nav" && truthy(&g(&a, "container_aria_label")) { format!(" aria-label=\"{}\"", esc_attr(ctx, &s(&g(&a, "container_aria_label")))) } else { String::new() };
            nav_menu.push_str(&format!("<{cn}{id}{class}{aria}>"));
        }
    }
    let mut items = menu_items.unwrap_or_default();
    _wp_menu_item_classes_by_context(ctx, &mut items);
    let mut sorted: indexmap::IndexMap<String, Value> = indexmap::IndexMap::new();
    let mut with_children: Vec<String> = vec![];
    for mut item in items {
        if s(get(&item, "ID")) == s(get(&item, "menu_item_parent")) {
            item["menu_item_parent"] = json!(0);
        }
        let parent = get(&item, "menu_item_parent").clone();
        sorted.insert(s(get(&item, "menu_order")), item);
        if truthy(&parent) {
            with_children.push(s(&parent));
        }
    }
    if !with_children.is_empty() {
        for item in sorted.values_mut() {
            if with_children.contains(&s(get(item, "ID"))) {
                let mut c = values(get(item, "classes"));
                c.push(json!("menu-item-has-children"));
                item["classes"] = Value::Array(c);
            }
        }
    }
    let sorted_v = apply_filters(ctx, "wp_nav_menu_objects", crate::util::from_pairs(sorted.into_iter().collect()), &[Value::Object(a.clone())]);
    let depth = value_intval(&g(&a, "depth"));
    let mut items_html = walk_nav_menu_tree(ctx, &values(&sorted_v), depth, &a);
    let wrap_id = if truthy(&g(&a, "menu_id")) {
        s(&g(&a, "menu_id"))
    } else {
        let mut wrap_id = format!("menu-{}", menu.slug);
        let used = state::with(ctx, |st| st.menu_id_slugs.clone());
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-(\d+)$").unwrap());
        while used.contains(&wrap_id) {
            if let Some(cap) = RE.captures(&wrap_id) {
                let n: u64 = cap[1].parse().unwrap_or(0) + 1;
                wrap_id = RE.replace(&wrap_id, format!("-{n}").as_str()).into_owned();
            } else {
                wrap_id = format!("{wrap_id}-1");
            }
        }
        wrap_id
    };
    state::with_mut(ctx, |st| st.menu_id_slugs.push(wrap_id.clone()));
    let wrap_class = if truthy(&g(&a, "menu_class")) { s(&g(&a, "menu_class")) } else { String::new() };
    items_html = s(&apply_filters(ctx, "wp_nav_menu_items", json!(items_html), &[Value::Object(a.clone())]));
    items_html = s(&apply_filters(ctx, &format!("wp_nav_menu_{}_items", menu.slug), json!(items_html), &[Value::Object(a.clone())]));
    if items_html.is_empty() || items_html == "0" {
        return None;
    }
    nav_menu.push_str(&sprintf(&s(&g(&a, "items_wrap")), &[&esc_attr(ctx, &wrap_id), &esc_attr(ctx, &wrap_class), &items_html]));
    if show_container {
        nav_menu.push_str(&format!("</{}>", s(&container)));
    }
    let nav_menu = s(&apply_filters(ctx, "wp_nav_menu", json!(nav_menu), &[Value::Object(a.clone())]));
    if echo {
        ctx.echo(&nav_menu);
        return Some(Value::Null);
    }
    Some(json!(nav_menu))
}

/// `_nav_menu_item_id_use_once( $id, $item )` (filter on `nav_menu_item_id`).
pub fn _nav_menu_item_id_use_once(ctx: &Ctx, id: Value, item: &Value) -> Value {
    let item_id = s(get(item, "ID"));
    let used = state::with_mut(ctx, |st| {
        if st.nav_menu_used_ids.contains(&item_id) {
            true
        } else {
            st.nav_menu_used_ids.push(item_id.clone());
            false
        }
    });
    if used { json!("") } else { id }
}

/// `wp_nav_menu_remove_menu_item_has_children_class( $classes, $menu_item, $args, $depth )`.
pub fn wp_nav_menu_remove_menu_item_has_children_class(classes: Value, args: Option<&Value>, depth: Option<&Value>) -> Value {
    let (Some(args), Some(depth)) = (args, depth) else {
        return classes;
    };
    if args == &Value::Bool(false) || depth == &Value::Bool(false) {
        return classes;
    }
    let max_depth = if get(args, "depth").is_null() { 0 } else { value_intval(get(args, "depth")) };
    let depth = value_intval(depth) + 1;
    if max_depth == 0 {
        return classes;
    }
    if max_depth == -1 || depth >= max_depth {
        let pairs: Vec<(String, Value)> = crate::util::pairs(&classes).into_iter().filter(|(_, v)| s(v) != "menu-item-has-children").collect();
        return crate::util::from_pairs(pairs);
    }
    classes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_children_class_removed_at_max_depth() {
        let classes = json!(["menu-item", "menu-item-has-children", "x"]);
        let args = json!({"depth": 1});
        let out = wp_nav_menu_remove_menu_item_has_children_class(classes.clone(), Some(&args), Some(&json!(0)));
        assert_eq!(crate::util::values(&out), vec![json!("menu-item"), json!("x")]);
        let deep = json!({"depth": 3});
        assert_eq!(wp_nav_menu_remove_menu_item_has_children_class(classes.clone(), Some(&deep), Some(&json!(0))), classes);
        assert_eq!(wp_nav_menu_remove_menu_item_has_children_class(classes.clone(), None, None), classes);
    }

    #[test]
    fn array_unique_keeps_first_keys() {
        let v = array_unique(vec![json!("a"), json!("b"), json!("a"), json!("c")]);
        assert_eq!(crate::util::pairs(&v).into_iter().map(|(k, _)| k).collect::<Vec<_>>(), ["0", "1", "3"]);
    }
}
