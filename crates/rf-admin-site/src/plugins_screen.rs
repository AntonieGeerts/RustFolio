//! `wp-admin/plugins.php` and `WP_Plugins_List_Table`.

use crate::plugin_api::*;
use crate::update_api;
use crate::util::*;
use indexmap::IndexMap;
use rf_admin::list_table::{ListTable, ListTableBase};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{get_option, get_site_option, update_option, update_site_option};
use rf_core::{Ctx, Response, RfResult, Value, json};

/// The `$status`, `$page`, `$s`, `$totals`, `$plugins` globals of plugins.php.
#[derive(Default, Clone)]
pub struct PluginsGlobals {
    pub status: String,
    pub page: i64,
    /// `urlencode( $_REQUEST['s'] )`.
    pub s: String,
    pub totals: IndexMap<String, usize>,
    pub plugins: IndexMap<String, IndexMap<String, PluginData>>,
    pub orderby: String,
    pub order: String,
}

fn g(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<PluginsGlobals>> {
    ctx.st::<PluginsGlobals>()
}

/// `WP_Plugins_List_Table`.
pub struct WpPluginsListTable {
    pub base: ListTableBase,
    pub items: IndexMap<String, PluginData>,
    pub show_autoupdates: bool,
    pub deps: PluginDependencies,
    id_attrs: Vec<String>,
}

/// `wp_is_auto_update_enabled_for_type( $type )`.
pub fn wp_is_auto_update_enabled_for_type(ctx: &Ctx, ty: &str) -> bool {
    let enabled = !update_api::automatic_updater_is_disabled(ctx);
    match ty {
        "plugin" => rf_core::php::truthy(&apply_filters(ctx, "plugins_auto_update_enabled", json!(enabled), &[])),
        "theme" => rf_core::php::truthy(&apply_filters(ctx, "themes_auto_update_enabled", json!(enabled), &[])),
        _ => false,
    }
}

impl WpPluginsListTable {
    /// `WP_Plugins_List_Table::__construct()`.
    pub fn new(ctx: &Ctx) -> Self {
        let status = req(ctx, "plugin_status").map(|s| sanitize_key(ctx, &s)).unwrap_or_else(|| "all".into());
        g(ctx).borrow_mut().status = status.clone();
        if let Some(s) = req(ctx, "s") {
            let uri = rf_core::util::add_query_arg(&[("s", Some(&s))], &rf_admin::state::request_uri(ctx));
            rf_admin::state::set_request_uri(ctx, &uri);
        }
        let show_autoupdates = wp_is_auto_update_enabled_for_type(ctx, "plugin") && can(ctx, "update_plugins");
        let columns = Self::columns(ctx, &status, show_autoupdates);
        let base = ListTableBase::new(ctx, "plugins", "", false, None, columns);
        let mut t = WpPluginsListTable { base, items: IndexMap::new(), show_autoupdates, deps: PluginDependencies::initialize(ctx), id_attrs: Vec::new() };
        let page = t.get_pagenum(ctx);
        g(ctx).borrow_mut().page = page;
        t.id_attrs.clear();
        t
    }

    fn columns(ctx: &Ctx, status: &str, show_autoupdates: bool) -> IndexMap<String, String> {
        let mut c = IndexMap::new();
        let special = matches!(status, "mustuse" | "dropins");
        c.insert("cb".into(), if !special { "<input type=\"checkbox\" />".into() } else { String::new() });
        c.insert("name".into(), __(ctx, "Plugin"));
        c.insert("description".into(), __(ctx, "Description"));
        if show_autoupdates && !special {
            c.insert("auto-updates".into(), __(ctx, "Automatic Updates"));
        }
        c
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let orderby = req(ctx, "orderby").filter(|s| !s.is_empty() && s != "0").map(|s| sanitize_text_field(ctx, &s)).unwrap_or_default();
        let order = req(ctx, "order").filter(|s| !s.is_empty() && s != "0").map(|s| sanitize_text_field(ctx, &s)).unwrap_or_default();
        let all = get_plugins(ctx, "");
        let all_v = apply_filters(ctx, "all_plugins", map_to_value(&all), &[]);
        let all = value_to_map(&all_v);
        let mut plugins: IndexMap<String, IndexMap<String, PluginData>> = IndexMap::new();
        for k in ["all", "search", "active", "inactive", "recently_activated", "upgrade", "mustuse", "dropins", "paused"] {
            plugins.insert(k.into(), IndexMap::new());
        }
        plugins.insert("all".into(), all);
        let auto_updates: Vec<String> = php_entries(&get_site_option(ctx, "auto_update_plugins", json!([]))).into_iter().map(|(_, v)| vs(&v)).collect();
        if self.show_autoupdates {
            plugins.insert("auto-update-enabled".into(), IndexMap::new());
            plugins.insert("auto-update-disabled".into(), IndexMap::new());
        }
        if rf_core::php::truthy(&apply_filters(ctx, "show_advanced_plugins", json!(true), &[json!("mustuse")])) {
            plugins.insert("mustuse".into(), get_mu_plugins(ctx));
        }
        if rf_core::php::truthy(&apply_filters(ctx, "show_advanced_plugins", json!(true), &[json!("dropins")])) {
            plugins.insert("dropins".into(), get_dropins(ctx));
        }
        let plugin_info = rf_core::options::get_site_transient(ctx, "update_plugins");
        let response = plugin_info.get("response").cloned().unwrap_or(Value::Null);
        if can(ctx, "update_plugins") {
            let files: Vec<String> = plugins["all"].keys().cloned().collect();
            for f in files {
                if response.get(&f).is_some() {
                    let mut d = plugins["all"][&f].clone();
                    d.insert("update".into(), json!(true));
                    plugins["all"].insert(f.clone(), d.clone());
                    plugins["upgrade"].insert(f, d);
                }
            }
        }
        let _show_network_active = apply_filters(ctx, "show_network_active_plugins", json!(can(ctx, "manage_network_plugins")), &[]);
        let mut recently: Vec<(String, Value)> = php_entries(&get_option(ctx, "recently_activated"));
        let now = ctx.time();
        recently.retain(|(_, t)| t.is_i64() && t.as_i64().unwrap_or(0) + 7 * 86400 >= now);
        update_option(ctx, "recently_activated", php_from_entries(recently.clone()), Some(false))?;
        let no_update = plugin_info.get("no_update").cloned().unwrap_or(Value::Null);
        let files: Vec<String> = plugins["all"].keys().cloned().collect();
        for file in files {
            let mut data = plugins["all"][&file].clone();
            let extra = response.get(&file).or_else(|| no_update.get(&file));
            if let Some(Value::Object(extra)) = extra {
                let mut merged: PluginData = extra.iter().filter(|(k, _)| k.as_str() != "__class").map(|(k, v)| (k.clone(), v.clone())).collect();
                merged.insert("update-supported".into(), json!(true));
                for (k, v) in data {
                    merged.insert(k, v);
                }
                data = merged;
            } else if !rf_core::php::truthy(data.get("update-supported").unwrap_or(&Value::Null)) {
                data.insert("update-supported".into(), json!(false));
            }
            let mut payload = json!({"id": file, "slug": "", "plugin": file, "new_version": "", "url": "", "package": "", "icons": [], "banners": [], "banners_rtl": [], "tested": "", "requires_php": "", "compatibility": {}});
            for (k, v) in &data {
                payload[k.as_str()] = v.clone();
            }
            let forced = apply_filters(ctx, "auto_update_plugin", Value::Null, &[payload]);
            if !forced.is_null() {
                data.insert("auto-update-forced".into(), forced);
            }
            plugins["all"].insert(file.clone(), data.clone());
            if plugins["upgrade"].contains_key(&file) {
                plugins["upgrade"].insert(file.clone(), data.clone());
            }
            if is_plugin_active(ctx, &file) {
                plugins["active"].insert(file.clone(), data.clone());
                if is_plugin_paused(ctx, &file) {
                    plugins["paused"].insert(file.clone(), data.clone());
                }
            } else {
                if recently.iter().any(|(k, _)| *k == file) {
                    plugins["recently_activated"].insert(file.clone(), data.clone());
                }
                plugins["inactive"].insert(file.clone(), data.clone());
            }
            if self.show_autoupdates {
                let mut enabled = auto_updates.contains(&file) && rf_core::php::truthy(data.get("update-supported").unwrap_or(&Value::Null));
                if let Some(f) = data.get("auto-update-forced") {
                    enabled = rf_core::php::truthy(f);
                }
                let key = if enabled { "auto-update-enabled" } else { "auto-update-disabled" };
                plugins[key].insert(file.clone(), data.clone());
            }
        }
        let s = g(ctx).borrow().s.clone();
        let mut status = g(ctx).borrow().status.clone();
        if !s.is_empty() {
            status = "search".into();
            let needle = rf_core::util::urldecode(&s).to_lowercase();
            let found: IndexMap<String, PluginData> = plugins["all"]
                .iter()
                .filter(|(_, d)| d.values().any(|v| v.is_string() && strip_tags(&vs(v)).to_lowercase().contains(&needle)))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            plugins.insert("search".into(), found);
        }
        let filtered = apply_filters(ctx, "plugins_list", Value::Object(plugins.iter().map(|(k, m)| (k.clone(), map_to_value(m))).collect()), &[]);
        if let Value::Object(m) = &filtered {
            plugins = m.iter().map(|(k, v)| (k.clone(), value_to_map(v))).collect();
        }
        let totals: IndexMap<String, usize> = plugins.iter().map(|(k, l)| (k.clone(), l.len())).collect();
        if plugins.get(&status).is_none_or(|l| l.is_empty()) && !matches!(status.as_str(), "all" | "search") {
            status = "all".into();
        }
        self.items = IndexMap::new();
        for (f, d) in plugins.get(&status).cloned().unwrap_or_default() {
            self.items.insert(f.clone(), _get_plugin_data_markup_translate(ctx, &f, d, false, true));
        }
        let total_this_page = totals.get(&status).copied().unwrap_or(0) as i64;
        let js_plugins: rf_core::Map<String, Value> = plugins.iter().map(|(k, l)| (k.clone(), Value::Array(l.keys().map(|x| json!(x)).collect()))).collect();
        rf_assets::scripts::wp_localize_script(ctx, "updates", "_wpUpdatesItemCounts", json!({"plugins": js_plugins, "totals": rf_admin::menu::wp_get_update_data(ctx)}));
        let orderby = if orderby.is_empty() { "Name".to_string() } else { ucfirst(&orderby) };
        let order = order.to_uppercase();
        self.items.sort_by(|_, a, _, b| {
            let x = a.get(&orderby).map(vs).unwrap_or_default();
            let y = b.get(&orderby).map(vs).unwrap_or_default();
            if x == y {
                return std::cmp::Ordering::Equal;
            }
            if order == "DESC" { y.to_lowercase().cmp(&x.to_lowercase()) } else { x.to_lowercase().cmp(&y.to_lowercase()) }
        });
        let screen_id = self.base.screen_id();
        let per_page = self.get_items_per_page(ctx, &format!("{screen_id}_per_page").replace('-', "_"), 999);
        let page = g(ctx).borrow().page;
        let start = ((page - 1) * per_page).max(0) as usize;
        if total_this_page > per_page {
            self.items = self.items.iter().skip(start).take(per_page as usize).map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        {
            let rc = g(ctx);
            let mut gl = rc.borrow_mut();
            gl.status = status;
            gl.totals = totals;
            gl.plugins = plugins;
            gl.orderby = orderby;
            gl.order = order;
        }
        // PHP hooks `get_columns()` itself on `manage_{$screen}_columns`, so the columns
        // follow `$status` as changed above.
        let cols = Value::Object(self.get_columns(ctx).into_iter().map(|(k, v)| (k, json!(v))).collect());
        rf_core::hooks::add_filter(ctx, &format!("manage_{screen_id}_columns"), "WP_List_Table::get_columns", 0, move |_, _, _| cols.clone());
        rf_admin::screen::reset_column_headers(ctx, &screen_id);
        self.base.column_headers = None;
        self.set_pagination_args(ctx, total_this_page, per_page, None)?;
        Ok(())
    }

    /// `single_row( array( $plugin_file, $plugin_data ) )`.
    fn single_row(&mut self, ctx: &Ctx, plugin_file: &str, plugin_data: &PluginData) {
        let (status, page, s) = {
            let rc = g(ctx);
            let gl = rc.borrow();
            (gl.status.clone(), gl.page, gl.s.clone())
        };
        let plugin_slug = plugin_data.get("slug").map(vs).unwrap_or_else(|| sanitize_title(ctx, &ds(plugin_data, "Name")));
        let mut id_attr = plugin_slug.clone();
        let mut suffix = 2;
        while self.id_attrs.contains(&id_attr) {
            id_attr = format!("{plugin_slug}-{suffix}");
            suffix += 1;
        }
        self.id_attrs.push(id_attr.clone());
        let context = status.clone();
        let mut actions: IndexMap<String, String> = ["deactivate", "activate", "details", "delete"].iter().map(|k| (k.to_string(), String::new())).collect();
        let compatible_php = is_php_version_compatible(&ds(plugin_data, "RequiresPHP"));
        let compatible_wp = is_wp_version_compatible(&ds(plugin_data, "RequiresWP"));
        let has_dependents = self.deps.has_dependents(plugin_file);
        let has_active_dependents = self.deps.has_active_dependents(ctx, plugin_file);
        let has_unmet = self.deps.has_unmet_dependencies(ctx, plugin_file);
        let has_circular = self.deps.has_circular_dependency(plugin_file);
        let is_active;
        let mut description = String::new();
        let mut plugin_name = String::new();
        let name = ds(plugin_data, "Name");
        let q = |action: &str| format!("plugins.php?action={action}&amp;plugin={}&amp;plugin_status={context}&amp;paged={page}&amp;s={s}", rf_core::util::urlencode(plugin_file));
        if context == "mustuse" {
            is_active = true;
        } else if context == "dropins" {
            let dropins = _get_dropins(ctx);
            plugin_name = plugin_file.to_string();
            if plugin_file != name {
                plugin_name.push_str(&format!("<br />{name}"));
            }
            let (desc, constant) = dropins.get(plugin_file).cloned().unwrap_or_default();
            match constant {
                None => {
                    is_active = true;
                    description = format!("<p><strong>{desc}</strong></p>");
                }
                Some(c) if ctx.constant_bool(c, false) => {
                    is_active = true;
                    description = format!("<p><strong>{desc}</strong></p>");
                }
                Some(c) => {
                    is_active = false;
                    description = format!(
                        "<p><strong>{desc} <span class=\"error-message\">{}</span></strong> {}</p>",
                        __(ctx, "Inactive:"),
                        sprintf(&__(ctx, "Requires %1$s in %2$s file."), &[&format!("<code>define('{c}', true);</code>"), "<code>wp-config.php</code>"])
                    );
                }
            }
            let d = ds(plugin_data, "Description");
            if !d.is_empty() && d != "0" {
                description.push_str(&format!("<p>{d}</p>"));
            }
        } else {
            is_active = is_plugin_active(ctx, plugin_file);
            if is_active {
                if can_id_str(ctx, "deactivate_plugin", plugin_file) {
                    if has_active_dependents {
                        actions["deactivate"] = format!("{}<span class=\"screen-reader-text\">{}</span>", __(ctx, "Deactivate"), __(ctx, "You cannot deactivate this plugin as other plugins depend on it."));
                    } else {
                        actions["deactivate"] = sprintf(
                            "<a href=\"%s\" id=\"deactivate-%s\" aria-label=\"%s\">%s</a>",
                            &[
                                &wp_nonce_url(ctx, &q("deactivate"), &format!("deactivate-plugin_{plugin_file}")),
                                &esc_attr(ctx, &id_attr),
                                &esc_attr(ctx, &sprintf(&_x(ctx, "Deactivate %s", "plugin"), &[&name])),
                                &__(ctx, "Deactivate"),
                            ],
                        );
                    }
                }
            } else {
                if can_id_str(ctx, "activate_plugin", plugin_file) {
                    if compatible_php && compatible_wp {
                        if has_unmet {
                            actions["activate"] = format!("{}<span class=\"screen-reader-text\">{}</span>", _x(ctx, "Activate", "plugin"), __(ctx, "You cannot activate this plugin as it has unmet requirements."));
                        } else {
                            actions["activate"] = sprintf(
                                "<a href=\"%s\" id=\"activate-%s\" class=\"edit\" aria-label=\"%s\">%s</a>",
                                &[
                                    &wp_nonce_url(ctx, &q("activate"), &format!("activate-plugin_{plugin_file}")),
                                    &esc_attr(ctx, &id_attr),
                                    &esc_attr(ctx, &sprintf(&_x(ctx, "Activate %s", "plugin"), &[&name])),
                                    &_x(ctx, "Activate", "plugin"),
                                ],
                            );
                        }
                    } else {
                        actions["activate"] = format!("<span>{}</span>", _x(ctx, "Cannot Activate", "plugin"));
                    }
                }
                if can(ctx, "delete_plugins") {
                    if has_dependents && !has_circular {
                        actions["delete"] = format!("{}<span class=\"screen-reader-text\">{}</span>", __(ctx, "Delete"), __(ctx, "You cannot delete this plugin as other plugins require it."));
                    } else {
                        let url = format!("plugins.php?action=delete-selected&amp;checked[]={}&amp;plugin_status={context}&amp;paged={page}&amp;s={s}", rf_core::util::urlencode(plugin_file));
                        actions["delete"] = sprintf(
                            "<a href=\"%s\" id=\"delete-%s\" class=\"delete\" aria-label=\"%s\">%s</a>",
                            &[&wp_nonce_url(ctx, &url, "bulk-plugins"), &esc_attr(ctx, &id_attr), &esc_attr(ctx, &sprintf(&_x(ctx, "Delete %s", "plugin"), &[&name])), &__(ctx, "Delete")],
                        );
                    }
                }
            }
        }
        actions.retain(|_, v| !v.is_empty() && v != "0");
        let pd = Value::Object(plugin_data.clone());
        let av = Value::Object(actions.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        let av = apply_filters(ctx, "plugin_action_links", av, &[json!(plugin_file), pd.clone(), json!(context)]);
        let av = apply_filters(ctx, &format!("plugin_action_links_{plugin_file}"), av, &[json!(plugin_file), pd.clone(), json!(context)]);
        let actions: IndexMap<String, String> = php_entries(&av).into_iter().map(|(k, v)| (k, vs(&v))).collect();
        let mut class = if is_active { "active".to_string() } else { "inactive".to_string() };
        let checkbox_id = format!("checkbox_{}", md5(plugin_file));
        let disabled = if has_dependents || has_unmet { "disabled" } else { "" };
        let checkbox = if matches!(status.as_str(), "mustuse" | "dropins") || !compatible_php {
            String::new()
        } else {
            format!(
                "<label class=\"label-covers-full-cell\" for=\"{checkbox_id}\"><span class=\"screen-reader-text\">{}</span></label><input type=\"checkbox\" name=\"checked[]\" value=\"{}\" id=\"{checkbox_id}\" {disabled}/>",
                sprintf(&__(ctx, "Select %s"), &[&name]),
                esc_attr(ctx, plugin_file)
            )
        };
        if context != "dropins" {
            let d = ds(plugin_data, "Description");
            description = format!("<p>{}</p>", if !d.is_empty() && d != "0" { d } else { "&nbsp;".into() });
            plugin_name = name.clone();
        }
        let totals_upgrade = g(ctx).borrow().totals.get("upgrade").copied().unwrap_or(0);
        if (totals_upgrade > 0 && rf_core::php::truthy(plugin_data.get("update").unwrap_or(&Value::Null))) || !compatible_php || !compatible_wp {
            class.push_str(" update");
        }
        if is_uninstallable_plugin(ctx, plugin_file) {
            class.push_str(" is-uninstallable");
        }
        e(ctx, &format!("<tr class=\"{}\" data-slug=\"{}\" data-plugin=\"{}\">", esc_attr(ctx, &class), esc_attr(ctx, &plugin_slug), esc_attr(ctx, plugin_file)));
        let info = self.get_column_info(ctx);
        let auto_updates: Vec<String> = php_entries(&get_site_option(ctx, "auto_update_plugins", json!([]))).into_iter().map(|(_, v)| vs(&v)).collect();
        for column_name in info.columns.keys() {
            let extra = if info.hidden.contains(column_name) { " hidden" } else { "" };
            match column_name.as_str() {
                "cb" => e(ctx, &format!("<td class='check-column'>{checkbox}</td>")),
                "name" => {
                    e(ctx, &format!("<th scope='row' class='plugin-title column-primary' aria-label='{}'><strong>{plugin_name}</strong>", esc_attr(ctx, &plugin_name)));
                    e(ctx, &rf_admin::list_table::row_actions(ctx, &actions, true));
                    e(ctx, "</th>");
                }
                "description" => {
                    e(ctx, &format!("<td class='column-description desc{extra}'>\n\t\t\t\t\t\t<div class='plugin-description'>{description}</div>\n\t\t\t\t\t\t<div class='{class} second plugin-version-author-uri'>"));
                    let mut meta: Vec<String> = Vec::new();
                    let ver = ds(plugin_data, "Version");
                    if !ver.is_empty() && ver != "0" {
                        meta.push(sprintf(&__(ctx, "Version %s"), &[&ver]));
                    }
                    let author = ds(plugin_data, "Author");
                    if !author.is_empty() && author != "0" {
                        let auri = ds(plugin_data, "AuthorURI");
                        let a = if !auri.is_empty() { format!("<a href=\"{auri}\">{author}</a>") } else { author };
                        meta.push(sprintf(&__(ctx, "By %s"), &[&a]));
                    }
                    if plugin_data.contains_key("slug") && can(ctx, "install_plugins") {
                        meta.push(sprintf(
                            "<a href=\"%s\" class=\"thickbox open-plugin-details-modal\" aria-label=\"%s\" data-title=\"%s\">%s</a>",
                            &[
                                &esc_url(ctx, &admin_url(ctx, &format!("plugin-install.php?tab=plugin-information&plugin={}&TB_iframe=true&width=600&height=550", ds(plugin_data, "slug")))),
                                &esc_attr(ctx, &sprintf(&__(ctx, "More information about %s"), &[&plugin_name])),
                                &esc_attr(ctx, &plugin_name),
                                &__(ctx, "View details"),
                            ],
                        ));
                    } else if !ds(plugin_data, "PluginURI").is_empty() {
                        let aria = sprintf(&__(ctx, "Visit plugin site for %s"), &[&plugin_name]);
                        meta.push(sprintf("<a href=\"%s\" aria-label=\"%s\">%s</a>", &[&esc_url(ctx, &ds(plugin_data, "PluginURI")), &esc_attr(ctx, &aria), &__(ctx, "Visit plugin site")]));
                    }
                    let mv = apply_filters(ctx, "plugin_row_meta", json!(meta), &[json!(plugin_file), pd.clone(), json!(status)]);
                    let meta: Vec<String> = php_entries(&mv).into_iter().map(|(_, v)| vs(&v)).collect();
                    e(ctx, &meta.join(" | "));
                    e(ctx, "</div>");
                    if has_dependents {
                        self.add_dependents_to_dependency_plugin_row(ctx, plugin_file);
                    }
                    if self.deps.has_dependencies(plugin_file) {
                        self.add_dependencies_to_dependent_plugin_row(ctx, plugin_file);
                    }
                    do_action(ctx, "after_plugin_row_meta", &[json!(plugin_file), pd.clone()]);
                    e(ctx, "</td>");
                }
                "auto-updates" => {
                    if !self.show_autoupdates || matches!(status.as_str(), "mustuse" | "dropins") {
                        continue;
                    }
                    e(ctx, &format!("<td class='column-auto-updates{extra}'>"));
                    let mut html: Vec<String> = Vec::new();
                    let (text, action, time_class) = if let Some(f) = plugin_data.get("auto-update-forced") {
                        (if rf_core::php::truthy(f) { __(ctx, "Auto-updates enabled") } else { __(ctx, "Auto-updates disabled") }, "unavailable", " hidden")
                    } else if !rf_core::php::truthy(plugin_data.get("update-supported").unwrap_or(&Value::Null)) {
                        (String::new(), "unavailable", " hidden")
                    } else if auto_updates.iter().any(|x| x == plugin_file) {
                        (__(ctx, "Disable auto-updates"), "disable", "")
                    } else {
                        (__(ctx, "Enable auto-updates"), "enable", " hidden")
                    };
                    let url = rf_core::util::add_query_arg(
                        &[("action", Some(&format!("{action}-auto-update"))), ("plugin", Some(plugin_file)), ("paged", Some(&page.to_string())), ("plugin_status", Some(&status))],
                        "plugins.php",
                    );
                    if action == "unavailable" {
                        html.push(format!("<span class=\"label\">{text}</span>"));
                    } else {
                        html.push(format!("<a href=\"{}\" class=\"toggle-auto-update aria-button-if-js\" data-wp-action=\"{action}\">", wp_nonce_url(ctx, &url, "updates")));
                        html.push("<span class=\"dashicons dashicons-update spin hidden\" aria-hidden=\"true\"></span>".into());
                        html.push(format!("<span class=\"label\">{text}</span>"));
                        html.push("</a>".into());
                    }
                    if rf_core::php::truthy(plugin_data.get("update").unwrap_or(&Value::Null)) {
                        html.push(format!("<div class=\"auto-update-time{time_class}\">{}</div>", update_api::wp_get_auto_update_message(ctx)));
                    }
                    let h = apply_filters(ctx, "plugin_auto_update_setting_html", json!(html.join("")), &[json!(plugin_file), pd.clone()]);
                    e(ctx, &vs(&h));
                    rf_admin::template::wp_admin_notice(
                        ctx,
                        "",
                        &rf_admin::template::NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "hidden".into()], ..Default::default() },
                    );
                    e(ctx, "</td>");
                }
                other => {
                    e(ctx, &format!("<td class='{other} column-{other} {class}{extra}'>"));
                    do_action(ctx, "manage_plugins_custom_column", &[json!(other), json!(plugin_file), pd.clone()]);
                    e(ctx, "</td>");
                }
            }
        }
        e(ctx, "</tr>");
        if !compatible_php || !compatible_wp {
            let cc = self.get_column_count(ctx);
            e(ctx, &format!("<tr class=\"plugin-update-tr\"><td colspan=\"{cc}\" class=\"plugin-update colspanchange\">"));
            let mut msg = String::new();
            if !compatible_php && !compatible_wp {
                msg.push_str(&__(ctx, "This plugin does not work with your versions of WordPress and PHP."));
                if can(ctx, "update_core") && can(ctx, "update_php") {
                    msg.push_str(&sprintf(&format!(" {}", __(ctx, "<a href=\"%1$s\">Please update WordPress</a>, and then <a href=\"%2$s\">learn more about updating PHP</a>.")), &[&self_admin_url(ctx, "update-core.php"), &esc_url(ctx, &wp_get_update_php_url(ctx))]));
                    msg.push_str(&wp_update_php_annotation_p(ctx));
                } else if can(ctx, "update_core") {
                    msg.push_str(&sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Please update WordPress</a>.")), &[&self_admin_url(ctx, "update-core.php")]));
                } else if can(ctx, "update_php") {
                    msg.push_str(&sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Learn more about updating PHP</a>.")), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
                    msg.push_str(&wp_update_php_annotation_p(ctx));
                }
            } else if !compatible_wp {
                msg.push_str(&__(ctx, "This plugin does not work with your version of WordPress."));
                if can(ctx, "update_core") {
                    msg.push_str(&sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Please update WordPress</a>.")), &[&self_admin_url(ctx, "update-core.php")]));
                }
            } else {
                msg.push_str(&__(ctx, "This plugin does not work with your version of PHP."));
                if can(ctx, "update_php") {
                    msg.push_str(&sprintf(&format!(" {}", __(ctx, "<a href=\"%s\">Learn more about updating PHP</a>.")), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
                    msg.push_str(&wp_update_php_annotation_p(ctx));
                }
            }
            rf_admin::template::wp_admin_notice(
                ctx,
                &msg,
                &rf_admin::template::NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "update-message".into()], ..Default::default() },
            );
            e(ctx, "</td></tr>");
        }
        do_action(ctx, "after_plugin_row", &[json!(plugin_file), pd.clone(), json!(status)]);
        do_action(ctx, &format!("after_plugin_row_{plugin_file}"), &[json!(plugin_file), pd, json!(status)]);
    }

    fn add_dependents_to_dependency_plugin_row(&self, ctx: &Ctx, file: &str) {
        let Some(slug) = self.deps.slugs.iter().find(|(_, f)| *f == file).map(|(s, _)| s.clone()) else { return };
        let names: Vec<String> = self.deps.dependencies.iter().filter(|(_, l)| l.contains(&slug)).map(|(f, _)| self.deps.plugins.get(f).map(|d| ds(d, "Name")).unwrap_or_default()).collect();
        if names.is_empty() {
            return;
        }
        let comma = rf_l10n::l10n::wp_get_list_item_separator(ctx);
        e(ctx, &format!("<div class=\"required-by\"><p><strong>{}</strong> {}</p></div>", __(ctx, "Required by:"), esc_html(ctx, &names.join(&comma))));
    }

    fn add_dependencies_to_dependent_plugin_row(&self, ctx: &Ctx, file: &str) {
        let slugs = self.deps.dependencies.get(file).cloned().unwrap_or_default();
        let mut links = Vec::new();
        for s in slugs {
            links.push(esc_html(ctx, &self.deps.dependency_name(&s)));
        }
        let comma = rf_l10n::l10n::wp_get_list_item_separator(ctx);
        e(ctx, &format!("<div class=\"requires\"><p><strong>{}</strong> {}</p></div>", __(ctx, "Requires:"), links.join(&comma)));
    }
}

fn wp_update_php_annotation_p(ctx: &Ctx) -> String {
    let a = wp_get_update_php_annotation(ctx);
    if a.is_empty() { String::new() } else { format!("</p><p><em>{a}</em>") }
}

/// `current_user_can( $cap, $plugin_file )`.
fn can_id_str(ctx: &Ctx, cap: &str, arg: &str) -> bool {
    rf_models::capabilities::current_user_can(ctx, cap, &[json!(arg)])
}

/// A plugin map as a PHP array value.
pub fn map_to_value(m: &IndexMap<String, PluginData>) -> Value {
    Value::Object(m.iter().map(|(k, v)| (k.clone(), Value::Object(v.clone()))).collect())
}

/// A PHP array of plugin data arrays.
pub fn value_to_map(v: &Value) -> IndexMap<String, PluginData> {
    php_entries(v).into_iter().filter_map(|(k, d)| if let Value::Object(m) = d { Some((k, m)) } else { None }).collect()
}

impl ListTable for WpPluginsListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        Self::columns(ctx, &g(ctx).borrow().status, self.show_autoupdates)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn get_table_classes(&self, _ctx: &Ctx) -> Vec<String> {
        vec!["widefat".into(), self.base.plural.clone()]
    }
    fn no_items(&self, ctx: &Ctx) {
        if req_nonempty(ctx, "s") {
            let s = esc_html(ctx, &rf_core::util::urldecode(&req(ctx, "s").unwrap_or_default()));
            printf(ctx, &__(ctx, "No plugins found for: %s."), &[&format!("<strong>{s}</strong>")]);
            if can(ctx, "install_plugins") {
                e(ctx, &format!(
                    " <a href=\"{}\">{}</a>",
                    esc_url(ctx, &admin_url(ctx, &format!("plugin-install.php?tab=search&s={}", rf_core::util::urlencode(&s)))),
                    __(ctx, "Search for plugins in the WordPress Plugin Directory.")
                ));
            }
        } else if g(ctx).borrow().plugins.get("all").is_some_and(|a| !a.is_empty()) {
            e(ctx, &__(ctx, "No plugins found."));
        } else {
            e(ctx, &__(ctx, "No plugins are currently available."));
        }
    }
    fn search_box(&self, ctx: &Ctx, text: &str, input_id: &str) {
        if !req_nonempty(ctx, "s") && !self.has_items() {
            return;
        }
        let input_id = format!("{input_id}-search-input");
        for k in ["orderby", "order"] {
            if req_nonempty(ctx, k) {
                e(ctx, &format!("<input type=\"hidden\" name=\"{k}\" value=\"{}\" />", esc_attr(ctx, &req(ctx, k).unwrap_or_default())));
            }
        }
        e(ctx, &format!(
            "\t\t<p class=\"search-box\">\n\t\t\t<label for=\"{0}\">{text}</label>\n\t\t\t<input type=\"search\" id=\"{0}\" class=\"wp-filter-search\" name=\"s\" value=\"{1}\" />\n\t\t\t",
            esc_attr(ctx, &input_id),
            rf_admin::list_table::_admin_search_query(ctx)
        ));
        e(ctx, &rf_admin::template::get_submit_button_attrs(ctx, text, "hide-if-js", "", false, &[("id", "search-submit")]));
        e(ctx, "\t\t</p>\n\t\t");
    }
    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let (totals, status) = {
            let rc = g(ctx);
            let gl = rc.borrow();
            (gl.totals.clone(), gl.status.clone())
        };
        let mut links: Vec<(String, String, String, bool)> = Vec::new();
        for (ty, count) in totals {
            if count == 0 {
                continue;
            }
            let c = count as i64;
            let text = match ty.as_str() {
                "all" => _nx(ctx, "All <span class=\"count\">(%s)</span>", "All <span class=\"count\">(%s)</span>", c, "plugins"),
                "active" => _n(ctx, "Active <span class=\"count\">(%s)</span>", "Active <span class=\"count\">(%s)</span>", c),
                "recently_activated" => _n(ctx, "Recently Active <span class=\"count\">(%s)</span>", "Recently Active <span class=\"count\">(%s)</span>", c),
                "inactive" => _n(ctx, "Inactive <span class=\"count\">(%s)</span>", "Inactive <span class=\"count\">(%s)</span>", c),
                "mustuse" => _n(ctx, "Must-Use <span class=\"count\">(%s)</span>", "Must-Use <span class=\"count\">(%s)</span>", c),
                "dropins" => _n(ctx, "Drop-in <span class=\"count\">(%s)</span>", "Drop-ins <span class=\"count\">(%s)</span>", c),
                "paused" => _n(ctx, "Paused <span class=\"count\">(%s)</span>", "Paused <span class=\"count\">(%s)</span>", c),
                "upgrade" => _n(ctx, "Update Available <span class=\"count\">(%s)</span>", "Update Available <span class=\"count\">(%s)</span>", c),
                "auto-update-enabled" => _n(ctx, "Auto-updates Enabled <span class=\"count\">(%s)</span>", "Auto-updates Enabled <span class=\"count\">(%s)</span>", c),
                "auto-update-disabled" => _n(ctx, "Auto-updates Disabled <span class=\"count\">(%s)</span>", "Auto-updates Disabled <span class=\"count\">(%s)</span>", c),
                _ => {
                    let t = apply_filters(ctx, "plugins_list_status_text", json!(""), &[json!(count), json!(ty)]);
                    let t = if t.is_string() && !vs(&t).is_empty() { vs(&t) } else { ty.clone() };
                    format!("{} <span class=\"count\">({})</span>", esc_html(ctx, &t), number_format_i18n(ctx, c)).replace('%', "%%")
                }
            };
            if ty != "search" {
                let url = rf_core::util::add_query_arg(&[("plugin_status", Some(&ty))], "plugins.php");
                links.push((ty.clone(), url, sprintf(&text, &[&number_format_i18n(ctx, c)]), ty == status));
            }
        }
        rf_admin::list_table::get_views_links(ctx, &links)
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        let status = g(ctx).borrow().status.clone();
        let mut a = rf_core::Map::new();
        // `bulk_actions()` returns early for these views (same output as no actions).
        if matches!(status.as_str(), "mustuse" | "dropins") {
            return Value::Object(a);
        }
        if status != "active" {
            a.insert("activate-selected".into(), json!(_x(ctx, "Activate", "plugin")));
        }
        if status != "inactive" && status != "recent" {
            a.insert("deactivate-selected".into(), json!(_x(ctx, "Deactivate", "plugin")));
        }
        if can(ctx, "update_plugins") {
            a.insert("update-selected".into(), json!(__(ctx, "Update")));
        }
        if can(ctx, "delete_plugins") && status != "active" {
            a.insert("delete-selected".into(), json!(__(ctx, "Delete")));
        }
        if self.show_autoupdates {
            if status != "auto-update-enabled" {
                a.insert("enable-auto-update-selected".into(), json!(__(ctx, "Enable Auto-updates")));
            }
            if status != "auto-update-disabled" {
                a.insert("disable-auto-update-selected".into(), json!(__(ctx, "Disable Auto-updates")));
            }
        }
        Value::Object(a)
    }
    fn extra_tablenav(&mut self, ctx: &Ctx, which: &str) {
        let status = g(ctx).borrow().status.clone();
        if !matches!(status.as_str(), "recently_activated" | "mustuse" | "dropins") {
            return;
        }
        e(ctx, "<div class=\"alignleft actions\">");
        let abspath = ctx.cfg().web_root.to_string_lossy().trim_end_matches('/').to_string() + "/";
        if status == "recently_activated" {
            rf_admin::template::submit_button(ctx, &__(ctx, "Clear List"), "", "clear-recent-list", false, None);
        } else if which == "top" && status == "mustuse" {
            e(ctx, &format!("<p>{}</p>", sprintf(&__(ctx, "Files in the %s directory are executed automatically."), &[&format!("<code>{}</code>", mu_plugin_dir(ctx).replace(&abspath, "/"))])));
        } else if which == "top" && status == "dropins" {
            e(ctx, &format!(
                "<p>{}</p>",
                sprintf(
                    &__(ctx, "Drop-ins are single files, found in the %s directory, that replace or enhance WordPress features in ways that are not possible for traditional plugins."),
                    &[&format!("<code>{}</code>", content_dir(ctx).replace(&abspath, ""))]
                )
            ));
        }
        e(ctx, "</div>");
    }
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if post_isset(ctx, "clear-recent-list") {
            return Some("clear-recent-list".into());
        }
        rf_admin::list_table::base_current_action(ctx)
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        for (f, d) in self.items.clone() {
            self.single_row(ctx, &f, &d);
        }
    }
}

/// The `$plugin_status/$paged/$s` query suffix used by plugins.php redirects.
fn tail(ctx: &Ctx) -> String {
    let rc = g(ctx);
            let gl = rc.borrow();
    format!("plugin_status={}&paged={}&s={}", gl.status, gl.page, gl.s)
}

/// `(array) $_POST['checked']` / `$_REQUEST['checked']`.
fn checked_list(ctx: &Ctx, post_only: bool) -> Vec<String> {
    let v = if post_only { ctx.req.post.get("checked").cloned() } else { ctx.req.param_value("checked").cloned() };
    match v {
        None => Vec::new(),
        Some(v) => php_entries(&v).into_iter().map(|(_, x)| vs(&x)).collect(),
    }
}

/// `recently_activated` update: `$new + (array) get_option( 'recently_activated' )`.
fn add_recently_activated(ctx: &Ctx, plugins: &[String]) -> RfResult<()> {
    let now = ctx.time();
    let mut entries: Vec<(String, Value)> = plugins.iter().map(|p| (p.clone(), json!(now))).collect();
    for (k, v) in php_entries(&get_option(ctx, "recently_activated")) {
        if !entries.iter().any(|(x, _)| *x == k) {
            entries.push((k, v));
        }
    }
    update_option(ctx, "recently_activated", php_from_entries(entries), Some(false))?;
    Ok(())
}

fn remove_recently_activated(ctx: &Ctx, plugins: &[String]) -> RfResult<()> {
    let mut entries = php_entries(&get_option(ctx, "recently_activated"));
    entries.retain(|(k, _)| !plugins.contains(k));
    update_option(ctx, "recently_activated", php_from_entries(entries), Some(false))?;
    Ok(())
}

/// `wp-admin/plugins.php`.
pub fn plugins_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "activate_plugins") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage plugins for this site.")));
    }
    if let Some(s) = req(ctx, "s") {
        g(ctx).borrow_mut().s = rf_core::util::urlencode(&s);
    }
    let mut table = WpPluginsListTable::new(ctx);
    let action = table.current_action(ctx);
    let plugin = req(ctx, "plugin").unwrap_or_default();
    let uri = rf_core::util::remove_query_arg(
        &["error", "deleted", "activate", "activate-multi", "deactivate", "deactivate-multi", "enabled-auto-update", "disabled-auto-update", "enabled-auto-update-multi", "disabled-auto-update-multi", "_error_nonce"],
        &rf_admin::state::request_uri(ctx),
    );
    rf_admin::state::set_request_uri(ctx, &uri);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    if let Some(action) = action.clone() {
        handle_action(ctx, &mut table, &action, &plugin)?;
    }
    table.prepare_items(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "plugin-install");
    add_thickbox(ctx);
    rf_admin::screen::add_screen_option(ctx, "per_page", json!({"default": 999}));
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{} <span id=\"live-search-desc\" class=\"hide-if-no-js\">{}</span></p><p>{}</p>",
            __(ctx, "Plugins extend and expand the functionality of WordPress. Once a plugin is installed, you may activate it or deactivate it here."),
            __(ctx, "The search for installed plugins will search for terms in their name, description, or author."),
            __(ctx, "The search results will be updated as you type."),
            sprintf(&__(ctx, "If you would like to see more plugins to choose from, click on the &#8220;Add Plugin&#8221; button and you will be able to browse or search for additional plugins from the <a href=\"%s\">WordPress Plugin Directory</a>. Plugins in the WordPress Plugin Directory are designed and developed by third parties, and are compatible with the license WordPress uses. Oh, and they are free!"), &[&__(ctx, "https://wordpress.org/plugins/")])
        )));
        sc.add_help_tab(ctx, HelpTab::new("compatibility-problems", &__(ctx, "Troubleshooting"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "Most of the time, plugins play nicely with the core of WordPress and with other plugins. Sometimes, though, a plugin&#8217;s code will get in the way of another plugin, causing compatibility issues. If your site starts doing strange things, this may be the problem. Try deactivating all your plugins and re-activating them in various combinations until you isolate which one(s) caused the issue."),
            sprintf(&__(ctx, "If something goes wrong with a plugin and you cannot use WordPress, delete or rename that file in the %s directory and it will be automatically deactivated."), &[&format!("<code>{}</code>", plugin_dir(ctx))])
        )));
        let mut sidebar_auto = String::new();
        if can(ctx, "update_plugins") && wp_is_auto_update_enabled_for_type(ctx, "plugin") {
            sc.add_help_tab(ctx, HelpTab::new("plugins-themes-auto-updates", &__(ctx, "Auto-updates"), &format!(
                "<p>{}</p><p>{}</p><p>{}</p>",
                __(ctx, "Auto-updates can be enabled or disabled for each individual plugin. Plugins with auto-updates enabled will display the estimated date of the next auto-update. Auto-updates depends on the WP-Cron task scheduling system."),
                __(ctx, "Auto-updates are only available for plugins recognized by WordPress.org, or that include a compatible update system."),
                __(ctx, "Please note: Third-party themes and plugins, or custom code, may override WordPress scheduling.")
            )));
            sidebar_auto = format!("<p>{}</p>", __(ctx, "<a href=\"https://wordpress.org/documentation/article/plugins-themes-auto-updates/\">Documentation on Auto-updates</a>"));
        }
        if can(ctx, "install_plugins") {
            sc.add_help_tab(ctx, HelpTab::new("plugins-dependencies", &__(ctx, "Dependencies"), &format!(
                "<p>{}</p><p>{}</p><p>{}</p>",
                __(ctx, "Plugin Dependencies aims to make the process of installing and activating add-ons (dependents) and the plugins they rely on (dependencies) consistent and easy."),
                __(ctx, "If a required plugin is deleted, a notice will be displayed on the Plugin administration screen informing the user that there is some missing dependencies to install and/or activate. Additionally, each plugin whose dependencies are not met will have an error notice on their plugin row."),
                __(ctx, "If a dependent plugin is missing some dependencies, its activation button will be disabled until the required dependencies are activated.")
            )));
        }
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p>{sidebar_auto}<p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/manage-plugins/\">Documentation on Managing Plugins</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
        sc.set_screen_reader_content(ctx, &[
            ("heading_views", &__(ctx, "Filter plugins list")),
            ("heading_pagination", &__(ctx, "Plugins list navigation")),
            ("heading_list", &__(ctx, "Plugins list")),
        ]);
    }
    let title = __(ctx, "Plugins");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "plugins.php");
    admin_header(ctx)?;
    let invalid = validate_active_plugins(ctx)?;
    for (file, err) in invalid {
        let m = sprintf(&__(ctx, "The plugin %1$s has been deactivated due to an error: %2$s"), &[&format!("<code>{}</code>", esc_html(ctx, &file)), &esc_html(ctx, err.get_error_message())]);
        notice(ctx, &m, "error", false);
    }
    let foreign = crate::plugin_api::foreign_active_plugins(ctx);
    if !foreign.is_empty() {
        let list = foreign.iter().map(|f| format!("<code>{}</code>", esc_html(ctx, f))).collect::<Vec<_>>().join(", ");
        let m = format!(
            "{} {list}",
            esc_html(ctx, "These plugins are active in the database, but their files are not in this site's plugins directory. RustFolio left them active (a PHP site sharing this database keeps them):")
        );
        notice(ctx, &m, "warning", false);
    }
    if get_isset(ctx, "error") {
        let mut errmsg = if get_isset(ctx, "main") {
            __(ctx, "You cannot delete a plugin while it is active on the main site.")
        } else if let Some(n) = get(ctx, "charsout") {
            let c = rf_core::php::intval(&n);
            let mut m = sprintf(&_n(ctx, "The plugin generated %d character of <strong>unexpected output</strong> during activation.", "The plugin generated %d characters of <strong>unexpected output</strong> during activation.", c), &[&c.to_string()]);
            m.push(' ');
            m.push_str(&__(ctx, "If you notice &#8220;headers already sent&#8221; messages, problems with syndication feeds or other issues, try deactivating or removing this plugin."));
            m
        } else if get(ctx, "error").as_deref() == Some("resuming") {
            __(ctx, "Plugin could not be resumed because it triggered a <strong>fatal error</strong>.")
        } else {
            __(ctx, "Plugin could not be activated because it triggered a <strong>fatal error</strong>.")
        };
        if !get_isset(ctx, "main") && !get_isset(ctx, "charsout")
            && let Some(n) = get(ctx, "_error_nonce")
            && rf_auth::nonces::wp_verify_nonce(ctx, &n, &format!("plugin-activation-error_{plugin}")).is_some()
        {
            let iframe = rf_core::util::add_query_arg(
                &[("action", Some("error_scrape")), ("plugin", Some(&rf_core::util::urlencode(&plugin))), ("_wpnonce", Some(&rf_core::util::urlencode(&n)))],
                &admin_url(ctx, "plugins.php"),
            );
            errmsg.push_str(&format!("<iframe style=\"border:0\" width=\"100%\" height=\"70px\" src=\"{}\"></iframe>", esc_url(ctx, &iframe)));
        }
        notice(ctx, &errmsg, "error", false);
    } else if get_isset(ctx, "deleted") {
        let uid = current_user_id(ctx);
        let result = get_option(ctx, &format!("plugins_delete_result_{uid}"));
        rf_core::options::delete_option(ctx, &format!("plugins_delete_result_{uid}"))?;
        if let Some(err) = WpError::from_value(&result) {
            let m = sprintf(&__(ctx, "Plugin could not be deleted due to an error: %s"), &[&esc_html(ctx, err.get_error_message())]);
            notice(ctx, &m, "error", true);
        } else if rf_core::php::intval(&get(ctx, "deleted").unwrap_or_default()) == 1 {
            notice(ctx, &__(ctx, "The selected plugin has been deleted."), "updated", true);
        } else {
            notice(ctx, &__(ctx, "The selected plugins have been deleted."), "updated", true);
        }
    } else {
        let msgs: [(&str, &str); 4] = [
            ("activate", "Plugin activated."),
            ("activate-multi", "Selected plugins activated."),
            ("deactivate", "Plugin deactivated."),
            ("deactivate-multi", "Selected plugins deactivated."),
        ];
        let mut done = false;
        for (k, m) in msgs {
            if get_isset(ctx, k) {
                notice(ctx, &__(ctx, m), "updated", true);
                done = true;
                break;
            }
        }
        if !done {
            if action.as_deref() == Some("update-selected") {
                notice(ctx, &__(ctx, "All selected plugins are up to date."), "updated", true);
            } else {
                for (k, m) in [
                    ("resume", "Plugin resumed."),
                    ("enabled-auto-update", "Plugin will be auto-updated."),
                    ("disabled-auto-update", "Plugin will no longer be auto-updated."),
                    ("enabled-auto-update-multi", "Selected plugins will be auto-updated."),
                    ("disabled-auto-update-multi", "Selected plugins will no longer be auto-updated."),
                ] {
                    if get_isset(ctx, k) {
                        notice(ctx, &__(ctx, m), "updated", true);
                        break;
                    }
                }
            }
        }
    }
    e(ctx, "\n");
    display_admin_notice_for_unmet_dependencies(ctx, &table.deps);
    e(ctx, "<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">\n");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n\n");
    if can(ctx, "install_plugins") {
        e(ctx, "\t<a href=\"");
        e(ctx, &esc_url(ctx, &self_admin_url(ctx, "plugin-install.php")));
        e(ctx, "\" class=\"page-title-action\">");
        e(ctx, &esc_html__(ctx, "Add Plugin"));
        e(ctx, "</a>\n\t");
    }
    let (s, status, page, all) = {
        let rc = g(ctx);
            let gl = rc.borrow();
        (gl.s.clone(), gl.status.clone(), gl.page, gl.plugins.get("all").cloned().unwrap_or_default())
    };
    if !s.is_empty() {
        e(ctx, "<span class=\"subtitle\">");
        printf(ctx, &__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", esc_html(ctx, &rf_core::util::urldecode(&s)))]);
        e(ctx, "</span>");
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    do_action(ctx, "pre_current_active_plugins", &[map_to_value(&all)]);
    e(ctx, "\n");
    table.views(ctx);
    e(ctx, "\n<form class=\"search-form search-plugins\" method=\"get\">\n");
    table.search_box(ctx, &__(ctx, "Search installed plugins"), "plugin");
    e(ctx, "</form>\n\n<form method=\"post\" id=\"bulk-action-form\">\n\n<input type=\"hidden\" name=\"plugin_status\" value=\"");
    e(ctx, &esc_attr(ctx, &status));
    e(ctx, "\" />\n<input type=\"hidden\" name=\"paged\" value=\"");
    e(ctx, &esc_attr(ctx, &page.to_string()));
    e(ctx, "\" />\n\n");
    table.display(ctx);
    e(ctx, "</form>\n\n\t<span class=\"spinner\"></span>\n</div>\n\n");
    update_api::wp_print_request_filesystem_credentials_modal(ctx);
    update_api::wp_print_admin_notice_templates(ctx);
    update_api::wp_print_update_row_templates(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp_admin_notice( $message, array( 'id' => 'message', 'additional_classes' => array( $class ), 'dismissible' => $d ) )`.
fn notice(ctx: &Ctx, message: &str, class: &str, dismissible: bool) {
    rf_admin::template::wp_admin_notice(
        ctx,
        message,
        &rf_admin::template::NoticeArgs { id: "message".into(), additional_classes: vec![class.into()], dismissible, ..Default::default() },
    );
}

/// `add_thickbox()`.
pub fn add_thickbox(ctx: &Ctx) {
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "thickbox");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "thickbox");
}

/// `WP_Plugin_Dependencies::display_admin_notice_for_unmet_dependencies()` (+ the circular
/// one, which never applies without dependency API data).
pub fn display_admin_notice_for_unmet_dependencies(ctx: &Ctx, deps: &PluginDependencies) {
    let unmet = deps.dependencies.keys().any(|f| deps.has_unmet_dependencies(ctx, f));
    if !unmet {
        return;
    }
    let msg = format!(
        "{} {}",
        __(ctx, "There are additional plugin dependencies that must be installed."),
        sprintf(&__(ctx, "Go to <a href=\"%s\">Install Plugins &gt; Add New</a>."), &[&esc_url(ctx, &admin_url(ctx, "plugin-install.php?tab=dependencies"))])
    );
    rf_admin::template::wp_admin_notice(ctx, &msg, &rf_admin::template::NoticeArgs { kind: "warning".into(), ..Default::default() });
}

/// The `switch ( $action )` of plugins.php.
fn handle_action(ctx: &Ctx, _table: &mut WpPluginsListTable, action: &str, plugin: &str) -> RfResult<()> {
    match action {
        "activate" => {
            if !can_id_str(ctx, "activate_plugin", plugin) {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to activate this plugin.")));
            }
            check_admin_referer(ctx, &format!("activate-plugin_{plugin}"), "_wpnonce")?;
            let err_url = self_admin_url(ctx, &format!("plugins.php?error=true&plugin={}", rf_core::util::urlencode(plugin)));
            if let Err(e) = activate_plugin(ctx, plugin, &err_url, false)? {
                if e.get_error_code() == "unexpected_output" {
                    let n = e.get_error_data(None).map(vs).unwrap_or_default().len();
                    let redirect = self_admin_url(ctx, &format!("plugins.php?error=true&charsout={n}&plugin={}&{}", rf_core::util::urlencode(plugin), tail(ctx)));
                    let nonce = create_nonce(ctx, &format!("plugin-activation-error_{plugin}"));
                    return Err(redirect_exit(ctx, &rf_core::util::add_query_arg(&[("_error_nonce", Some(&nonce))], &redirect)));
                }
                return Err(rf_auth::die::wp_die(ctx, e, "", rf_auth::die::DieArgs::default()));
            }
            remove_recently_activated(ctx, &[plugin.to_string()])?;
            let url = match get(ctx, "from").as_deref() {
                Some("import") => self_admin_url(ctx, &format!("import.php?import={}", dirname(plugin).replace("-importer", ""))),
                Some("press-this") => self_admin_url(ctx, "press-this.php"),
                _ => self_admin_url(ctx, &format!("plugins.php?activate=true&{}", tail(ctx))),
            };
            Err(redirect_exit(ctx, &url))
        }
        "activate-selected" => {
            if !can(ctx, "activate_plugins") {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to activate plugins for this site.")));
            }
            check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
            let plugins: Vec<String> = checked_list(ctx, true).into_iter().filter(|p| !is_plugin_active(ctx, p) && can_id_str(ctx, "activate_plugin", p)).collect();
            if plugins.is_empty() {
                return Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?{}", tail(ctx)))));
            }
            let _ = activate_plugins(ctx, &plugins, &self_admin_url(ctx, "plugins.php?error=true"), false)?;
            remove_recently_activated(ctx, &plugins)?;
            Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?activate-multi=true&{}", tail(ctx)))))
        }
        "update-selected" => {
            check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
            let plugins: Vec<String> = if let Some(p) = get(ctx, "plugins") { p.split(',').map(str::to_string).collect() } else { checked_list(ctx, true) };
            let title = __(ctx, "Update Plugins");
            rf_admin::state::set_title(ctx, &title);
            rf_admin::state::set_parent_file(ctx, "plugins.php");
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
            admin_header(ctx)?;
            e(ctx, "<div class=\"wrap\">");
            e(ctx, &format!("<h1>{}</h1>", esc_html(ctx, &title)));
            let url = self_admin_url(ctx, &format!("update.php?action=update-selected&amp;plugins={}", rf_core::util::urlencode(&plugins.join(","))));
            let url = wp_nonce_url(ctx, &url, "bulk-update-plugins");
            e(ctx, &format!("<iframe src='{url}' style='width: 100%; height:100%; min-height:850px;'></iframe>"));
            e(ctx, "</div>");
            admin_footer(ctx);
            Err(rf_admin::bootstrap::exit_with_output(ctx))
        }
        "error_scrape" => {
            if !can_id_str(ctx, "activate_plugin", plugin) {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to activate this plugin.")));
            }
            check_admin_referer(ctx, &format!("plugin-activation-error_{plugin}"), "_wpnonce")?;
            if let Err(e) = validate_plugin(ctx, plugin) {
                return Err(rf_auth::die::wp_die(ctx, e, "", rf_auth::die::DieArgs::default()));
            }
            do_action(ctx, &format!("activate_{plugin}"), &[json!(false)]);
            Err(rf_admin::bootstrap::exit_with_output(ctx))
        }
        "deactivate" => {
            if !can_id_str(ctx, "deactivate_plugin", plugin) {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to deactivate this plugin.")));
            }
            check_admin_referer(ctx, &format!("deactivate-plugin_{plugin}"), "_wpnonce")?;
            deactivate_plugins(ctx, &[plugin.to_string()], false)?;
            add_recently_activated(ctx, &[plugin.to_string()])?;
            Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?deactivate=true&{}", tail(ctx)))))
        }
        "deactivate-selected" => {
            if !can(ctx, "deactivate_plugins") {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to deactivate plugins for this site.")));
            }
            check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
            let plugins: Vec<String> = checked_list(ctx, true).into_iter().filter(|p| is_plugin_active(ctx, p) && can_id_str(ctx, "deactivate_plugin", p)).collect();
            if plugins.is_empty() {
                return Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?{}", tail(ctx)))));
            }
            deactivate_plugins(ctx, &plugins, false)?;
            add_recently_activated(ctx, &plugins)?;
            Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?deactivate-multi=true&{}", tail(ctx)))))
        }
        "delete-selected" => delete_selected(ctx),
        "clear-recent-list" => {
            update_option(ctx, "recently_activated", json!([]), Some(false))?;
            Ok(())
        }
        "resume" => {
            if !can_id_str(ctx, "resume_plugin", plugin) {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to resume this plugin.")));
            }
            check_admin_referer(ctx, &format!("resume-plugin_{plugin}"), "_wpnonce")?;
            let err = resume_plugin(ctx, plugin, &self_admin_url(ctx, &format!("plugins.php?error=resuming&{}", tail(ctx))))?;
            Err(rf_auth::die::wp_die(ctx, err, "", rf_auth::die::DieArgs::default()))
        }
        "enable-auto-update" | "disable-auto-update" | "enable-auto-update-selected" | "disable-auto-update-selected" => {
            if !can(ctx, "update_plugins") || !wp_is_auto_update_enabled_for_type(ctx, "plugin") {
                return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage plugins automatic updates.")));
            }
            let mut redirect = self_admin_url(ctx, &format!("plugins.php?{}", tail(ctx)));
            if action == "enable-auto-update" || action == "disable-auto-update" {
                if plugin.is_empty() {
                    return Err(redirect_exit(ctx, &redirect));
                }
                check_admin_referer(ctx, "updates", "_wpnonce")?;
            } else {
                if checked_list(ctx, true).is_empty() {
                    return Err(redirect_exit(ctx, &redirect));
                }
                check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
            }
            let mut auto = php_entries(&get_site_option(ctx, "auto_update_plugins", json!([])));
            match action {
                "enable-auto-update" => {
                    entries_push(&mut auto, json!(plugin));
                    auto = entries_unique(auto);
                    redirect = rf_core::util::add_query_arg(&[("enabled-auto-update", Some("true"))], &redirect);
                }
                "disable-auto-update" => {
                    auto.retain(|(_, x)| vs(x) != plugin);
                    redirect = rf_core::util::add_query_arg(&[("disabled-auto-update", Some("true"))], &redirect);
                }
                _ => {
                    let plugins = checked_list(ctx, true);
                    let (new, arg) = if action == "enable-auto-update-selected" {
                        (entries_unique(entries_merge(&auto, &plugins)), "enabled-auto-update-multi")
                    } else {
                        (auto.iter().filter(|(_, x)| !plugins.contains(&vs(x))).cloned().collect(), "disabled-auto-update-multi")
                    };
                    if entries_loose_eq(&new, &auto) {
                        return Err(redirect_exit(ctx, &redirect));
                    }
                    auto = new;
                    redirect = rf_core::util::add_query_arg(&[(arg, Some("true"))], &redirect);
                }
            }
            let all = value_to_map(&apply_filters(ctx, "all_plugins", map_to_value(&get_plugins(ctx, "")), &[]));
            auto.retain(|(_, p)| all.contains_key(&vs(p)));
            update_site_option(ctx, "auto_update_plugins", php_from_entries(auto))?;
            Err(redirect_exit(ctx, &redirect))
        }
        _ => {
            if ctx.req.post.get("checked").is_some() {
                check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
                let screen = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
                let sendback = rf_auth::nonces::wp_get_referer(ctx).map(Value::String).unwrap_or(Value::Bool(false));
                let plugins = checked_list(ctx, true);
                let sendback = apply_filters(ctx, &format!("handle_bulk_actions-{screen}"), sendback, &[json!(action), json!(plugins)]);
                return Err(safe_redirect_exit(ctx, &vs(&sendback)));
            }
            Ok(())
        }
    }
}

/// `case 'delete-selected'` of plugins.php.
fn delete_selected(ctx: &Ctx) -> RfResult<()> {
    if !can(ctx, "delete_plugins") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to delete plugins for this site.")));
    }
    check_admin_referer(ctx, "bulk-plugins", "_wpnonce")?;
    let plugins = checked_list(ctx, false);
    if plugins.is_empty() {
        return Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?{}", tail(ctx)))));
    }
    let plugins: Vec<String> = plugins.into_iter().filter(|p| is_plugin_inactive(ctx, p)).collect();
    if plugins.is_empty() {
        return Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?error=true&main=true&{}", tail(ctx)))));
    }
    if plugins.iter().any(|p| validate_file(p, &[]) != 0) {
        return Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?{}", tail(ctx)))));
    }
    rf_admin::state::set_parent_file(ctx, "plugins.php");
    if !req_isset(ctx, "verify-delete") {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery");
        admin_header(ctx)?;
        e(ctx, "\t\t\t\t<div class=\"wrap\">\n\t\t\t\t");
        let mut info: IndexMap<String, PluginData> = IndexMap::new();
        for p in &plugins {
            let slug = dirname(p);
            if slug == "." {
                let mut d = get_plugin_data(ctx, &format!("{}/{p}", plugin_dir(ctx)), true, true);
                d.insert("is_uninstallable".into(), json!(is_uninstallable_plugin(ctx, p)));
                info.insert(p.clone(), d);
            } else {
                for (f, d) in get_plugins(ctx, &format!("/{slug}")) {
                    let mut d = _get_plugin_data_markup_translate(ctx, &f, d, true, true);
                    d.insert("is_uninstallable".into(), json!(is_uninstallable_plugin(ctx, p)));
                    info.insert(f, d);
                }
            }
        }
        e(ctx, "\t\t\t\t");
        if info.len() == 1 {
            e(ctx, "\t\t\t\t\t<h1>");
            e(ctx, &__(ctx, "Delete Plugin"));
            e(ctx, "</h1>\n\t\t\t\t\t\t\t\t\t\t<p>");
            e(ctx, &__(ctx, "You are about to remove the following plugin:"));
            e(ctx, "</p>\n\t\t\t\t");
        } else {
            e(ctx, "\t\t\t\t\t<h1>");
            e(ctx, &__(ctx, "Delete Plugins"));
            e(ctx, "</h1>\n\t\t\t\t\t\t\t\t\t\t<p>");
            e(ctx, &__(ctx, "You are about to remove the following plugins:"));
            e(ctx, "</p>\n\t\t\t\t");
        }
        e(ctx, "\t\t\t\t\t<ul class=\"ul-disc\">\n\t\t\t\t\t\t");
        let mut data_to_delete = false;
        for d in info.values() {
            if rf_core::php::truthy(d.get("is_uninstallable").unwrap_or(&Value::Null)) {
                e(ctx, &format!(
                    "<li>{}</li>",
                    sprintf(&__(ctx, "%1$s by %2$s (will also <strong>delete its data</strong>)"), &[&format!("<strong>{}</strong>", ds(d, "Name")), &format!("<em>{}</em>", ds(d, "AuthorName"))])
                ));
                data_to_delete = true;
            } else {
                e(ctx, &format!("<li>{}</em></li>", sprintf(&_x(ctx, "%1$s by %2$s", "plugin"), &[&format!("<strong>{}</strong>", ds(d, "Name")), &format!("<em>{}", ds(d, "AuthorName"))])));
            }
        }
        e(ctx, "\t\t\t\t\t</ul>\n\t\t\t\t<p>\n\t\t\t\t");
        e(ctx, &if data_to_delete { __(ctx, "Are you sure you want to delete these files and data?") } else { __(ctx, "Are you sure you want to delete these files?") });
        e(ctx, "\t\t\t\t</p>\n\t\t\t\t<form method=\"post\" action=\"");
        e(ctx, &esc_url(ctx, &rf_admin::state::request_uri(ctx)));
        e(ctx, "\" style=\"display:inline;\">\n\t\t\t\t\t<input type=\"hidden\" name=\"verify-delete\" value=\"1\" />\n\t\t\t\t\t<input type=\"hidden\" name=\"action\" value=\"delete-selected\" />\n\t\t\t\t\t");
        for p in &plugins {
            e(ctx, &format!("<input type=\"hidden\" name=\"checked[]\" value=\"{}\" />", esc_attr(ctx, p)));
        }
        e(ctx, "\t\t\t\t\t");
        e(ctx, &wp_nonce_field(ctx, "bulk-plugins", "_wpnonce", true));
        e(ctx, "\t\t\t\t\t");
        let label = if data_to_delete { __(ctx, "Yes, delete these files and data") } else { __(ctx, "Yes, delete these files") };
        rf_admin::template::submit_button(ctx, &label, "", "submit", false, None);
        e(ctx, "\t\t\t\t</form>\n\t\t\t\t");
        let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
        e(ctx, "\t\t\t\t<form method=\"post\" action=\"");
        if !referer.is_empty() {
            e(ctx, &esc_url(ctx, &referer));
        }
        e(ctx, "\" style=\"display:inline;\">\n\t\t\t\t\t");
        rf_admin::template::submit_button(ctx, &__(ctx, "No, return me to the plugin list"), "", "submit", false, None);
        e(ctx, "\t\t\t\t</form>\n\t\t\t\t</div>\n\t\t\t\t");
        admin_footer(ctx);
        return Err(rf_admin::bootstrap::exit_with_output(ctx));
    }
    let n = plugins.len();
    let result = delete_plugins(ctx, &plugins)?;
    let v = match result {
        Ok(b) => json!(b),
        Err(e) => e.to_value(),
    };
    update_option(ctx, &format!("plugins_delete_result_{}", current_user_id(ctx)), v, Some(false))?;
    Err(redirect_exit(ctx, &self_admin_url(ctx, &format!("plugins.php?deleted={n}&{}", tail(ctx)))))
}

use rf_core::WpError;

/// `resume_plugin( $plugin, $redirect )`: redirects to `$redirect` (overridden on success),
/// then fails: the paused-extensions storage only exists in recovery mode, which RustFolio
/// never enters, so `wp_paused_plugins()->delete()` returns false exactly like PHP outside
/// recovery mode. (PHP's sandboxed `include` of the plugin has no equivalent.)
pub fn resume_plugin(ctx: &Ctx, plugin: &str, redirect: &str) -> RfResult<WpError> {
    if !redirect.is_empty() {
        let nonce = create_nonce(ctx, &format!("plugin-resume-error_{plugin}"));
        rf_auth::redirect::wp_redirect(ctx, &rf_core::util::add_query_arg(&[("_error_nonce", Some(&nonce))], redirect), 302)?;
    }
    Ok(WpError::new("could_not_resume_plugin", __(ctx, "Could not resume the plugin.")))
}

/// `wp_plugin_update_rows()` (on `load-plugins.php`, priority 20): hooks
/// [`wp_plugin_update_row`] after the row of every plugin with an available update.
pub fn wp_plugin_update_rows(ctx: &Ctx) {
    if !can(ctx, "update_plugins") {
        return;
    }
    let plugins = rf_core::options::get_site_transient(ctx, "update_plugins");
    if let Some(Value::Object(response)) = plugins.get("response") {
        for file in response.keys().filter(|k| k.as_str() != "__class") {
            let f = file.clone();
            rf_core::hooks::add_action(ctx, &format!("after_plugin_row_{file}"), "wp_plugin_update_row", 10, move |ctx, args| {
                let data = args.get(1).cloned().unwrap_or(Value::Null);
                wp_plugin_update_row(ctx, &f, &data);
            });
        }
    }
}

/// `wp_plugin_update_row( $file, $plugin_data )`: the update notice row of a plugin.
pub fn wp_plugin_update_row(ctx: &Ctx, file: &str, plugin_data: &Value) {
    let current = rf_core::options::get_site_transient(ctx, "update_plugins");
    let Some(response) = current.get("response").and_then(|r| r.get(file)).cloned() else { return };
    let allowed = json!({
        "a": {"href": true, "title": true},
        "abbr": {"title": true},
        "acronym": {"title": true},
        "code": {},
        "em": {},
        "strong": {},
    });
    let name = vs(plugin_data.get("Name").unwrap_or(&Value::Null));
    let plugin_name = rf_formatting::kses::wp_kses(ctx, &name, rf_formatting::kses::AllowedHtml::Html(&allowed), &[]);
    let field = |k: &str| response.get(k).filter(|v| !v.is_null()).map(vs);
    let plugin_slug = field("slug").or_else(|| field("id")).unwrap_or_default();
    let details_url = if response.get("slug").is_some_and(|v| !v.is_null()) {
        self_admin_url(ctx, &format!("plugin-install.php?tab=plugin-information&plugin={plugin_slug}&section=changelog"))
    } else if let Some(u) = field("url") {
        u
    } else {
        vs(plugin_data.get("PluginURI").unwrap_or(&Value::Null))
    };
    let details_url = rf_core::util::add_query_arg(&[("TB_iframe", Some("true")), ("width", Some("600")), ("height", Some("800"))], &details_url);
    let column_count = WpPluginsListTable::new(ctx).get_column_count(ctx);
    let active_class = if is_plugin_active(ctx, file) { " active" } else { "" };
    let requires_php = field("requires_php").unwrap_or_default();
    let compatible_php = is_php_version_compatible(&requires_php);
    let notice_type = if compatible_php { "notice-warning" } else { "notice-error" };
    e(
        ctx,
        &format!(
            "<tr class=\"plugin-update-tr{active_class}\" id=\"{}\" data-slug=\"{}\" data-plugin=\"{}\"><td colspan=\"{}\" class=\"plugin-update colspanchange\"><div class=\"update-message notice inline {notice_type} notice-alt\"><p>",
            esc_attr(ctx, &format!("{plugin_slug}-update")),
            esc_attr(ctx, &plugin_slug),
            esc_attr(ctx, file),
            esc_attr(ctx, &column_count.to_string()),
        ),
    );
    let new_version = field("new_version").unwrap_or_default();
    let details_attrs = format!("class=\"thickbox open-plugin-details-modal\" aria-label=\"{}\"", esc_attr(ctx, &sprintf(&__(ctx, "View %1$s version %2$s details"), &[&plugin_name, &new_version])));
    let details = esc_url(ctx, &details_url);
    let version = esc_attr(ctx, &new_version);
    if !can(ctx, "update_plugins") {
        printf(ctx, &__(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a>."), &[&plugin_name, &details, &details_attrs, &version]);
    } else if field("package").is_none_or(|p| p.is_empty()) {
        printf(
            ctx,
            &__(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a>. <em>Automatic update is unavailable for this plugin.</em>"),
            &[&plugin_name, &details, &details_attrs, &version],
        );
    } else if compatible_php {
        let update_url = wp_nonce_url(ctx, &format!("{}{file}", self_admin_url(ctx, "update.php?action=upgrade-plugin&plugin=")), &format!("upgrade-plugin_{file}"));
        let update_attrs = format!("class=\"update-link\" aria-label=\"{}\"", esc_attr(ctx, &sprintf(&_x(ctx, "Update %s now", "plugin"), &[&plugin_name])));
        printf(
            ctx,
            &__(ctx, "There is a new version of %1$s available. <a href=\"%2$s\" %3$s>View version %4$s details</a> or <a href=\"%5$s\" %6$s>update now</a>."),
            &[&plugin_name, &details, &details_attrs, &version, &update_url, &update_attrs],
        );
    } else {
        printf(
            ctx,
            &__(ctx, "There is a new version of %1$s available, but it does not work with your version of PHP. <a href=\"%2$s\" %3$s>View version %4$s details</a> or <a href=\"%5$s\">learn more about updating PHP</a>."),
            &[&plugin_name, &details, &details_attrs, &version, &esc_url(ctx, &wp_get_update_php_url(ctx))],
        );
        let annotation = wp_get_update_php_annotation(ctx);
        if !annotation.is_empty() {
            e(ctx, &format!("<br><em>{annotation}</em>"));
        }
    }
    do_action(ctx, &format!("in_plugin_update_message-{file}"), &[plugin_data.clone(), response]);
    e(ctx, "</p></div></td></tr>");
}
