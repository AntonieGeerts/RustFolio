//! `wp-admin/plugin-install.php` (Plugins → Add Plugin) with `WP_Plugin_Install_List_Table`
//! and the `install_plugins_*` default actions of wp-admin/includes/plugin-install.php.
//!
//! Offline, every directory query (`plugins_api( 'query_plugins' )`, `'hot_tags'`,
//! `'plugin_information'`) fails, so the list shows the API error notice, the popular tags
//! show the error message and the plugin-information modal dies with it. Rendering plugin
//! cards from a successful `plugins_api` answer (a `plugins_api` filter or network access)
//! is not ported: such results are shown as an empty list.

use crate::plugin_api::PluginDependencies;
use crate::plugins_screen::{add_thickbox, display_admin_notice_for_unmet_dependencies};
use crate::update_api::{wp_print_admin_notice_templates, wp_print_request_filesystem_credentials_modal};
use crate::util::*;
use crate::wporg::plugins_api;
use indexmap::IndexMap;
use rf_admin::screen::{HelpTab, get_current_screen, render_screen_reader_content};
use rf_admin::template::{NoticeArgs, get_submit_button_attrs, submit_button, wp_admin_notice};
use rf_core::hooks::{Hooks, apply_filters, current_filter, do_action};
use rf_core::{Ctx, Response, RfResult, Value, WpError, json};

/// The list table state (`$wp_list_table`, `$tab`, `$tabs`) shared with the default
/// `install_plugins_*` actions.
#[derive(Default)]
pub struct PluginInstallState {
    /// `$tab`.
    pub tab: String,
    /// `$tabs`.
    pub tabs: IndexMap<String, String>,
    /// `$wp_list_table->error`.
    pub error: Option<WpError>,
    /// Whether `prepare_items()` ran an API query.
    pub queried: bool,
}

fn state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<PluginInstallState>> {
    ctx.st::<PluginInstallState>()
}

/// `WP_Plugin_Install_List_Table::prepare_items()`.
pub(crate) fn prepare_items(ctx: &Ctx, paged: i64) -> RfResult<()> {
    let mut tab = req(ctx, "tab").filter(|t| !t.is_empty()).map(|t| sanitize_text_field(ctx, &t)).unwrap_or_default();
    let mut tabs: IndexMap<String, String> = IndexMap::new();
    if tab == "search" {
        tabs.insert("search".into(), __(ctx, "Search Results"));
    }
    if tab == "beta" || get_bloginfo(ctx, "version").contains('-') {
        tabs.insert("beta".into(), _x(ctx, "Beta Testing", "Plugin Installer"));
    }
    tabs.insert("featured".into(), _x(ctx, "Featured", "Plugin Installer"));
    tabs.insert("popular".into(), _x(ctx, "Popular", "Plugin Installer"));
    tabs.insert("recommended".into(), _x(ctx, "Recommended", "Plugin Installer"));
    tabs.insert("favorites".into(), _x(ctx, "Favorites", "Plugin Installer"));
    if can(ctx, "upload_plugins") {
        tabs.insert("upload".into(), __(ctx, "Upload Plugin"));
    }
    let tabs_v = apply_filters(ctx, "install_plugins_tabs", Value::Object(tabs.iter().map(|(k, v)| (k.clone(), json!(v))).collect()), &[]);
    let tabs: IndexMap<String, String> = crate::plugin_api::php_entries(&tabs_v).into_iter().map(|(k, v)| (k, vs(&v))).collect();
    let nonmenu = apply_filters(ctx, "install_plugins_nonmenu_tabs", json!(["plugin-information"]), &[]);
    let nonmenu: Vec<String> = crate::plugin_api::php_entries(&nonmenu).into_iter().map(|(_, v)| vs(&v)).collect();
    if tab.is_empty() || (!tabs.contains_key(&tab) && !nonmenu.contains(&tab)) {
        tab = tabs.keys().next().cloned().unwrap_or_default();
    }
    // get_installed_plugins(): the slugs known to the update_plugins transient.
    let info = rf_core::options::get_site_transient(ctx, "update_plugins");
    let mut installed: Vec<String> = Vec::new();
    for key in ["no_update", "response"] {
        for (_, p) in crate::plugin_api::php_entries(info.get(key).unwrap_or(&Value::Null)) {
            if let Some(slug) = p.get("slug").map(vs)
                && !installed.contains(&slug)
            {
                installed.push(slug);
            }
        }
    }
    let mut args = json!({"page": paged, "per_page": 36, "locale": rf_l10n::l10n::get_user_locale(ctx, 0)});
    match tab.as_str() {
        "search" => {
            let ty = req(ctx, "type").unwrap_or_else(|| "term".into());
            let term = req(ctx, "s").unwrap_or_default();
            match ty.as_str() {
                "tag" => args["tag"] = json!(rf_formatting::sanitize::sanitize_title_with_dashes(&term, "", "display")),
                "term" => args["search"] = json!(term),
                "author" => args["author"] = json!(term),
                _ => {}
            }
        }
        "featured" | "popular" | "new" | "beta" => args["browse"] = json!(tab),
        "recommended" => {
            args["browse"] = json!(tab);
            args["installed_plugins"] = json!(installed);
        }
        "favorites" => {
            let uid = current_user_id(ctx);
            let action = format!("save_wporg_username_{uid}");
            let user = match get(ctx, "_wpnonce") {
                Some(n) if rf_auth::nonces::wp_verify_nonce(ctx, &n, &action).is_some() => {
                    let user = get(ctx, "user").map(Value::String).unwrap_or_else(|| rf_models::users::get_user_option(ctx, "wporg_favorites", 0));
                    if get(ctx, "save").is_none_or(|s| rf_core::php::truthy(&json!(s))) {
                        rf_models::users::update_user_meta(ctx, uid, "wporg_favorites", user.clone())?;
                    }
                    user
                }
                _ => rf_models::users::get_user_option(ctx, "wporg_favorites", 0),
            };
            if rf_core::php::truthy(&user) {
                args["user"] = user;
            } else {
                args = Value::Bool(false);
            }
        }
        _ => args = Value::Bool(false),
    }
    let args = apply_filters(ctx, &format!("install_plugins_table_api_args_{tab}"), args, &[]);
    {
        let s = state(ctx);
        let mut s = s.borrow_mut();
        s.tab = tab.clone();
        s.tabs = tabs;
    }
    if !rf_core::php::truthy(&args) {
        return Ok(());
    }
    state(ctx).borrow_mut().queried = true;
    if let Err(e) = plugins_api(ctx, "query_plugins", args) {
        state(ctx).borrow_mut().error = Some(e);
    }
    Ok(())
}

/// `install_search_form()`.
pub fn install_search_form(ctx: &Ctx) {
    let ty = req(ctx, "type").unwrap_or_else(|| "term".into());
    let term = req(ctx, "s").map(|s| rf_core::util::urldecode(&s)).unwrap_or_default();
    e(ctx, "\t<form class=\"search-form search-plugins\" method=\"get\">\n\t\t<input type=\"hidden\" name=\"tab\" value=\"search\" />\n\t\t<label for=\"search-plugins\">");
    e(ctx, &__(ctx, "Search Plugins"));
    e(ctx, &format!("</label>\n\t\t<input type=\"search\" name=\"s\" id=\"search-plugins\" value=\"{}\" class=\"wp-filter-search\" />\n\t\t<label class=\"screen-reader-text\" for=\"typeselector\">\n\t\t\t", esc_attr(ctx, &term)));
    e(ctx, &__(ctx, "Search plugins by:"));
    e(ctx, "\t\t</label>\n\t\t<select name=\"type\" id=\"typeselector\">\n\t\t\t<option value=\"term\"");
    e(ctx, &selected("term", &ty));
    e(ctx, &format!(">{}</option>\n\t\t\t<option value=\"author\"", __(ctx, "Keyword")));
    e(ctx, &selected("author", &ty));
    e(ctx, &format!(">{}</option>\n\t\t\t<option value=\"tag\"", __(ctx, "Author")));
    e(ctx, &selected("tag", &ty));
    e(ctx, &format!(">{}</option>\n\t\t</select>\n\t\t", _x(ctx, "Tag", "Plugin Installer")));
    e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Search Plugins"), "hide-if-js", "", false, &[("id", "search-submit")]));
    e(ctx, "\t</form>\n\t");
}

/// `install_plugins_upload()`.
pub fn install_plugins_upload(ctx: &Ctx) {
    e(ctx, "<div class=\"upload-plugin\">\n\t<p class=\"install-help\">");
    e(ctx, &__(ctx, "If you have a plugin in a .zip format, you may install or update it by uploading it here."));
    e(ctx, &format!("</p>\n\t<form method=\"post\" enctype=\"multipart/form-data\" class=\"wp-upload-form\" action=\"{}\">\n\t\t", esc_url(ctx, &self_admin_url(ctx, "update.php?action=upload-plugin"))));
    e(ctx, &wp_nonce_field(ctx, "plugin-upload", "_wpnonce", true));
    e(ctx, "\t\t<label class=\"screen-reader-text\" for=\"pluginzip\">\n\t\t\t");
    e(ctx, &__(ctx, "Plugin zip file"));
    e(ctx, "\t\t</label>\n\t\t<input type=\"file\" id=\"pluginzip\" name=\"pluginzip\" accept=\".zip\" />\n\t\t");
    submit_button(ctx, &_x(ctx, "Install Now", "plugin"), "", "install-plugin-submit", false, None);
    e(ctx, "\t</form>\n</div>\n\t");
}

/// `install_plugins_favorites_form()`.
pub fn install_plugins_favorites_form(ctx: &Ctx) {
    let user = rf_models::users::get_user_option(ctx, "wporg_favorites", 0);
    let user = if rf_core::php::truthy(&user) { vs(&user) } else { String::new() };
    let action = format!("save_wporg_username_{}", current_user_id(ctx));
    e(ctx, "\t<p>");
    e(ctx, &__(ctx, "If you have marked plugins as favorites on WordPress.org, you can browse them here."));
    e(ctx, "</p>\n\t<form method=\"get\">\n\t\t<input type=\"hidden\" name=\"tab\" value=\"favorites\" />\n\t\t<p class=\"favorites-username\">\n\t\t\t<label for=\"user\">");
    e(ctx, &__(ctx, "Your WordPress.org username:"));
    e(ctx, &format!("</label>\n\t\t\t<input type=\"search\" id=\"user\" name=\"user\" value=\"{}\" />\n\t\t\t<input type=\"submit\" class=\"button\" value=\"{}\" />\n\t\t\t<input type=\"hidden\" id=\"wporg-username-nonce\" name=\"_wpnonce\" value=\"{}\" />\n\t\t</p>\n\t</form>\n\t", esc_attr(ctx, &user), esc_attr__(ctx, "Get Favorites"), esc_attr(ctx, &create_nonce(ctx, &action))));
}

/// `WP_Plugin_Install_List_Table::display_tablenav()`.
fn display_tablenav(ctx: &Ctx, which: &str) {
    if state(ctx).borrow().tab == "featured" {
        return;
    }
    let pages = format!("<div class=\"tablenav-pages no-pages\"><span class=\"displaying-num\">{}</span></div>", __(ctx, "0 items"));
    if which == "top" {
        e(ctx, &rf_auth::nonces::wp_referer_field(ctx));
        e(ctx, "\t\t\t<div class=\"tablenav top\">\n\t\t\t\t<div class=\"alignleft actions\">\n\t\t\t\t\t");
        rf_admin::header::print_action(ctx, "install_plugins_table_header", &[]);
        e(ctx, &format!("\t\t\t\t</div>\n\t\t\t\t{pages}\t\t\t\t<br class=\"clear\" />\n\t\t\t</div>\n\t\t"));
    } else {
        e(ctx, &format!("\t\t\t<div class=\"tablenav bottom\">\n\t\t\t\t{pages}\t\t\t\t<br class=\"clear\" />\n\t\t\t</div>\n\t\t\t"));
    }
}

/// `WP_Plugin_Install_List_Table::display()`.
pub(crate) fn display_table(ctx: &Ctx) {
    display_tablenav(ctx, "top");
    // get_table_classes(): `widefat` and `$this->_args['plural']`, which defaults to the
    // screen base (empty in admin-ajax.php without a current screen).
    let screen = get_current_screen(ctx);
    let plural = screen.as_ref().map(|s| s.borrow().base.clone()).unwrap_or_default();
    e(ctx, &format!("<div class=\"wp-list-table widefat {plural}\">\n\t\t"));
    if let Some(screen) = screen {
        render_screen_reader_content(ctx, &screen, "heading_list", "h2");
    }
    e(ctx, "\t<div id=\"the-list\">\n\t\t");
    e(ctx, "<tr class=\"no-items\"><td class=\"colspanchange\" colspan=\"0\">");
    let error = state(ctx).borrow().error.clone();
    match error {
        Some(err) => {
            let msg = format!("<p>{}</p><p class=\"hide-if-no-js\"><button class=\"button try-again\">{}</button></p>", err.get_error_message(), __(ctx, "Try Again"));
            wp_admin_notice(ctx, &msg, &NoticeArgs { additional_classes: vec!["inline".into(), "error".into()], paragraph_wrap: false, ..Default::default() });
            e(ctx, "\t\t");
        }
        None => e(ctx, &format!("\t\t\t<div class=\"no-plugin-results\">{}</div>\n\t\t\t", __(ctx, "No plugins found. Try a different search."))),
    }
    e(ctx, "</td></tr>\t</div>\n</div>\n\t\t");
    display_tablenav(ctx, "bottom");
}

/// `display_plugins_table()` (hooked to the list tabs; `hook` is `current_filter()`).
pub fn display_plugins_table(ctx: &Ctx, hook: &str) {
    match hook {
        "install_plugins_beta" => printf(
            ctx,
            &format!("<p>{}</p>", __(ctx, "You are using a development version of WordPress. These feature plugins are also under development. <a href=\"%s\">Learn more</a>.")),
            &["https://make.wordpress.org/core/handbook/about/release-cycle/features-as-plugins/"],
        ),
        "install_plugins_featured" => e(ctx, "<br>"),
        "install_plugins_recommended" => e(ctx, &format!("<p>{}</p>", __(ctx, "These suggestions are based on the plugins you and other users have installed."))),
        "install_plugins_favorites"
            if get(ctx, "user").is_none_or(|u| u.is_empty() || u == "0") && !rf_core::php::truthy(&rf_models::users::get_user_option(ctx, "wporg_favorites", 0)) => {
                return;
            }
        _ => {}
    }
    e(ctx, "\t<form id=\"plugin-filter\" method=\"post\">\n\t\t");
    display_table(ctx);
    e(ctx, "\t</form>\n\t");
}

/// `install_popular_tags()`.
fn install_popular_tags(ctx: &Ctx) -> Result<Value, WpError> {
    let key = md5("a:0:{}");
    let cached = rf_core::options::get_site_transient(ctx, &format!("poptags_{key}"));
    if cached != Value::Bool(false) {
        return Ok(cached);
    }
    let tags = plugins_api(ctx, "hot_tags", json!({}))?;
    let _ = rf_core::options::set_site_transient(ctx, &format!("poptags_{key}"), tags.clone(), 3 * 3600);
    Ok(tags)
}

/// `install_dashboard()`.
pub fn install_dashboard(ctx: &Ctx) {
    display_plugins_table(ctx, "install_plugins_featured");
    e(ctx, "\n\t<div class=\"plugins-popular-tags-wrapper\">\n\t<h2>");
    e(ctx, &__(ctx, "Popular tags"));
    e(ctx, "</h2>\n\t<p>");
    e(ctx, &__(ctx, "You may also browse based on the most popular tags in the Plugin Directory:"));
    e(ctx, "</p>\n\t");
    e(ctx, "<p class=\"popular-tags\">");
    match install_popular_tags(ctx) {
        Err(err) => e(ctx, err.get_error_message()),
        Ok(tags) => {
            // wp_generate_tag_cloud() of the API tags (only reachable with a cached answer).
            let mut links = Vec::new();
            for (_, t) in crate::plugin_api::php_entries(&tags) {
                let name = t.get("name").map(vs).unwrap_or_default();
                let url = self_admin_url(ctx, &format!("plugin-install.php?tab=search&type=tag&s={}", rf_core::util::urlencode(&name)));
                links.push(format!("<a href=\"{}\" class=\"tag-cloud-link\">{}</a>", esc_url(ctx, &url), esc_html(ctx, &name)));
            }
            e(ctx, &links.join("\n"));
        }
    }
    e(ctx, "</p><br class=\"clear\" /></div>");
}

/// The default `install_plugins_*` actions (wp-admin/includes/admin-filters.php).
pub fn register_hooks(h: &mut Hooks) {
    h.add_action("install_plugins_featured", "install_dashboard", 10, |ctx, _| install_dashboard(ctx));
    h.add_action("install_plugins_upload", "install_plugins_upload", 10, |ctx, _| install_plugins_upload(ctx));
    for tab in ["search", "popular", "recommended", "new", "beta", "favorites"] {
        h.add_action(&format!("install_plugins_{tab}"), "display_plugins_table", 10, |ctx, _| {
            let hook = current_filter(ctx).unwrap_or_default();
            display_plugins_table(ctx, &hook);
        });
    }
    h.add_action("install_plugins_pre_plugin-information", "install_plugin_information", 10, |ctx, _| exit_on_halt(ctx, install_plugin_information(ctx)));
}

/// PHP `wp_die()` / `exit` inside an action callback: end the request with the die page.
pub(crate) fn exit_on_halt(ctx: &Ctx, r: RfResult<()>) {
    match r {
        Ok(()) => {}
        Err(rf_core::RfError::Halt(resp)) => ctx.exit(Some(*resp)),
        Err(e) => tracing::error!("{e}"),
    }
}

/// `install_plugin_information()` (the `install_plugins_pre_plugin-information` action):
/// offline the API error is fatal.
fn install_plugin_information(ctx: &Ctx) -> RfResult<()> {
    let Some(plugin) = req(ctx, "plugin").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    match plugins_api(ctx, "plugin_information", json!({"slug": plugin})) {
        Err(err) => Err(rf_auth::die::wp_die(ctx, &err, "", rf_auth::die::DieArgs::default())),
        Ok(_) => Err(die_status(ctx, crate::upgrader::OFFLINE_MESSAGE, 500)),
    }
}

/// `wp-admin/plugin-install.php`.
pub fn plugin_install_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "install_plugins") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to install plugins on this site.")));
    }
    let pagenum = req(ctx, "paged").map(|p| rf_core::php::value_intval(&json!(p)).abs()).unwrap_or(0).max(1);
    if req(ctx, "_wp_http_referer").is_some_and(|r| !r.is_empty()) {
        let mut location = rf_core::util::remove_query_arg(&["_wp_http_referer"], &ctx.req.request_uri());
        if let Some(p) = req(ctx, "paged").filter(|p| !p.is_empty() && p != "0") {
            location = rf_core::util::add_query_arg(&[("paged", Some(&rf_core::php::value_intval(&json!(p)).to_string()))], &location);
        }
        return Err(redirect_status_exit(ctx, &location, 302));
    }
    prepare_items(ctx, pagenum)?;
    let tab = state(ctx).borrow().tab.clone();
    rf_admin::state::set_title(ctx, &__(ctx, "Add Plugins"));
    rf_admin::state::set_parent_file(ctx, "plugins.php");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "plugin-install");
    if tab != "plugin-information" {
        add_thickbox(ctx);
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    do_action(ctx, &format!("install_plugins_pre_{tab}"), &[]);
    ctx.check_exit()?;
    if tab != "upload" {
        do_action(ctx, "install_plugins_pre_upload", &[]);
    }
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        let overview = format!(
            "<p>{}</p><p>{} <span id=\"live-search-desc\" class=\"hide-if-no-js\">{}</span></p>",
            sprintf(
                &__(ctx, "Plugins hook into WordPress to extend its functionality with custom features. Plugins are developed independently from the core WordPress application by thousands of developers all over the world. All plugins in the official <a href=\"%s\">WordPress Plugin Directory</a> are compatible with the license WordPress uses."),
                &[&__(ctx, "https://wordpress.org/plugins/")]
            ),
            __(ctx, "You can find new plugins to install by searching or browsing the directory right here in your own Plugins section."),
            __(ctx, "The search results will be updated as you type.")
        );
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &overview));
        let adding = format!(
            "<p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "If you know what you are looking for, Search is your best bet. The Search screen has options to search the WordPress Plugin Directory for a particular Term, Author, or Tag. You can also search the directory by selecting popular tags. Tags in larger type mean more plugins have been labeled with that tag."),
            __(ctx, "If you just want to get an idea of what&#8217;s available, you can browse Featured and Popular plugins by using the links above the plugins list. These sections rotate regularly."),
            __(ctx, "You can also browse a user&#8217;s favorite plugins, by using the Favorites link above the plugins list and entering their WordPress.org username."),
            __(ctx, "If you want to install a plugin that you&#8217;ve downloaded elsewhere, click the Upload Plugin button above the plugins list. You will be prompted to upload the .zip package, and once uploaded, you can activate the new plugin.")
        );
        sc.add_help_tab(ctx, HelpTab::new("adding-plugins", &__(ctx, "Adding Plugins"), &adding));
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/plugins-add-new-screen/\">Documentation on Installing Plugins</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
        sc.set_screen_reader_content(ctx, &[("heading_views", &__(ctx, "Filter plugins list")), ("heading_pagination", &__(ctx, "Plugins list navigation")), ("heading_list", &__(ctx, "Plugins list"))]);
    }
    admin_header(ctx)?;
    let deps = PluginDependencies::initialize(ctx);
    display_admin_notice_for_unmet_dependencies(ctx, &deps);
    let tabs = state(ctx).borrow().tabs.clone();
    e(ctx, &format!("<div class=\"wrap {}\">\n<h1 class=\"wp-heading-inline\">\n{}</h1>\n\n", esc_attr(ctx, &format!("plugin-install-tab-{tab}")), esc_html(ctx, &__(ctx, "Add Plugins"))));
    if tabs.get("upload").is_some_and(|u| !u.is_empty()) && can(ctx, "upload_plugins") {
        let href = if tab == "upload" { self_admin_url(ctx, "plugin-install.php") } else { self_admin_url(ctx, "plugin-install.php?tab=upload") };
        e(ctx, &format!(" <a href=\"{href}\" class=\"upload-view-toggle page-title-action\"><span class=\"upload\">{}</span><span class=\"browse\">{}</span></a>", __(ctx, "Upload Plugin"), __(ctx, "Browse Plugins")));
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    if tab != "upload" {
        e(ctx, "\t<div class=\"upload-plugin-wrap\">\n\t\t");
        do_action(ctx, "install_plugins_upload", &[json!(pagenum)]);
        e(ctx, "\t</div>\n\t");
        views(ctx, &tab, &tabs);
    }
    if tab == "favorites" {
        install_plugins_favorites_form(ctx);
    }
    do_action(ctx, &format!("install_plugins_{tab}"), &[json!(pagenum)]);
    e(ctx, "\n\t<span class=\"spinner\"></span>\n</div>\n\n");
    wp_print_request_filesystem_credentials_modal(ctx);
    wp_print_admin_notice_templates(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `WP_Plugin_Install_List_Table::views()`.
fn views(ctx: &Ctx, tab: &str, tabs: &IndexMap<String, String>) {
    let links: Vec<(String, String, String, bool)> =
        tabs.iter().filter(|(k, _)| *k != "upload").map(|(k, v)| (format!("plugin-install-{k}"), self_admin_url(ctx, &format!("plugin-install.php?tab={k}")), v.clone(), k == tab)).collect();
    let views = rf_admin::list_table::get_views_links(ctx, &links);
    let screen_id = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
    let views_v = apply_filters(ctx, &format!("views_{screen_id}"), Value::Object(views.into_iter().map(|(k, v)| (k, json!(v))).collect()), &[]);
    if let Some(screen) = get_current_screen(ctx) {
        render_screen_reader_content(ctx, &screen, "heading_views", "h2");
    }
    printf(
        ctx,
        &format!("<p>{}</p>", __(ctx, "Plugins extend and expand the functionality of WordPress. You may install plugins from the <a href=\"%s\">WordPress Plugin Directory</a> right on this page, or upload a plugin in .zip format by clicking the button above.")),
        &[&__(ctx, "https://wordpress.org/plugins/")],
    );
    e(ctx, "<div class=\"wp-filter\">\n\t<ul class=\"filter-links\">\n\t\t");
    let items: Vec<String> = crate::plugin_api::php_entries(&views_v).into_iter().map(|(class, view)| format!("\t<li class='{class}'>{}", vs(&view))).collect();
    if !items.is_empty() {
        e(ctx, &format!("{}</li>\n", items.join(" </li>\n")));
    }
    e(ctx, "\t</ul>\n\n\t\t");
    if tab != "favorites" {
        install_search_form(ctx);
    }
    e(ctx, "</div>\n\t\t");
}
