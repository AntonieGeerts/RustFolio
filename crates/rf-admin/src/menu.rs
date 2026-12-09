//! The admin menu: the admin-menu part of `wp-admin/includes/plugin.php`
//! (`add_menu_page()`, `add_submenu_page()`, `add_options_page()` …, `remove_menu_page()`,
//! `menu_page_url()`, `get_admin_page_parent()`, `get_admin_page_title()`,
//! `get_plugin_page_hook()`, `get_plugin_page_hookname()`, `user_can_access_admin_page()`),
//! the default menu of `wp-admin/menu.php`, the processing of `wp-admin/includes/menu.php`
//! (`_admin_menu` / `admin_menu` actions, privilege pruning, `custom_menu_order` /
//! `menu_order`, separators, `add_menu_classes()`), and `wp-admin/menu-header.php`
//! (`_wp_menu_output()`).

use crate::state::{Menu, MenuItem, SubList, admin_state, read_state, with_state};
use crate::util::*;
use crate::ActionCallback;
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action, has_filter};
use rf_core::{Ctx, RfResult, Value, json};

// ---------------------------------------------------------------------------------------
// plugin.php: registration API.
// ---------------------------------------------------------------------------------------

/// `plugin_basename( $file )`.
pub fn plugin_basename(ctx: &Ctx, file: &str) -> String {
    let file = file.replace('\\', "/");
    let plugin_dir = ctx.cfg().plugins_dir().to_string_lossy().replace('\\', "/");
    let mu_dir = ctx.cfg().content_dir().join("mu-plugins").to_string_lossy().replace('\\', "/");
    let mut f = file.as_str();
    for d in [plugin_dir.as_str(), mu_dir.as_str()] {
        let p = format!("{d}/");
        if let Some(rest) = f.strip_prefix(p.as_str()) {
            f = rest;
            break;
        }
    }
    f.trim_matches('/').to_string()
}

fn register_callback(ctx: &Ctx, hookname: &str, callback: Option<ActionCallback>) {
    if let Some(cb) = callback {
        rf_core::hooks::add_action(ctx, hookname, &format!("menu_page::{hookname}"), 10, move |ctx, _| cb(ctx));
    }
}

/// `add_menu_page( $page_title, $menu_title, $capability, $menu_slug, $callback, $icon_url,
/// $position )`. Returns the page's hook suffix.
#[allow(clippy::too_many_arguments)]
pub fn add_menu_page(
    ctx: &Ctx,
    page_title: &str,
    menu_title: &str,
    capability: &str,
    menu_slug: &str,
    callback: Option<ActionCallback>,
    icon_url: &str,
    position: Option<f64>,
) -> String {
    let menu_slug = plugin_basename(ctx, menu_slug);
    let hook = sanitize_title(ctx, menu_title);
    with_state(ctx, |s| {
        s.admin_page_hooks.insert(menu_slug.clone(), hook);
    });
    let hookname = get_plugin_page_hookname(ctx, &menu_slug, "");
    if !hookname.is_empty() && can(ctx, capability) {
        register_callback(ctx, &hookname, callback);
    }
    let (icon_url, icon_class) = if icon_url.is_empty() {
        ("dashicons-admin-generic".to_string(), "menu-icon-generic ")
    } else {
        (rf_core::links::set_url_scheme(ctx, icon_url, None), "")
    };
    let new_menu = MenuItem::new(&[
        menu_title,
        capability,
        &menu_slug,
        page_title,
        &format!("menu-top {icon_class}{hookname}"),
        &hookname,
        &icon_url,
    ]);
    with_state(ctx, |s| {
        match position {
            None => {
                s.menu.push(new_menu);
            }
            Some(p) => {
                let key = rf_core::php::float_to_string(p);
                if s.menu.contains_key(&key) {
                    let h = md5(&format!("{menu_slug}{menu_title}"));
                    let avoider = hex_to_int(&h[h.len() - 4..]) as f64 * 0.00001;
                    let key = rf_core::php::float_to_string(p + avoider);
                    s.menu.set(&key, new_menu);
                } else {
                    s.menu.set(&key, new_menu);
                }
            }
        }
        s.registered_pages.insert(hookname.clone());
        s.parent_pages.insert(menu_slug.clone(), None);
    });
    hookname
}

/// `add_submenu_page( $parent_slug, $page_title, $menu_title, $capability, $menu_slug,
/// $callback, $position )`. Returns the hook suffix or `None` (`false`) when the user lacks
/// the capability.
#[allow(clippy::too_many_arguments)]
pub fn add_submenu_page(
    ctx: &Ctx,
    parent_slug: &str,
    page_title: &str,
    menu_title: &str,
    capability: &str,
    menu_slug: &str,
    callback: Option<ActionCallback>,
    position: Option<i64>,
) -> Option<String> {
    let menu_slug = plugin_basename(ctx, menu_slug);
    let mut parent_slug = plugin_basename(ctx, parent_slug);
    if let Some(p) = read_state(ctx, |s| s.real_parent_file.get(&parent_slug).cloned()) {
        parent_slug = p;
    }
    if !can(ctx, capability) {
        with_state(ctx, |s| {
            s.submenu_nopriv.entry(parent_slug.clone()).or_default().insert(menu_slug.clone());
        });
        return None;
    }
    // If the parent doesn't already have a submenu, add a link to the parent as the
    // first item of the submenu.
    let needs_parent_item = read_state(ctx, |s| !s.submenu.contains_key(&parent_slug) && menu_slug != parent_slug);
    if needs_parent_item {
        let parents: Vec<MenuItem> = read_state(ctx, |s| s.menu.values().filter(|m| m.get(2) == parent_slug).cloned().collect());
        for pm in parents {
            if can(ctx, pm.get(1)) {
                with_state(ctx, |s| {
                    s.submenu.entry(parent_slug.clone()).or_default().push(pm.slice(4));
                });
            }
        }
    }
    let new_sub = MenuItem::new(&[menu_title, capability, &menu_slug, page_title]);
    with_state(ctx, |s| {
        let count = s.submenu.get(&parent_slug).map(SubList::len);
        match (position, count) {
            (None, _) | (_, None) => {
                s.submenu.entry(parent_slug.clone()).or_default().push(new_sub);
            }
            (Some(p), Some(c)) if p >= c as i64 => {
                s.submenu.entry(parent_slug.clone()).or_default().push(new_sub);
            }
            (Some(p), Some(_)) => {
                let list = s.submenu.entry(parent_slug.clone()).or_default();
                let p = p.max(0) as usize;
                let mut items: Vec<MenuItem> = list.values().cloned().collect();
                if p == 0 {
                    items.insert(0, new_sub);
                } else {
                    // array_slice( preserve keys ) + array_merge(): integer keys are renumbered.
                    items.insert(p.min(items.len()), new_sub);
                }
                list.replace_reindexed(items);
            }
        }
        if let Some(l) = s.submenu.get_mut(&parent_slug) {
            l.ksort();
        }
    });
    let hookname = get_plugin_page_hookname(ctx, &menu_slug, &parent_slug);
    if !hookname.is_empty() {
        register_callback(ctx, &hookname, callback);
    }
    let tools_hook = if parent_slug == "tools.php" { Some(get_plugin_page_hookname(ctx, &menu_slug, "edit.php")) } else { None };
    with_state(ctx, |s| {
        s.registered_pages.insert(hookname.clone());
        if let Some(h) = tools_hook {
            s.registered_pages.insert(h);
        }
        s.parent_pages.insert(menu_slug.clone(), Some(parent_slug.clone()));
    });
    Some(hookname)
}

macro_rules! sub_page_fn {
    ($(#[$doc:meta])* $name:ident, $parent:expr) => {
        $(#[$doc])*
        pub fn $name(
            ctx: &Ctx,
            page_title: &str,
            menu_title: &str,
            capability: &str,
            menu_slug: &str,
            callback: Option<ActionCallback>,
            position: Option<i64>,
        ) -> Option<String> {
            add_submenu_page(ctx, $parent, page_title, menu_title, capability, menu_slug, callback, position)
        }
    };
}

sub_page_fn!(/// `add_management_page()` (Tools).
    add_management_page, "tools.php");
sub_page_fn!(/// `add_options_page()` (Settings).
    add_options_page, "options-general.php");
sub_page_fn!(/// `add_theme_page()` (Appearance).
    add_theme_page, "themes.php");
sub_page_fn!(/// `add_plugins_page()` (Plugins).
    add_plugins_page, "plugins.php");
sub_page_fn!(/// `add_dashboard_page()` (Dashboard).
    add_dashboard_page, "index.php");
sub_page_fn!(/// `add_posts_page()` (Posts).
    add_posts_page, "edit.php");
sub_page_fn!(/// `add_media_page()` (Media).
    add_media_page, "upload.php");
sub_page_fn!(/// `add_links_page()` (Links).
    add_links_page, "link-manager.php");
sub_page_fn!(/// `add_pages_page()` (Pages).
    add_pages_page, "edit.php?post_type=page");
sub_page_fn!(/// `add_comments_page()` (Comments).
    add_comments_page, "edit-comments.php");

/// `add_users_page()` (Users or Profile).
pub fn add_users_page(
    ctx: &Ctx,
    page_title: &str,
    menu_title: &str,
    capability: &str,
    menu_slug: &str,
    callback: Option<ActionCallback>,
    position: Option<i64>,
) -> Option<String> {
    let parent = if can(ctx, "edit_users") { "users.php" } else { "profile.php" };
    add_submenu_page(ctx, parent, page_title, menu_title, capability, menu_slug, callback, position)
}

/// `remove_menu_page( $menu_slug )`.
pub fn remove_menu_page(ctx: &Ctx, menu_slug: &str) -> Option<MenuItem> {
    with_state(ctx, |s| {
        let key = s.menu.iter().find(|(_, it)| it.get(2) == menu_slug).map(|(k, _)| k.clone())?;
        s.menu.remove(&key)
    })
}

/// `remove_submenu_page( $menu_slug, $submenu_slug )`.
pub fn remove_submenu_page(ctx: &Ctx, menu_slug: &str, submenu_slug: &str) -> Option<MenuItem> {
    with_state(ctx, |s| {
        let list = s.submenu.get_mut(menu_slug)?;
        let key = list.items.iter().find(|(_, it)| it.get(2) == submenu_slug).map(|(k, _)| *k)?;
        list.remove(key)
    })
}

/// `menu_page_url( $menu_slug, false )`.
pub fn menu_page_url(ctx: &Ctx, menu_slug: &str) -> String {
    let url = read_state(ctx, |s| match s.parent_pages.get(menu_slug) {
        Some(parent) => {
            let parent = parent.clone().unwrap_or_default();
            if !parent.is_empty() && !s.parent_pages.contains_key(&parent) {
                Some((true, parent))
            } else {
                Some((false, String::new()))
            }
        }
        None => None,
    });
    let url = match url {
        Some((true, parent)) => admin_url(ctx, &rf_core::util::add_query_arg(&[("page", Some(menu_slug))], &parent)),
        Some((false, _)) => admin_url(ctx, &format!("admin.php?page={menu_slug}")),
        None => String::new(),
    };
    esc_url(ctx, &url)
}

/// `get_admin_page_parent( $parent_page )`; with an empty argument it also sets the
/// `$parent_file` global.
pub fn get_admin_page_parent(ctx: &Ctx, parent_page: &str) -> String {
    let st = admin_state(ctx);
    if !parent_page.is_empty() && parent_page != "admin.php" {
        return st.borrow().real_parent_file.get(parent_page).cloned().unwrap_or_else(|| parent_page.to_string());
    }
    let pagenow = crate::state::pagenow(ctx);
    let typenow = crate::state::typenow(ctx);
    let mut s = st.borrow_mut();
    let plugin_page = s.plugin_page.clone();
    if pagenow == "admin.php"
        && let Some(pp) = &plugin_page
        && (s.menu.values().any(|m| m.get(2) == pp) || s.menu_nopriv.contains(pp)) {
            s.parent_file = Some(pp.clone());
            return s.real_parent_file.get(pp).cloned().unwrap_or_else(|| pp.clone());
        }
    if let Some(pp) = &plugin_page
        && s.submenu_nopriv.get(&pagenow).is_some_and(|m| m.contains(pp))
    {
        s.parent_file = Some(pagenow.clone());
        return s.real_parent_file.get(&pagenow).cloned().unwrap_or_else(|| pagenow.clone());
    }
    let keys: Vec<String> = s.submenu.keys().cloned().collect();
    for key in keys {
        let mut parent_page = key.clone();
        let items: Vec<MenuItem> = s.submenu.get(&key).map(|l| l.values().cloned().collect()).unwrap_or_default();
        for sub in items {
            if let Some(real) = s.real_parent_file.get(&parent_page) {
                parent_page = real.clone();
            }
            let pf_has_q = s.parent_file.as_deref().is_some_and(|p| !p.is_empty() && p.contains('?'));
            if !typenow.is_empty() && format!("{pagenow}?post_type={typenow}") == sub.get(2) {
                s.parent_file = Some(parent_page.clone());
                return parent_page;
            } else if typenow.is_empty() && pagenow == sub.get(2) && !pf_has_q {
                s.parent_file = Some(parent_page.clone());
                return parent_page;
            } else if plugin_page.as_deref() == Some(sub.get(2)) {
                s.parent_file = Some(parent_page.clone());
                return parent_page;
            }
        }
    }
    if s.parent_file.as_deref().is_none_or(str::is_empty) {
        s.parent_file = Some(String::new());
    }
    String::new()
}

/// `get_admin_page_title()`; sets `$title`.
pub fn get_admin_page_title(ctx: &Ctx) -> String {
    if let Some(t) = read_state(ctx, |s| s.title.clone()).filter(|t| !t.is_empty()) {
        return t;
    }
    let pagenow = crate::state::pagenow(ctx);
    let typenow = crate::state::typenow(ctx);
    let plugin_page = crate::state::plugin_page(ctx);
    let hook = get_plugin_page_hook(ctx, plugin_page.as_deref().unwrap_or(""), &pagenow);
    let parent = get_admin_page_parent(ctx, "");
    let parent1 = parent.clone();
    let set = |t: String| -> String {
        with_state(ctx, |s| s.title = Some(t.clone()));
        t
    };
    let (menu, submenu) = read_state(ctx, |s| (s.menu.clone(), s.submenu.clone()));
    if parent.is_empty() {
        for m in menu.values() {
            if m.isset(3) {
                if m.get(2) == pagenow {
                    return set(m.get(3).to_string());
                } else if plugin_page.as_deref() == Some(m.get(2)) && hook.as_deref().unwrap_or("") == m.get(5) {
                    return set(m.get(3).to_string());
                }
            } else {
                return set(m.get(0).to_string());
            }
        }
    } else {
        let page_get = get_isset(ctx, "page");
        for (parent, list) in &submenu {
            for sub in list.values() {
                if let Some(pp) = &plugin_page
                    && pp == sub.get(2)
                    && (pagenow == *parent
                        || pp == parent
                        || Some(pp) == hook.as_ref()
                        || (pagenow == "admin.php" && parent1 != sub.get(2))
                        || (!typenow.is_empty() && format!("{pagenow}?post_type={typenow}") == *parent))
                {
                    return set(sub.get(3).to_string());
                }
                if sub.get(2) != pagenow || page_get {
                    continue;
                }
                if sub.isset(3) {
                    return set(sub.get(3).to_string());
                } else {
                    return set(sub.get(0).to_string());
                }
            }
        }
        if read_state(ctx, |s| s.title.clone()).unwrap_or_default().is_empty() {
            for m in menu.values() {
                if plugin_page.as_deref() == Some(m.get(2)) && pagenow == "admin.php" && parent1 == m.get(2) {
                    return set(m.get(3).to_string());
                }
            }
        }
    }
    read_state(ctx, |s| s.title.clone()).unwrap_or_default()
}

/// `get_plugin_page_hook( $plugin_page, $parent_page )`: the hook name when an action is
/// registered on it.
pub fn get_plugin_page_hook(ctx: &Ctx, plugin_page: &str, parent_page: &str) -> Option<String> {
    let hook = get_plugin_page_hookname(ctx, plugin_page, parent_page);
    if has_filter(ctx, &hook) { Some(hook) } else { None }
}

/// `get_plugin_page_hookname( $plugin_page, $parent_page )`.
pub fn get_plugin_page_hookname(ctx: &Ctx, plugin_page: &str, parent_page: &str) -> String {
    let parent = get_admin_page_parent(ctx, parent_page);
    let page_type = read_state(ctx, |s| {
        let mut page_type = "admin".to_string();
        if parent_page.is_empty() || parent_page == "admin.php" || s.admin_page_hooks.contains_key(plugin_page) {
            if s.admin_page_hooks.contains_key(plugin_page) {
                page_type = "toplevel".into();
            } else if let Some(h) = s.admin_page_hooks.get(&parent) {
                page_type = h.clone();
            }
        } else if let Some(h) = s.admin_page_hooks.get(&parent) {
            page_type = h.clone();
        }
        page_type
    });
    let plugin_name = plugin_page.replace(".php", "");
    format!("{page_type}_page_{plugin_name}")
}

/// `user_can_access_admin_page()`.
pub fn user_can_access_admin_page(ctx: &Ctx) -> bool {
    let parent = get_admin_page_parent(ctx, "");
    let pagenow = crate::state::pagenow(ctx);
    let plugin_page = crate::state::plugin_page(ctx);
    let (menu, submenu, menu_nopriv, submenu_nopriv, registered) =
        read_state(ctx, |s| (s.menu.clone(), s.submenu.clone(), s.menu_nopriv.clone(), s.submenu_nopriv.clone(), s.registered_pages.clone()));
    let sub_np = |p: &str, page: &str| submenu_nopriv.get(p).is_some_and(|m| m.contains(page));
    if plugin_page.is_none() && sub_np(&parent, &pagenow) {
        return false;
    }
    if let Some(pp) = &plugin_page {
        if sub_np(&parent, pp) {
            return false;
        }
        let hookname = get_plugin_page_hookname(ctx, pp, &parent);
        if !registered.contains(&hookname) {
            return false;
        }
    }
    if parent.is_empty() {
        if menu_nopriv.contains(&pagenow) || sub_np(&pagenow, &pagenow) {
            return false;
        }
        if let Some(pp) = &plugin_page
            && (sub_np(&pagenow, pp) || menu_nopriv.contains(pp))
        {
            return false;
        }
        for key in submenu_nopriv.keys() {
            if sub_np(key, &pagenow) {
                return false;
            }
            if let Some(pp) = &plugin_page
                && sub_np(key, pp)
            {
                return false;
            }
        }
        return true;
    }
    if let Some(pp) = &plugin_page
        && *pp == parent
        && menu_nopriv.contains(pp)
    {
        return false;
    }
    if let Some(list) = submenu.get(&parent) {
        for sub in list.values() {
            if plugin_page.as_deref() == Some(sub.get(2)) {
                return can(ctx, sub.get(1));
            } else if sub.get(2) == pagenow {
                return can(ctx, sub.get(1));
            }
        }
    }
    for m in menu.values() {
        if m.get(2) == parent {
            return can(ctx, m.get(1));
        }
    }
    true
}

// ---------------------------------------------------------------------------------------
// Updates data (wp-includes/update.php, wp-admin/includes/update.php).
// ---------------------------------------------------------------------------------------

/// `wp_get_update_data()`: `{counts: {plugins, themes, wordpress, translations, total}, title}`.
pub fn wp_get_update_data(ctx: &Ctx) -> Value {
    let mut plugins_n = 0i64;
    let mut themes_n = 0i64;
    let mut wordpress_n = 0i64;
    let mut translations_n = 0i64;
    let plugins = can(ctx, "update_plugins");
    if plugins {
        let t = rf_core::options::get_site_transient(ctx, "update_plugins");
        if let Some(r) = t.get("response") {
            plugins_n = count_php(r);
        }
    }
    let themes = can(ctx, "update_themes");
    if themes {
        let t = rf_core::options::get_site_transient(ctx, "update_themes");
        if let Some(r) = t.get("response") {
            themes_n = count_php(r);
        }
    }
    let core = can(ctx, "update_core");
    if core
        && let Some(updates) = get_core_updates(ctx, true, false)
        && let Some(first) = updates.first()
    {
        let resp = first.get("response").map(s).unwrap_or_default();
        if resp != "development" && resp != "latest" && can(ctx, "update_core") {
            wordpress_n = 1;
        }
    }
    if (core || plugins || themes) && !wp_get_translation_updates(ctx).is_empty() {
        translations_n = 1;
    }
    let total = plugins_n + themes_n + wordpress_n + translations_n;
    let mut titles = rf_core::Map::new();
    if wordpress_n > 0 {
        titles.insert("wordpress".into(), json!(sprintf(&__(ctx, "%d WordPress Update"), &[&wordpress_n.to_string()])));
    }
    if plugins_n > 0 {
        titles.insert("plugins".into(), json!(sprintf(&_n(ctx, "%d Plugin Update", "%d Plugin Updates", plugins_n), &[&plugins_n.to_string()])));
    }
    if themes_n > 0 {
        titles.insert("themes".into(), json!(sprintf(&_n(ctx, "%d Theme Update", "%d Theme Updates", themes_n), &[&themes_n.to_string()])));
    }
    if translations_n > 0 {
        titles.insert("translations".into(), json!(__(ctx, "Translation Updates")));
    }
    let title = if titles.is_empty() {
        String::new()
    } else {
        esc_attr(ctx, &titles.values().map(s).collect::<Vec<_>>().join(", "))
    };
    let data = json!({
        "counts": {
            "plugins": plugins_n,
            "themes": themes_n,
            "wordpress": wordpress_n,
            "translations": translations_n,
            "total": total,
        },
        "title": title,
    });
    apply_filters(ctx, "wp_get_update_data", data, &[Value::Object(titles)])
}

fn count_php(v: &Value) -> i64 {
    match v {
        Value::Array(a) => a.len() as i64,
        Value::Object(m) => m.len() as i64,
        Value::Null | Value::Bool(false) => 0,
        _ => 1,
    }
}

/// `get_core_updates( array( 'available' => $available, 'dismissed' => $dismissed ) )`.
pub fn get_core_updates(ctx: &Ctx, available: bool, dismissed: bool) -> Option<Vec<Value>> {
    let dismissed_list = rf_core::options::get_site_option(ctx, "dismissed_update_core", Value::Bool(false));
    let from_api = rf_core::options::get_site_transient(ctx, "update_core");
    let updates = match from_api.get("updates") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        _ => return None,
    };
    let mut result = Vec::new();
    for mut u in updates {
        if u.get("response").map(s).as_deref() == Some("autoupdate") {
            continue;
        }
        let key = format!("{}|{}", u.get("current").map(s).unwrap_or_default(), u.get("locale").map(s).unwrap_or_default());
        let is_dismissed = dismissed_list.get(&key).is_some();
        if is_dismissed {
            if dismissed {
                if let Value::Object(m) = &mut u {
                    m.insert("dismissed".into(), json!(true));
                }
                result.push(u);
            }
        } else if available {
            if let Value::Object(m) = &mut u {
                m.insert("dismissed".into(), json!(false));
            }
            result.push(u);
        }
    }
    Some(result)
}

/// `wp_get_translation_updates()`.
pub fn wp_get_translation_updates(ctx: &Ctx) -> Vec<Value> {
    let mut updates = Vec::new();
    for t in ["update_core", "update_plugins", "update_themes"] {
        let v = rf_core::options::get_site_transient(ctx, t);
        match v.get("translations") {
            Some(Value::Array(a)) => updates.extend(a.iter().cloned()),
            Some(Value::Object(m)) => updates.extend(m.values().cloned()),
            _ => {}
        }
    }
    updates
}

// ---------------------------------------------------------------------------------------
// wp-admin/menu.php
// ---------------------------------------------------------------------------------------

/// `get_taxonomies_for_attachments( 'objects' )`.
pub fn get_taxonomies_for_attachments(ctx: &Ctx) -> Vec<std::rc::Rc<rf_models::Taxonomy>> {
    rf_models::taxonomies::wp_taxonomies(ctx)
        .into_values()
        .filter(|t| t.object_type.iter().any(|o| o == "attachment" || o.starts_with("attachment:")))
        .collect()
}

fn mi(parts: &[&str]) -> MenuItem {
    MenuItem::new(parts)
}

/// Build the default admin menu (`wp-admin/menu.php`) and process it
/// (`wp-admin/includes/menu.php`). Returns `Err` (403 `wp_die`) when the user cannot access
/// the current page. Idempotent per request.
pub fn build_admin_menu(ctx: &Ctx) -> RfResult<()> {
    if read_state(ctx, |s| s.menu_built) {
        return Ok(());
    }
    with_state(ctx, |s| s.menu_built = true);
    default_menu(ctx);
    process_menu(ctx)
}

fn default_menu(ctx: &Ctx) {
    let block_theme = rf_themejson::theme_env::wp_is_block_theme(ctx);
    let mut menu = Menu::default();
    let mut submenu: indexmap::IndexMap<String, SubList> = indexmap::IndexMap::new();
    let mut sub = |parent: &str, i: i64, item: MenuItem| {
        submenu.entry(parent.to_string()).or_default().set(i, item);
    };
    menu.set_int(2, mi(&[&__(ctx, "Dashboard"), "read", "index.php", "", "menu-top menu-top-first menu-icon-dashboard", "menu-dashboard", "dashicons-dashboard"]));
    sub("index.php", 0, mi(&[&__(ctx, "Home"), "read", "index.php"]));
    let update_data = wp_get_update_data(ctx);
    let counts = |k: &str| update_data["counts"][k].as_i64().unwrap_or(0);
    let capability = if can(ctx, "update_core") {
        "update_core"
    } else if can(ctx, "update_plugins") {
        "update_plugins"
    } else if can(ctx, "update_themes") {
        "update_themes"
    } else {
        "update_languages"
    };
    let total = counts("total");
    sub(
        "index.php",
        10,
        mi(&[
            &sprintf(
                &__(ctx, "Updates %s"),
                &[&format!(
                    "<span class=\"update-plugins count-{}\"><span class=\"update-count\">{}</span></span>",
                    total,
                    number_format_i18n(ctx, total)
                )],
            ),
            capability,
            "update-core.php",
        ]),
    );
    menu.set_int(4, mi(&["", "read", "separator1", "", "wp-menu-separator"]));
    menu.set_int(10, mi(&[&__(ctx, "Media"), "upload_files", "upload.php", "", "menu-top menu-icon-media", "menu-media", "dashicons-admin-media"]));
    sub("upload.php", 5, mi(&[&_x(ctx, "Library", "media library menu item"), "upload_files", "upload.php"]));
    sub("upload.php", 10, mi(&[&__(ctx, "Add Media File"), "upload_files", "media-new.php"]));
    let mut idx = 15;
    for tax in get_taxonomies_for_attachments(ctx) {
        if !tax.show_ui || !tax.show_in_menu {
            continue;
        }
        sub(
            "upload.php",
            idx,
            mi(&[
                &esc_attr(ctx, tax.labels.get("menu_name").map(String::as_str).unwrap_or("")),
                tax.cap.get("manage_terms").map(String::as_str).unwrap_or("manage_categories"),
                &format!("edit-tags.php?taxonomy={}&amp;post_type=attachment", tax.name),
            ]),
        );
        idx += 1;
    }
    menu.set_int(15, mi(&[&__(ctx, "Links"), "manage_links", "link-manager.php", "", "menu-top menu-icon-links", "menu-links", "dashicons-admin-links"]));
    sub("link-manager.php", 5, mi(&[&_x(ctx, "All Links", "admin menu"), "manage_links", "link-manager.php"]));
    sub("link-manager.php", 10, mi(&[&__(ctx, "Add Link"), "manage_links", "link-add.php"]));
    sub("link-manager.php", 15, mi(&[&__(ctx, "Link Categories"), "manage_categories", "edit-tags.php?taxonomy=link_category"]));

    if can(ctx, "edit_posts") {
        let counts = rf_models::comments::wp_count_comments(ctx, 0).unwrap_or(Value::Null);
        let moderated = counts.get("moderated").map(rf_core::php::value_intval).unwrap_or(0);
        let i18n = number_format_i18n(ctx, moderated);
        let text = sprintf(&_n(ctx, "%s Comment in moderation", "%s Comments in moderation", moderated), &[&i18n]);
        menu.set_int(
            25,
            mi(&[
                &sprintf(
                    &__(ctx, "Comments %s"),
                    &[&format!(
                        "<span class=\"awaiting-mod count-{}\"><span class=\"pending-count\" aria-hidden=\"true\">{}</span><span class=\"comments-in-moderation-text screen-reader-text\">{}</span></span>",
                        moderated.max(0),
                        i18n,
                        text
                    )],
                ),
                "edit_posts",
                "edit-comments.php",
                "",
                "menu-top menu-icon-comments",
                "menu-comments",
                "dashicons-admin-comments",
            ]),
        );
    }
    sub("edit-comments.php", 0, mi(&[&__(ctx, "All Comments"), "edit_posts", "edit-comments.php"]));

    let mut last_object_menu: i64 = 25;
    let custom = rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true, "_builtin": false, "show_in_menu": true}), "and");
    let builtin = ["post", "page"];
    let mut all: Vec<String> = builtin.iter().map(|s| s.to_string()).collect();
    all.extend(custom);
    let taxes = rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({}), "and");
    for post_type in all {
        let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post_type) else { continue };
        if pto.show_in_menu != Value::Bool(true) {
            continue;
        }
        let mut position = match pto.menu_position {
            Some(p) => p,
            None => {
                last_object_menu += 1;
                last_object_menu
            }
        };
        let for_id = sanitize_html_class(ctx, &post_type, "");
        let is_builtin = builtin.contains(&post_type.as_str());
        let menu_icon = match &pto.menu_icon {
            Some(icon) => {
                if icon == "none" || icon == "div" || icon.starts_with("data:image/svg+xml;base64,") || icon.starts_with("dashicons-") {
                    icon.clone()
                } else {
                    esc_url(ctx, icon)
                }
            }
            None if is_builtin => format!("dashicons-admin-{post_type}"),
            None => "dashicons-admin-post".into(),
        };
        let mut menu_class = format!("menu-top menu-icon-{for_id}");
        let (type_file, new_file, tags_file) = if post_type == "post" {
            menu_class.push_str(" open-if-no-js");
            ("edit.php".to_string(), "post-new.php".to_string(), "edit-tags.php?taxonomy=%s".to_string())
        } else {
            (format!("edit.php?post_type={post_type}"), format!("post-new.php?post_type={post_type}"), format!("edit-tags.php?taxonomy=%s&amp;post_type={post_type}"))
        };
        let menu_id = if is_builtin { format!("menu-{for_id}s") } else { format!("menu-posts-{for_id}") };
        let core_positions = [59, 60, 65, 70, 75, 80, 85, 99];
        while menu.contains_key(&position.to_string()) || core_positions.contains(&position) {
            position += 1;
        }
        let cap = |k: &str| pto.cap.get(k).cloned().unwrap_or_default();
        let label = |k: &str| pto.labels.get(k).cloned().unwrap_or_default();
        menu.set_int(position, mi(&[&esc_attr(ctx, &label("menu_name")), &cap("edit_posts"), &type_file, "", &menu_class, &menu_id, &menu_icon]));
        sub(&type_file, 5, mi(&[&label("all_items"), &cap("edit_posts"), &type_file]));
        sub(&type_file, 10, mi(&[&label("add_new_item"), &cap("create_posts"), &new_file]));
        let mut idx = 15;
        for tax in &taxes {
            if !tax.show_ui || !tax.show_in_menu || !tax.object_type.contains(&post_type) {
                continue;
            }
            sub(
                &type_file,
                idx,
                mi(&[
                    &esc_attr(ctx, tax.labels.get("menu_name").map(String::as_str).unwrap_or("")),
                    tax.cap.get("manage_terms").map(String::as_str).unwrap_or(""),
                    &tags_file.replace("%s", &tax.name),
                ]),
            );
            idx += 1;
        }
    }

    menu.set_int(59, mi(&["", "read", "separator2", "", "wp-menu-separator"]));
    let appearance_cap = if can(ctx, "switch_themes") { "switch_themes" } else { "edit_theme_options" };
    menu.set_int(60, mi(&[&__(ctx, "Appearance"), appearance_cap, "themes.php", "", "menu-top menu-icon-appearance", "menu-appearance", "dashicons-admin-appearance"]));
    let mut count = String::new();
    if can(ctx, "update_themes") {
        let n = counts("themes");
        count = format!("<span class=\"update-plugins count-{n}\"><span class=\"theme-count\">{}</span></span>", number_format_i18n(ctx, n));
    }
    sub("themes.php", 5, mi(&[&sprintf(&__(ctx, "Themes %s"), &[&count]), appearance_cap, "themes.php"]));
    if block_theme {
        sub("themes.php", 6, mi(&[&_x(ctx, "Editor", "site editor menu item"), "edit_theme_options", "site-editor.php"]));
    } else {
        let stylebook = rf_themejson::theme_env::current_theme_supports(ctx, "editor-styles") || rf_themejson::theme_env::wp_theme_has_theme_json(ctx);
        if stylebook {
            sub("themes.php", 6, mi(&[&_x(ctx, "Design", "design menu item"), "edit_theme_options", "site-editor.php"]));
        } else {
            sub("themes.php", 6, mi(&[&_x(ctx, "Patterns", "patterns menu item"), "edit_theme_options", "site-editor.php?p=/pattern"]));
        }
    }
    sub("themes.php", 9, mi(&[&__(ctx, "Fonts"), "edit_theme_options", "font-library.php"]));
    let removable = wp_removable_query_args(ctx);
    let removable: Vec<&str> = removable.iter().map(String::as_str).collect();
    let current = rf_core::util::remove_query_arg(&removable, &ctx.request_uri());
    let customize_url = rf_core::util::add_query_arg(&[("return", Some(&rf_core::util::urlencode(&current)))], "customize.php");
    if !block_theme || has_filter(ctx, "customize_register") {
        sub("themes.php", 7, mi(&[&__(ctx, "Customize"), "customize", &esc_url(ctx, &customize_url), "", "hide-if-no-customize"]));
    }
    let supports = |f: &str| rf_themejson::theme_env::current_theme_supports(ctx, f);
    if supports("menus") || supports("widgets") {
        sub("themes.php", 10, mi(&[&__(ctx, "Menus"), "edit_theme_options", "nav-menus.php"]));
    }
    if supports("custom-header") && can(ctx, "customize") {
        let u = rf_core::util::add_query_arg_values(&[("autofocus", Some(json!({"control": "header_image"})))], &customize_url);
        sub("themes.php", 15, mi(&[&_x(ctx, "Header", "custom image header"), appearance_cap, &esc_url(ctx, &u), "", "hide-if-no-customize"]));
    }
    if supports("custom-background") && can(ctx, "customize") {
        let u = rf_core::util::add_query_arg_values(&[("autofocus", Some(json!({"control": "background_image"})))], &customize_url);
        sub("themes.php", 20, mi(&[&_x(ctx, "Background", "custom background"), appearance_cap, &esc_url(ctx, &u), "", "hide-if-no-customize"]));
    }
    rf_core::hooks::add_action(ctx, "admin_menu", "_add_themes_utility_last", 101, |ctx, _| {
        let parent = if rf_themejson::theme_env::wp_is_block_theme(ctx) { "tools.php" } else { "themes.php" };
        let t = __(ctx, "Theme File Editor");
        add_submenu_page(ctx, parent, &t, &t, "edit_themes", "theme-editor.php", None, None);
    });
    let mut count = String::new();
    if can(ctx, "update_plugins") {
        let n = counts("plugins");
        count = format!("<span class=\"update-plugins count-{n}\"><span class=\"plugin-count\">{}</span></span>", number_format_i18n(ctx, n));
    }
    menu.set_int(65, mi(&[&sprintf(&__(ctx, "Plugins %s"), &[&count]), "activate_plugins", "plugins.php", "", "menu-top menu-icon-plugins", "menu-plugins", "dashicons-admin-plugins"]));
    sub("plugins.php", 5, mi(&[&__(ctx, "Installed Plugins"), "activate_plugins", "plugins.php"]));
    sub("plugins.php", 10, mi(&[&__(ctx, "Add Plugin"), "install_plugins", "plugin-install.php"]));
    if block_theme {
        rf_core::hooks::add_action(ctx, "admin_menu", "_add_plugin_file_editor_to_tools", 101, |ctx, _| {
            if !rf_themejson::theme_env::wp_is_block_theme(ctx) {
                return;
            }
            let t = __(ctx, "Plugin File Editor");
            add_submenu_page(ctx, "tools.php", &t, &t, "edit_plugins", "plugin-editor.php", None, None);
        });
    } else {
        sub("plugins.php", 15, mi(&[&__(ctx, "Plugin File Editor"), "edit_plugins", "plugin-editor.php"]));
    }
    let mut real_parent: Vec<(String, String)> = Vec::new();
    if can(ctx, "list_users") {
        menu.set_int(70, mi(&[&__(ctx, "Users"), "list_users", "users.php", "", "menu-top menu-icon-users", "menu-users", "dashicons-admin-users"]));
        real_parent.push(("profile.php".into(), "users.php".into()));
        sub("users.php", 5, mi(&[&__(ctx, "All Users"), "list_users", "users.php"]));
        if can(ctx, "create_users") {
            sub("users.php", 10, mi(&[&__(ctx, "Add User"), "create_users", "user-new.php"]));
        }
        sub("users.php", 15, mi(&[&__(ctx, "Profile"), "read", "profile.php"]));
    } else {
        menu.set_int(70, mi(&[&__(ctx, "Profile"), "read", "profile.php", "", "menu-top menu-icon-users", "menu-users", "dashicons-admin-users"]));
        real_parent.push(("users.php".into(), "profile.php".into()));
        sub("profile.php", 5, mi(&[&__(ctx, "Profile"), "read", "profile.php"]));
        if can(ctx, "create_users") {
            sub("profile.php", 10, mi(&[&__(ctx, "Add User"), "create_users", "user-new.php"]));
        }
    }
    let mut site_health_count = String::new();
    if can(ctx, "view_site_health_checks") {
        let issues = rf_core::options::get_transient(ctx, "health-check-site-status-result");
        let mut critical = 0i64;
        let mut ok = false;
        if issues != Value::Bool(false)
            && let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&s(&issues))
            && !m.is_empty()
        {
            ok = true;
            critical = m.get("critical").map(rf_core::php::value_intval).unwrap_or(0);
        }
        if !ok {
            critical = 0;
        }
        site_health_count = format!(
            "<span class=\"menu-counter site-health-counter count-{critical}\"><span class=\"count\">{}</span></span>",
            number_format_i18n(ctx, critical)
        );
    }
    menu.set_int(75, mi(&[&__(ctx, "Tools"), "edit_posts", "tools.php", "", "menu-top menu-icon-tools", "menu-tools", "dashicons-admin-tools"]));
    sub("tools.php", 5, mi(&[&__(ctx, "Available Tools"), "edit_posts", "tools.php"]));
    sub("tools.php", 10, mi(&[&__(ctx, "Import"), "import", "import.php"]));
    sub("tools.php", 15, mi(&[&__(ctx, "Export"), "export", "export.php"]));
    sub("tools.php", 20, mi(&[&sprintf(&__(ctx, "Site Health %s"), &[&site_health_count]), "view_site_health_checks", "site-health.php"]));
    sub("tools.php", 25, mi(&[&__(ctx, "Export Personal Data"), "export_others_personal_data", "export-personal-data.php"]));
    sub("tools.php", 30, mi(&[&__(ctx, "Erase Personal Data"), "erase_others_personal_data", "erase-personal-data.php"]));
    if ctx.cfg().constant_bool("WP_ALLOW_MULTISITE", false) {
        sub("tools.php", 50, mi(&[&__(ctx, "Network Setup"), "setup_network", "network.php"]));
    }
    menu.set_int(80, mi(&[&__(ctx, "Settings"), "manage_options", "options-general.php", "", "menu-top menu-icon-settings", "menu-settings", "dashicons-admin-settings"]));
    sub("options-general.php", 10, mi(&[&_x(ctx, "General", "settings screen"), "manage_options", "options-general.php"]));
    sub("options-general.php", 12, mi(&[&__(ctx, "Connectors"), "manage_options", "options-connectors.php"]));
    sub("options-general.php", 15, mi(&[&__(ctx, "Writing"), "manage_options", "options-writing.php"]));
    sub("options-general.php", 20, mi(&[&__(ctx, "Reading"), "manage_options", "options-reading.php"]));
    sub("options-general.php", 25, mi(&[&__(ctx, "Discussion"), "manage_options", "options-discussion.php"]));
    sub("options-general.php", 30, mi(&[&__(ctx, "Media"), "manage_options", "options-media.php"]));
    sub("options-general.php", 40, mi(&[&__(ctx, "Permalinks"), "manage_options", "options-permalink.php"]));
    sub("options-general.php", 45, mi(&[&__(ctx, "Privacy"), "manage_privacy_options", "options-privacy.php"]));
    menu.set_int(99, mi(&["", "read", "separator-last", "", "wp-menu-separator"]));
    for (k, v) in [
        ("post.php", "edit.php"),
        ("post-new.php", "edit.php"),
        ("edit-pages.php", "edit.php?post_type=page"),
        ("page-new.php", "edit.php?post_type=page"),
        ("wpmu-admin.php", "tools.php"),
        ("ms-admin.php", "tools.php"),
    ] {
        real_parent.push((k.into(), v.into()));
    }
    let compat = [
        ("index", "dashboard"),
        ("edit", "posts"),
        ("post", "posts"),
        ("upload", "media"),
        ("link-manager", "links"),
        ("edit-pages", "pages"),
        ("page", "pages"),
        ("edit-comments", "comments"),
        ("options-general", "settings"),
        ("themes", "appearance"),
    ];
    with_state(ctx, |s| {
        // Merge with anything plugins registered before menu.php ran (rare).
        for (k, v) in menu.items {
            s.menu.set(&k, v);
        }
        for (parent, list) in submenu {
            let e = s.submenu.entry(parent).or_default();
            for (i, it) in list.items {
                e.set(i, it);
            }
        }
        for (k, v) in real_parent {
            s.real_parent_file.insert(k, v);
        }
        for (k, v) in compat {
            s.compat.insert(k.into(), v.into());
        }
        s.wp_last_object_menu = last_object_menu;
        s.wp_last_utility_menu = 80;
    });
}

/// `add_cssclass( $class_to_add, $classes )`.
pub fn add_cssclass(class_to_add: &str, classes: &str) -> String {
    if classes.is_empty() { class_to_add.to_string() } else { format!("{classes} {class_to_add}") }
}

/// `add_menu_classes( $menu )`.
pub fn add_menu_classes(ctx: &Ctx, mut menu: Menu) -> Menu {
    let mut first_item = false;
    let mut last_order: Option<String> = None;
    let count = menu.len();
    let keys: Vec<String> = menu.items.iter().map(|(k, _)| k.clone()).collect();
    for (i, order) in keys.iter().enumerate() {
        let i = i + 1;
        let top = menu.get(order).cloned().unwrap_or_default();
        if order == "0" {
            let c = add_cssclass("menu-top-first", top.get(4));
            if let Some(m) = menu.get_mut("0") {
                m.set(4, c);
            }
            last_order = Some("0".into());
            continue;
        }
        if top.get(2).starts_with("separator")
            && let Some(lo) = &last_order
        {
            first_item = true;
            if let Some(m) = menu.get_mut(lo) {
                let c = add_cssclass("menu-top-last", m.get(4));
                m.set(4, c);
            }
            continue;
        }
        if first_item {
            first_item = false;
            if let Some(m) = menu.get_mut(order) {
                let c = add_cssclass("menu-top-first", m.get(4));
                m.set(4, c);
            }
        }
        if i == count
            && let Some(m) = menu.get_mut(order)
        {
            let c = add_cssclass("menu-top-last", m.get(4));
            m.set(4, c);
        }
        last_order = Some(order.clone());
    }
    let v = apply_filters(ctx, "add_menu_classes", menu.to_value(), &[]);
    Menu::from_value(&v)
}

/// The processing part of `wp-admin/includes/menu.php`.
fn process_menu(ctx: &Ctx) -> RfResult<()> {
    do_action(ctx, "_admin_menu", &[]);
    // Page hook names.
    let (items, compat) = read_state(ctx, |s| (s.menu.values().cloned().collect::<Vec<_>>(), s.compat.clone()));
    for page in items {
        let slug = page.get(2);
        let hook_name = match slug.find('?') {
            Some(pos) => {
                let args = parse_str(&slug[pos + 1..]);
                match args.get("post_type") {
                    Some(pt) => s(pt),
                    None => basename(&slug[..pos], ".php"),
                }
            }
            None => basename(slug, ".php"),
        };
        let mut hook_name = sanitize_title(ctx, &hook_name);
        if let Some(c) = compat.get(&hook_name) {
            hook_name = c.clone();
        } else if hook_name.is_empty() {
            continue;
        }
        with_state(ctx, |s| {
            s.admin_page_hooks.insert(slug.to_string(), hook_name);
        });
    }
    // Remove submenu items the user cannot access.
    let subs: Vec<(String, Vec<(i64, MenuItem)>)> = read_state(ctx, |s| s.submenu.iter().map(|(k, v)| (k.clone(), v.items.clone())).collect());
    for (parent, list) in subs {
        for (i, data) in list {
            if !can(ctx, data.get(1)) {
                with_state(ctx, |s| {
                    if let Some(l) = s.submenu.get_mut(&parent) {
                        l.remove(i);
                    }
                    s.submenu_nopriv.entry(parent.clone()).or_default().insert(data.get(2).to_string());
                });
            }
        }
        with_state(ctx, |s| {
            if s.submenu.get(&parent).is_some_and(SubList::is_empty) {
                s.submenu.shift_remove(&parent);
            }
        });
    }
    // Loop over the top-level menu: menus with a submenu whose first item differs from the
    // menu's own slug get the first submenu's slug.
    with_state(ctx, |s| {
        let keys: Vec<String> = s.menu.items.iter().map(|(k, _)| k.clone()).collect();
        for id in keys {
            let data = s.menu.get(&id).cloned().unwrap_or_default();
            let old_parent = data.get(2).to_string();
            let Some(subs) = s.submenu.get(&old_parent) else { continue };
            if subs.is_empty() {
                continue;
            }
            let new_parent = subs.items[0].1.get(2).to_string();
            if new_parent != old_parent {
                s.real_parent_file.insert(old_parent.clone(), new_parent.clone());
                if let Some(m) = s.menu.get_mut(&id) {
                    m.set(2, new_parent.clone());
                }
                let moved = s.submenu.get(&old_parent).cloned().unwrap_or_default();
                {
                    let target = s.submenu.entry(new_parent.clone()).or_default();
                    for (i, it) in moved.items {
                        target.set(i, it);
                    }
                }
                s.submenu.shift_remove(&old_parent);
                if let Some(np) = s.submenu_nopriv.get(&old_parent).cloned() {
                    s.submenu_nopriv.insert(new_parent, np);
                }
            }
        }
    });
    do_action(ctx, "admin_menu", &[json!("")]);
    // Remove menus that have no accessible submenus and require privileges the user lacks.
    let items: Vec<(String, MenuItem)> = read_state(ctx, |s| s.menu.items.clone());
    for (id, data) in items {
        if !can(ctx, data.get(1)) {
            with_state(ctx, |s| {
                s.menu_nopriv.insert(data.get(2).to_string());
            });
        }
        with_state(ctx, |s| {
            if let Some(subs) = s.submenu.get(data.get(2))
                && subs.len() == 1
                && subs.items[0].1.get(2) == data.get(2)
            {
                s.submenu.shift_remove(data.get(2));
            }
            if s.submenu.get(data.get(2)).is_none_or(SubList::is_empty) && s.menu_nopriv.contains(data.get(2)) {
                s.menu.remove(&id);
            }
        });
    }
    // Sort.
    with_state(ctx, |s| {
        s.menu.items.sort_by(|a, b| strnatcasecmp(&a.0, &b.0));
    });
    if apply_filters_bool(ctx, "custom_menu_order", false, &[]) {
        let items: Vec<MenuItem> = read_state(ctx, |s| s.menu.values().cloned().collect());
        let default_order: Vec<String> = items.iter().map(|m| m.get(2).to_string()).collect();
        let order_v = apply_filters(ctx, "menu_order", Value::Array(default_order.iter().map(|s| json!(s)).collect()), &[]);
        let order: Vec<String> = match order_v {
            Value::Array(a) => a.iter().map(s).collect(),
            Value::Object(m) => m.values().map(s).collect(),
            _ => Vec::new(),
        };
        // array_flip: the last occurrence wins.
        let pos = |list: &Vec<String>, slug: &str| list.iter().rposition(|x| x == slug);
        let mut sorted = items;
        sorted.sort_by(|a, b| {
            let (a, b) = (a.get(2), b.get(2));
            match (pos(&order, a), pos(&order, b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => pos(&default_order, a).cmp(&pos(&default_order, b)),
            }
        });
        with_state(ctx, |s| s.menu = Menu::reindex(sorted));
    }
    // Prevent adjacent separators; remove a trailing separator.
    with_state(ctx, |s| {
        let mut prev_sep = false;
        let keys: Vec<(String, String)> = s.menu.items.iter().map(|(k, v)| (k.clone(), v.get(4).to_string())).collect();
        for (id, classes) in keys {
            if !classes.to_lowercase().contains("wp-menu-separator") {
                prev_sep = false;
            } else {
                if prev_sep {
                    s.menu.remove(&id);
                }
                prev_sep = true;
            }
        }
        if let Some((k, v)) = s.menu.items.last().cloned()
            && v.get(4) == "wp-menu-separator"
        {
            s.menu.remove(&k);
        }
    });
    if !user_can_access_admin_page(ctx) {
        do_action(ctx, "admin_page_access_denied", &[]);
        if ctx.exiting() {
            return Err(rf_core::RfError::halt(ctx.take_exit_response()));
        }
        return Err(rf_auth::wp_die(ctx, __(ctx, "Sorry, you are not allowed to access this page."), "", 403));
    }
    let menu = read_state(ctx, |s| s.menu.clone());
    let menu = add_menu_classes(ctx, menu);
    with_state(ctx, |s| s.menu = menu);
    Ok(())
}

// ---------------------------------------------------------------------------------------
// menu-header.php
// ---------------------------------------------------------------------------------------

fn file_in_admin(ctx: &Ctx, file: &str) -> bool {
    !file.is_empty() && ctx.cfg().admin_dir().join(file).is_file()
}
fn file_in_plugins(ctx: &Ctx, file: &str) -> bool {
    if file.is_empty() {
        return false;
    }
    if crate::plugins::registered_plugin_file(ctx, file) {
        return true;
    }
    ctx.cfg().plugins_dir().join(file).exists()
}
fn strip_query(s: &str) -> &str {
    match s.find('?') {
        Some(p) => &s[..p],
        None => s,
    }
}

/// `_wp_menu_output( $menu, $submenu, $submenu_as_parent )`: echoes the menu items.
pub fn _wp_menu_output(ctx: &Ctx, menu: &Menu, submenu: &indexmap::IndexMap<String, SubList>, submenu_as_parent: bool) {
    let (self_, parent_file, submenu_file, plugin_page) =
        read_state(ctx, |s| (s.self_.clone(), s.parent_file.clone().unwrap_or_default(), s.submenu_file.clone(), s.plugin_page.clone()));
    let typenow = crate::state::typenow(ctx);
    let mut first = true;
    for item in menu.values() {
        let mut admin_is_parent = false;
        let mut class: Vec<String> = Vec::new();
        let mut aria_attributes = String::new();
        let mut aria_hidden = "";
        if first {
            class.push("wp-first-item".into());
            first = false;
        }
        let mut submenu_items: Vec<MenuItem> = Vec::new();
        if let Some(l) = submenu.get(item.get(2))
            && !l.is_empty()
        {
            class.push("wp-has-submenu".into());
            submenu_items = l.values().cloned().collect();
        }
        if (!parent_file.is_empty() && item.get(2) == parent_file) || (typenow.is_empty() && self_ == item.get(2)) {
            if !submenu_items.is_empty() {
                class.push("wp-has-current-submenu wp-menu-open".into());
            } else {
                class.push("current".into());
                aria_attributes.push_str("aria-current=\"page\"");
            }
        } else {
            class.push("wp-not-current-submenu".into());
            if !submenu_items.is_empty() {
                aria_attributes.push_str("data-ariahaspopup");
            }
        }
        if !item.get(4).is_empty() {
            class.push(esc_attr(ctx, item.get(4)));
        }
        let class = if class.is_empty() { String::new() } else { format!(" class=\"{}\"", class.join(" ")) };
        let id = if !item.get(5).is_empty() && item.get(5) != "0" {
            static ID_RE: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(r"[^a-zA-Z0-9_:.]").expect("valid regex"));
            format!(" id=\"{}\"", ID_RE.replace_all(item.get(5), "-"))
        } else {
            String::new()
        };
        let mut img = String::new();
        let mut img_style = String::new();
        let mut img_class = " dashicons-before".to_string();
        let is_separator = class.contains("wp-menu-separator");
        let icon = item.get(6);
        if !icon.is_empty() && icon != "0" {
            img = format!("<img src=\"{}\" alt=\"\" />", esc_url(ctx, icon));
            if icon == "none" || icon == "div" {
                img = "<br />".into();
            } else if icon.starts_with("data:image/svg+xml;base64,") {
                img = "<br />".into();
                img_style = format!(" style=\"background-image:url('{}')\"", esc_attr(ctx, icon));
                img_class = " svg".into();
            } else if icon.starts_with("dashicons-") {
                img = "<br />".into();
                img_class = format!(" dashicons-before {}", sanitize_html_class(ctx, icon, ""));
            }
        }
        let title = wptexturize(ctx, item.get(0));
        if is_separator {
            aria_hidden = " aria-hidden=\"true\"";
        }
        ctx.echo(&format!("\n\t<li{class}{id}{aria_hidden}>"));
        if is_separator {
            ctx.echo("<div class=\"separator\"></div>");
        } else if submenu_as_parent && !submenu_items.is_empty() {
            let first_sub = submenu_items[0].get(2).to_string();
            let menu_hook = get_plugin_page_hook(ctx, &first_sub, item.get(2));
            let menu_file = strip_query(&first_sub);
            if menu_hook.is_some() || (first_sub != "index.php" && file_in_plugins(ctx, menu_file) && !file_in_admin(ctx, menu_file)) {
                admin_is_parent = true;
                ctx.echo(&format!(
                    "<a href='admin.php?page={first_sub}'{class} {aria_attributes}><div class='wp-menu-image{img_class}'{img_style} aria-hidden='true'>{img}</div><div class='wp-menu-name'>{title}</div></a>"
                ));
            } else {
                ctx.echo(&format!(
                    "\n\t<a href='{first_sub}'{class} {aria_attributes}><div class='wp-menu-image{img_class}'{img_style} aria-hidden='true'>{img}</div><div class='wp-menu-name'>{title}</div></a>"
                ));
            }
        } else if !item.get(2).is_empty() && can(ctx, item.get(1)) {
            let menu_hook = get_plugin_page_hook(ctx, item.get(2), "admin.php");
            let menu_file = strip_query(item.get(2));
            let t0 = item.get(0);
            let slug = item.get(2);
            if menu_hook.is_some() || (slug != "index.php" && file_in_plugins(ctx, menu_file) && !file_in_admin(ctx, menu_file)) {
                admin_is_parent = true;
                ctx.echo(&format!(
                    "\n\t<a href='admin.php?page={slug}'{class} {aria_attributes}><div class='wp-menu-image{img_class}'{img_style} aria-hidden='true'>{img}</div><div class='wp-menu-name'>{t0}</div></a>"
                ));
            } else {
                ctx.echo(&format!(
                    "\n\t<a href='{slug}'{class} {aria_attributes}><div class='wp-menu-image{img_class}'{img_style} aria-hidden='true'>{img}</div><div class='wp-menu-name'>{t0}</div></a>"
                ));
            }
        }
        if !submenu_items.is_empty() {
            ctx.echo("\n\t<ul class='wp-submenu wp-submenu-wrap'>");
            ctx.echo(&format!("<li class='wp-submenu-head' aria-hidden='true'>{}</li>", item.get(0)));
            let mut first = true;
            for sub_item in &submenu_items {
                if !can(ctx, sub_item.get(1)) {
                    continue;
                }
                let mut class: Vec<String> = Vec::new();
                let mut aria = String::new();
                if first {
                    class.push("wp-first-item".into());
                    first = false;
                }
                let menu_file = strip_query(item.get(2));
                let self_type = if !typenow.is_empty() { format!("{self_}?post_type={typenow}") } else { "nothing".into() };
                if let Some(sf) = &submenu_file {
                    if sf == sub_item.get(2) {
                        class.push("current".into());
                        aria.push_str(" aria-current=\"page\"");
                    }
                } else if (plugin_page.is_none() && self_ == sub_item.get(2))
                    || (plugin_page.as_deref() == Some(sub_item.get(2))
                        && (item.get(2) == self_type || item.get(2) == self_ || !file_in_admin(ctx, menu_file)))
                {
                    class.push("current".into());
                    aria.push_str(" aria-current=\"page\"");
                }
                if !sub_item.get(4).is_empty() {
                    class.push(esc_attr(ctx, sub_item.get(4)));
                }
                let class = if class.is_empty() { String::new() } else { format!(" class=\"{}\"", class.join(" ")) };
                let menu_hook = get_plugin_page_hook(ctx, sub_item.get(2), item.get(2));
                let sub_file = strip_query(sub_item.get(2));
                let title = wptexturize(ctx, sub_item.get(0));
                if menu_hook.is_some() || (sub_item.get(2) != "index.php" && file_in_plugins(ctx, sub_file) && !file_in_admin(ctx, sub_file)) {
                    let url = if (!admin_is_parent && file_in_plugins(ctx, menu_file) && !ctx.cfg().plugins_dir().join(item.get(2)).is_dir())
                        || file_in_admin(ctx, menu_file)
                    {
                        rf_core::util::add_query_arg(&[("page", Some(sub_item.get(2)))], item.get(2))
                    } else {
                        rf_core::util::add_query_arg(&[("page", Some(sub_item.get(2)))], "admin.php")
                    };
                    let url = esc_url(ctx, &url);
                    ctx.echo(&format!("<li{class}><a href='{url}'{class}{aria}>{title}</a></li>"));
                } else {
                    ctx.echo(&format!("<li{class}><a href='{}'{class}{aria}>{title}</a></li>", sub_item.get(2)));
                }
            }
            ctx.echo("</ul>");
        }
        ctx.echo("</li>");
    }
    ctx.echo(&format!(
        "<li id=\"collapse-menu\" class=\"hide-if-no-js\"><button type=\"button\" id=\"collapse-button\" aria-label=\"{}\" aria-expanded=\"true\"><span class=\"collapse-button-icon\" aria-hidden=\"true\"></span><span class=\"collapse-button-label\">{}</span></button></li>",
        esc_attr__(ctx, "Collapse Main Menu"),
        __(ctx, "Collapse Menu")
    ));
}

/// `$self` as computed by menu-header.php from `PHP_SELF`.
pub fn compute_self(ctx: &Ctx) -> String {
    let path = rf_core::util::urldecode(&ctx.req.path);
    let mut s = path.clone();
    for marker in ["/wp-admin/network/", "/wp-admin/", "/plugins/", "/mu-plugins/"] {
        let lower = s.to_lowercase();
        if let Some(pos) = lower.rfind(marker) {
            s = s[pos + marker.len()..].to_string();
        }
    }
    if s.is_empty() || s.ends_with('/') {
        s.push_str("index.php");
    }
    s
}

/// `wp-admin/menu-header.php`: applies `parent_file` / `submenu_file`, computes the parent
/// and echoes the admin menu markup.
pub fn menu_header(ctx: &Ctx) {
    let self_ = compute_self(ctx);
    let pf = read_state(ctx, |s| s.parent_file.clone());
    let pf_v = pf.clone().map(Value::String).unwrap_or(Value::Null);
    let pf_new = apply_filters(ctx, "parent_file", pf_v, &[]);
    let pf_new = if pf_new.is_null() { None } else { Some(s(&pf_new)) };
    let sf = read_state(ctx, |s| s.submenu_file.clone());
    let sf_v = sf.map(Value::String).unwrap_or(Value::Null);
    let sf_new = apply_filters(ctx, "submenu_file", sf_v, &[pf_new.clone().map(Value::String).unwrap_or(Value::Null)]);
    let sf_new = if sf_new.is_null() { None } else { Some(s(&sf_new)) };
    with_state(ctx, |s| {
        s.self_ = self_;
        s.parent_file = pf_new;
        s.submenu_file = sf_new;
    });
    get_admin_page_parent(ctx, "");
    ctx.echo(&format!(
        "\n<div id=\"adminmenumain\" role=\"navigation\" aria-label=\"{}\">\n<a href=\"#wpbody-content\" class=\"screen-reader-shortcut\">{}</a>\n<a href=\"#wp-toolbar\" class=\"screen-reader-shortcut\">{}</a>\n<div id=\"adminmenuback\"></div>\n<div id=\"adminmenuwrap\">\n<ul id=\"adminmenu\">\n\n",
        esc_attr__(ctx, "Main menu"),
        __(ctx, "Skip to main content"),
        __(ctx, "Skip to toolbar")
    ));
    let (menu, submenu) = read_state(ctx, |s| (s.menu.clone(), s.submenu.clone()));
    _wp_menu_output(ctx, &menu, &submenu, true);
    do_action(ctx, "adminmenu", &[]);
    ctx.echo("</ul>\n</div>\n</div>\n");
}

/// The command palette's admin menu commands (`wp_enqueue_command_palette_assets()`):
/// `{label, url, name}` for every top-level item and submenu item the user can access.
pub fn admin_menu_commands(ctx: &Ctx) -> Option<Vec<Value>> {
    let (menu, submenu) = read_state(ctx, |s| (s.menu.clone(), s.submenu.clone()));
    if menu.is_empty() {
        return None;
    }
    Some(crate::header::command_palette_menu_commands(ctx, &menu, &submenu))
}
