//! The update-related Ajax handlers of wp-admin/includes/ajax-actions.php (`updates.js`):
//! `wp_ajax_toggle_auto_updates()`, `wp_ajax_save_wporg_username()`,
//! `wp_ajax_query_themes()`, `wp_ajax_install_theme()`, `wp_ajax_update_theme()`,
//! `wp_ajax_delete_theme()`, `wp_ajax_install_plugin()`, `wp_ajax_activate_plugin()`,
//! `wp_ajax_update_plugin()`, `wp_ajax_delete_plugin()`, `wp_ajax_search_plugins()` and
//! `wp_ajax_search_install_plugins()`.
//!
//! Installs and updates run [`crate::upgrader`] with the `WP_Ajax_Upgrader_Skin` mode
//! ([`Upgrader::new_ajax`]); as on the update screens no package is ever installed, so
//! they end in the skin's errors (`Download failed. …`) or "already up to date". Filesystem
//! access is the `direct` method (`request_filesystem_credentials()` always succeeds).

use crate::plugin_api::{activate_plugin, delete_plugins, entries_push, entries_unique, get_plugin_data, get_plugins, is_plugin_active, php_entries, php_from_entries, plugin_basename, plugin_dir};
use crate::plugins_screen::{PluginsGlobals, WpPluginsListTable, wp_plugin_update_rows};
use crate::upgrader::{Upgrader, bulk_upgrade, install};
use crate::util::*;
use crate::wporg::{plugins_api, themes_api};
use rf_admin::ajax::{wp_send_json_error, wp_send_json_success};
use rf_admin::list_table::ListTable;
use rf_core::hooks::apply_filters;
use rf_core::options::{get_site_option, get_site_transient, update_site_option};
use rf_core::{Ctx, Map, RfError, RfResult, Value, json};
use rf_theme::themes::{GetThemesArgs, wp_get_theme, wp_get_themes};

fn error(ctx: &Ctx, status: Map<String, Value>) -> RfError {
    wp_send_json_error(ctx, Some(Value::Object(status)), None)
}

fn post_nonempty(ctx: &Ctx, name: &str) -> bool {
    ctx.req.post.get(name).is_some_and(rf_core::php::truthy)
}

fn post_str(ctx: &Ctx, name: &str) -> String {
    post(ctx, name).unwrap_or_default()
}

fn no_item(ctx: &Ctx, code: &str, message: &str, extra: &[&str]) -> RfError {
    let mut s = Map::new();
    s.insert("slug".into(), json!(""));
    for k in extra {
        s.insert((*k).into(), json!(""));
    }
    s.insert("errorCode".into(), json!(code));
    s.insert("errorMessage".into(), json!(__(ctx, message)));
    error(ctx, s)
}

/// `preg_replace( '/[^A-z0-9_\-]/', '', $slug )` (the `A-z` range includes `[\]^_\``).
fn theme_slug(s: &str) -> String {
    s.chars().filter(|c| matches!(c, 'A'..='z' | '0'..='9' | '-')).collect()
}

/// The `unable_to_connect_to_filesystem` branch is unreachable (direct filesystem access).
fn debug_messages(ctx: &Ctx, status: &mut Map<String, Value>, up: &Upgrader) {
    if ctx.cfg().debug() {
        status.insert("debug".into(), json!(*up.messages.borrow()));
    }
}

/// `wp_ajax_toggle_auto_updates()`.
pub fn wp_ajax_toggle_auto_updates(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    let fail = |m: &str| wp_send_json_error(ctx, Some(json!({"error": __(ctx, m)})), None);
    if !post_nonempty(ctx, "type") || !post_nonempty(ctx, "asset") || !post_nonempty(ctx, "state") {
        return Err(fail("Invalid data. No selected item."));
    }
    let asset = sanitize_text_field(ctx, &rf_core::util::urldecode(&post_str(ctx, "asset")));
    let state = post_str(ctx, "state");
    if state != "enable" && state != "disable" {
        return Err(fail("Invalid data. Unknown state."));
    }
    let (option, all_items): (&str, Vec<String>) = match post_str(ctx, "type").as_str() {
        "plugin" => {
            if !can(ctx, "update_plugins") {
                return Err(fail("Sorry, you are not allowed to modify plugins."));
            }
            let all = apply_filters(ctx, "all_plugins", crate::plugins_screen::map_to_value(&get_plugins(ctx, "")), &[]);
            ("auto_update_plugins", php_entries(&all).into_iter().map(|(k, _)| k).collect())
        }
        "theme" => {
            if !can(ctx, "update_themes") {
                return Err(fail("Sorry, you are not allowed to modify themes."));
            }
            ("auto_update_themes", wp_get_themes(ctx, &GetThemesArgs::default()).keys().cloned().collect())
        }
        _ => return Err(fail("Invalid data. Unknown type.")),
    };
    if !all_items.contains(&asset) {
        return Err(fail("Invalid data. The item does not exist."));
    }
    let mut auto_updates = php_entries(&get_site_option(ctx, option, json!([])));
    if state == "disable" {
        auto_updates.retain(|(_, v)| vs(v) != asset);
    } else {
        entries_push(&mut auto_updates, json!(asset));
        auto_updates = entries_unique(auto_updates);
    }
    auto_updates.retain(|(_, v)| all_items.contains(&vs(v)));
    update_site_option(ctx, option, php_from_entries(auto_updates))?;
    Err(wp_send_json_success(ctx, None, None))
}

/// `wp_ajax_save_wporg_username()`.
pub fn wp_ajax_save_wporg_username(ctx: &Ctx) -> RfResult<()> {
    if !can(ctx, "install_themes") && !can(ctx, "install_plugins") {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let uid = current_user_id(ctx);
    rf_auth::nonces::check_ajax_referer(ctx, &format!("save_wporg_username_{uid}"), None, true)?;
    let username = ctx.req.param_value("username").cloned().filter(rf_core::php::truthy);
    let Some(username) = username else {
        return Err(wp_send_json_error(ctx, None, None));
    };
    // update_user_meta() returns the new meta ID when it adds the row (rf-models'
    // update_metadata() returns a bool: the ID is read back).
    let ids = |ctx: &Ctx| ctx.db().get_col(&format!("SELECT umeta_id FROM {} WHERE meta_key = 'wporg_favorites' AND user_id = ?", ctx.db().usermeta()), (uid,));
    let existed = !ids(ctx)?.is_empty();
    let updated = rf_models::users::update_user_meta(ctx, uid, "wporg_favorites", username)?;
    let result = match ids(ctx)?.first() {
        Some(id) if updated && !existed => json!(rf_core::php::intval(id)),
        _ => json!(updated),
    };
    Err(wp_send_json_success(ctx, Some(result), None))
}

/// `wp_star_rating( array( 'type' => 'percent', 'echo' => false, ... ) )`.
fn wp_star_rating_percent(ctx: &Ctx, rating: &Value, number: &Value) -> String {
    let r: f64 = vs(rating).replace(',', ".").trim().parse().unwrap_or(0.0);
    let rating = (r / 10.0).round() / 2.0;
    let full = rating.floor();
    let half = (rating - full).ceil();
    let empty = 5.0 - full - half;
    let n = rf_core::php::value_intval(number);
    let title = if rf_core::php::truthy(number) {
        let format = _n(ctx, "%1$s rating based on %2$s rating", "%1$s rating based on %2$s ratings", n);
        sprintf(&format, &[&rf_l10n::number::number_format_i18n(ctx, rating, 1), &rf_l10n::number::number_format_i18n(ctx, n as f64, 0)])
    } else {
        sprintf(&__(ctx, "%s rating"), &[&rf_l10n::number::number_format_i18n(ctx, rating, 1)])
    };
    let rep = |s: &str, k: f64| s.repeat(k.max(0.0) as usize);
    format!(
        "<div class=\"star-rating\"><span class=\"screen-reader-text\">{title}</span>{}{}{}</div>",
        rep("<div class=\"star star-full\" aria-hidden=\"true\"></div>", full),
        rep("<div class=\"star star-half\" aria-hidden=\"true\"></div>", half),
        rep("<div class=\"star star-empty\" aria-hidden=\"true\"></div>", empty)
    )
}

/// `wp_ajax_query_themes()`. `$themes_allowedtags` / `$theme_field_defaults` are not set
/// in admin-ajax.php (theme-install.php is not loaded), so the descriptions go through
/// `wp_kses( $text, null )` and only `reviews_url` is requested.
pub fn wp_ajax_query_themes(ctx: &Ctx) -> RfResult<()> {
    if !can(ctx, "install_themes") {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let request = ctx.req.param_value("request").cloned().unwrap_or(Value::Null);
    let mut args = match rf_core::util::wp_parse_args(&request, &json!({"per_page": 20, "fields": {"reviews_url": true}})) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if args.get("browse").map(vs).as_deref() == Some("favorites") && !args.contains_key("user") {
        let user = rf_models::users::get_user_option(ctx, "wporg_favorites", 0);
        if rf_core::php::truthy(&user) {
            args.insert("user".into(), user);
        }
    }
    let old_filter = args.get("browse").filter(|v| !v.is_null()).map(vs).unwrap_or_else(|| "search".into());
    let args = apply_filters(ctx, &format!("install_themes_table_api_args_{old_filter}"), Value::Object(args), &[]);
    let Ok(mut api) = themes_api(ctx, "query_themes", args) else {
        return Err(wp_send_json_error(ctx, None, None));
    };
    let update_php = admin_url(ctx, "update.php?action=install-theme");
    let installed: Vec<String> = rf_theme::dirs::search_theme_directories(ctx, false).keys().filter(|k| !k.contains('/')).cloned().collect();
    let allowed = rf_formatting::kses::AllowedHtml::Context("");
    if let Some(Value::Array(themes)) = api.get_mut("themes") {
        for theme in themes.iter_mut() {
            let slug = theme.get("slug").map(vs).unwrap_or_default();
            theme["install_url"] = json!(rf_core::util::add_query_arg(&[("theme", Some(&slug)), ("_wpnonce", Some(&create_nonce(ctx, &format!("install-theme_{slug}"))))], &update_php));
            if can(ctx, "switch_themes") {
                theme["activate_url"] = json!(rf_core::util::add_query_arg(
                    &[("action", Some("activate")), ("_wpnonce", Some(&create_nonce(ctx, &format!("switch-theme_{slug}")))), ("stylesheet", Some(&slug))],
                    &admin_url(ctx, "themes.php"),
                ));
            }
            let block_theme = installed.contains(&slug) && wp_get_theme(ctx, &slug, "").is_block_theme(ctx);
            theme["block_theme"] = json!(block_theme);
            if can(ctx, "edit_theme_options") && can(ctx, "customize") {
                let customize_url = if block_theme { admin_url(ctx, "site-editor.php") } else { rf_theme::mods::wp_customize_url(ctx, &slug) };
                let ret = rf_core::util::urlencode(&rf_core::links::admin_url_scheme(ctx, "theme-install.php", "relative"));
                theme["customize_url"] = json!(rf_core::util::add_query_arg(&[("return", Some(&ret))], &customize_url));
            }
            let kses = |v: Option<&Value>| json!(rf_formatting::kses::wp_kses(ctx, &v.map(vs).unwrap_or_default(), allowed, &[]));
            theme["name"] = kses(theme.get("name"));
            theme["author"] = kses(theme.get("author").and_then(|a| a.get("display_name")));
            theme["version"] = kses(theme.get("version"));
            theme["description"] = kses(theme.get("description"));
            let num = theme.get("num_ratings").cloned().unwrap_or(Value::Null);
            theme["stars"] = json!(wp_star_rating_percent(ctx, theme.get("rating").unwrap_or(&Value::Null), &num));
            theme["num_ratings"] = json!(rf_l10n::number::number_format_i18n(ctx, rf_core::php::value_intval(&num) as f64, 0));
            let preview = theme.get("preview_url").map(vs).unwrap_or_default();
            theme["preview_url"] = json!(rf_core::links::set_url_scheme(ctx, &preview, None));
            theme["compatible_wp"] = json!(crate::plugin_api::is_wp_version_compatible(&theme.get("requires").map(vs).unwrap_or_default()));
            theme["compatible_php"] = json!(crate::plugin_api::is_php_version_compatible(&theme.get("requires_php").map(vs).unwrap_or_default()));
        }
    }
    Err(wp_send_json_success(ctx, Some(api), None))
}

/// `wp_ajax_install_theme()` / `wp_ajax_install_plugin()` up to the upgrader result (the
/// install itself always fails: see the module docs).
fn ajax_install(ctx: &Ctx, plugins: bool) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "slug") {
        return Err(if plugins { no_item(ctx, "no_plugin_specified", "No plugin specified.", &[]) } else { no_item(ctx, "no_theme_specified", "No theme specified.", &[]) });
    }
    let slug = sanitize_key(ctx, &post_str(ctx, "slug"));
    let mut status = Map::new();
    status.insert("install".into(), json!(if plugins { "plugin" } else { "theme" }));
    status.insert("slug".into(), json!(slug));
    if !can(ctx, if plugins { "install_plugins" } else { "install_themes" }) {
        let m = if plugins { "Sorry, you are not allowed to install plugins on this site." } else { "Sorry, you are not allowed to install themes on this site." };
        status.insert("errorMessage".into(), json!(__(ctx, m)));
        return Err(error(ctx, status));
    }
    let args = json!({"slug": slug, "fields": {"sections": false}});
    let api = if plugins { plugins_api(ctx, "plugin_information", args) } else { themes_api(ctx, "theme_information", args) };
    let api = match api {
        Ok(a) => a,
        Err(e) => {
            status.insert("errorMessage".into(), json!(e.get_error_message()));
            return Err(error(ctx, status));
        }
    };
    if plugins {
        status.insert("pluginName".into(), api.get("name").cloned().unwrap_or(Value::Null));
    }
    let mut up = Upgrader::new_ajax(ctx, plugins);
    let package = api.get("download_link").cloned().unwrap_or(Value::Null);
    let mut res = Ok(());
    let _ = ctx.capture(|| res = install(ctx, &mut up, &package));
    res?;
    debug_messages(ctx, &mut status, &up);
    status.insert("errorMessage".into(), json!(up.ajax_error_messages(ctx)));
    Err(error(ctx, status))
}

/// `wp_ajax_install_theme()`.
pub fn wp_ajax_install_theme(ctx: &Ctx) -> RfResult<()> {
    ajax_install(ctx, false)
}

/// `wp_ajax_install_plugin()`.
pub fn wp_ajax_install_plugin(ctx: &Ctx) -> RfResult<()> {
    ajax_install(ctx, true)
}

/// The shared tail of `wp_ajax_update_plugin()` / `wp_ajax_update_theme()`: the skin's
/// errors, else "up to date" (a successful update is never reached).
fn ajax_update_result(ctx: &Ctx, mut status: Map<String, Value>, item: &str, plugins: bool) -> RfResult<()> {
    let mut up = Upgrader::new_ajax(ctx, plugins);
    let items = [item.to_string()];
    let mut res = Ok(Vec::new());
    let _ = ctx.capture(|| res = bulk_upgrade(ctx, &mut up, &items));
    let results = res?;
    debug_messages(ctx, &mut status, &up);
    if up.ajax_errors.has_errors() {
        status.insert("errorMessage".into(), json!(up.ajax_error_messages(ctx)));
    } else if results.iter().any(|(i, ok)| i == item && *ok) {
        status.insert("errorMessage".into(), json!(up.strings.get("up_to_date").cloned().unwrap_or_default()));
    } else {
        let m = if plugins { "Plugin update failed." } else { "Theme update failed." };
        status.insert("errorMessage".into(), json!(__(ctx, m)));
    }
    Err(error(ctx, status))
}

/// `wp_ajax_update_theme()`.
pub fn wp_ajax_update_theme(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "slug") {
        return Err(no_item(ctx, "no_theme_specified", "No theme specified.", &[]));
    }
    let stylesheet = theme_slug(&post_str(ctx, "slug"));
    let mut status = Map::new();
    status.insert("update".into(), json!("theme"));
    status.insert("slug".into(), json!(stylesheet));
    status.insert("oldVersion".into(), json!(""));
    status.insert("newVersion".into(), json!(""));
    if !can(ctx, "update_themes") {
        status.insert("errorMessage".into(), json!(__(ctx, "Sorry, you are not allowed to update themes for this site.")));
        return Err(error(ctx, status));
    }
    let theme = wp_get_theme(ctx, &stylesheet, "");
    if theme.exists() {
        status.insert("oldVersion".into(), theme.get(ctx, "Version"));
    }
    if !rf_core::php::truthy(&get_site_transient(ctx, "update_themes")) {
        crate::update_api::wp_update_themes(ctx, "wp_ajax_update-theme")?;
    }
    ajax_update_result(ctx, status, &stylesheet, false)
}

/// `wp_ajax_update_plugin()`.
pub fn wp_ajax_update_plugin(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "plugin") || !post_nonempty(ctx, "slug") {
        return Err(no_item(ctx, "no_plugin_specified", "No plugin specified.", &[]));
    }
    let plugin = plugin_basename(ctx, &sanitize_text_field(ctx, &post_str(ctx, "plugin")));
    let mut status = Map::new();
    status.insert("update".into(), json!("plugin"));
    status.insert("slug".into(), json!(sanitize_key(ctx, &post_str(ctx, "slug"))));
    status.insert("oldVersion".into(), json!(""));
    status.insert("newVersion".into(), json!(""));
    if !can(ctx, "update_plugins") || validate_file(&plugin, &[]) != 0 {
        status.insert("errorMessage".into(), json!(__(ctx, "Sorry, you are not allowed to update plugins for this site.")));
        return Err(error(ctx, status));
    }
    let data = get_plugin_data(ctx, &format!("{}/{plugin}", plugin_dir(ctx)), true, true);
    status.insert("plugin".into(), json!(plugin));
    status.insert("pluginName".into(), data.get("Name").cloned().unwrap_or(json!("")));
    let version = crate::plugin_api::ds(&data, "Version");
    if !version.is_empty() && version != "0" {
        status.insert("oldVersion".into(), json!(sprintf(&__(ctx, "Version %s"), &[&version])));
    }
    crate::update_api::wp_update_plugins(ctx, "wp_ajax_update-plugin")?;
    ajax_update_result(ctx, status, &plugin, true)
}

/// `wp_ajax_delete_theme()`.
pub fn wp_ajax_delete_theme(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "slug") {
        return Err(no_item(ctx, "no_theme_specified", "No theme specified.", &[]));
    }
    let stylesheet = theme_slug(&post_str(ctx, "slug"));
    let mut status = Map::new();
    status.insert("delete".into(), json!("theme"));
    status.insert("slug".into(), json!(stylesheet));
    if !can(ctx, "delete_themes") {
        status.insert("errorMessage".into(), json!(__(ctx, "Sorry, you are not allowed to delete themes on this site.")));
        return Err(error(ctx, status));
    }
    if !wp_get_theme(ctx, &stylesheet, "").exists() {
        status.insert("errorMessage".into(), json!(__(ctx, "The requested theme does not exist.")));
        return Err(error(ctx, status));
    }
    match crate::themes_screen::delete_theme(ctx, &stylesheet)? {
        Some(Err(e)) => {
            status.insert("errorMessage".into(), json!(e.get_error_message()));
            Err(error(ctx, status))
        }
        None => {
            status.insert("errorMessage".into(), json!(__(ctx, "Theme could not be deleted.")));
            Err(error(ctx, status))
        }
        Some(Ok(())) => Err(wp_send_json_success(ctx, Some(Value::Object(status)), None)),
    }
}

/// `wp_ajax_delete_plugin()`.
pub fn wp_ajax_delete_plugin(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "slug") || !post_nonempty(ctx, "plugin") {
        return Err(no_item(ctx, "no_plugin_specified", "No plugin specified.", &[]));
    }
    let plugin = plugin_basename(ctx, &sanitize_text_field(ctx, &post_str(ctx, "plugin")));
    let mut status = Map::new();
    status.insert("delete".into(), json!("plugin"));
    status.insert("slug".into(), json!(sanitize_key(ctx, &post_str(ctx, "slug"))));
    if !can(ctx, "delete_plugins") || validate_file(&plugin, &[]) != 0 {
        status.insert("errorMessage".into(), json!(__(ctx, "Sorry, you are not allowed to delete plugins for this site.")));
        return Err(error(ctx, status));
    }
    let data = get_plugin_data(ctx, &format!("{}/{plugin}", plugin_dir(ctx)), true, true);
    status.insert("plugin".into(), json!(plugin));
    status.insert("pluginName".into(), data.get("Name").cloned().unwrap_or(json!("")));
    if is_plugin_active(ctx, &plugin) {
        status.insert("errorMessage".into(), json!(__(ctx, "You cannot delete a plugin while it is active on the main site.")));
        return Err(error(ctx, status));
    }
    match delete_plugins(ctx, std::slice::from_ref(&plugin))? {
        Err(e) => {
            status.insert("errorMessage".into(), json!(e.get_error_message()));
            Err(error(ctx, status))
        }
        Ok(false) => {
            status.insert("errorMessage".into(), json!(__(ctx, "Plugin could not be deleted.")));
            Err(error(ctx, status))
        }
        Ok(true) => Err(wp_send_json_success(ctx, Some(Value::Object(status)), None)),
    }
}

/// `wp_ajax_activate_plugin()`.
pub fn wp_ajax_activate_plugin(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    if !post_nonempty(ctx, "name") || !post_nonempty(ctx, "slug") || !post_nonempty(ctx, "plugin") {
        return Err(no_item(ctx, "no_plugin_specified", "No plugin specified.", &["pluginName", "plugin"]));
    }
    let plugin = post_str(ctx, "plugin");
    let name = post_str(ctx, "name");
    let mut status = Map::new();
    status.insert("activate".into(), json!("plugin"));
    status.insert("slug".into(), json!(post_str(ctx, "slug")));
    status.insert("pluginName".into(), json!(name));
    status.insert("plugin".into(), json!(plugin));
    if !rf_models::capabilities::current_user_can(ctx, "activate_plugin", &[json!(plugin)]) {
        status.insert("errorMessage".into(), json!(__(ctx, "Sorry, you are not allowed to activate plugins on this site.")));
        return Err(error(ctx, status));
    }
    if is_plugin_active(ctx, &plugin) {
        status.insert("errorMessage".into(), json!(sprintf(&__(ctx, "%s is already active."), &[&name])));
    }
    let mut res = Ok(Ok(()));
    let _ = ctx.capture(|| res = activate_plugin(ctx, &plugin, "", false));
    if let Err(e) = res? {
        status.insert("errorMessage".into(), json!(e.get_error_message()));
        return Err(error(ctx, status));
    }
    Err(wp_send_json_success(ctx, Some(Value::Object(status)), None))
}

/// `$_SERVER['REQUEST_URI'] = add_query_arg( array_diff_key( $_POST, [ '_ajax_nonce', 'action' ] ), network_admin_url( $page, 'relative' ) )`.
fn set_list_request_uri(ctx: &Ctx, page: &str) {
    let args: Vec<(String, Option<Value>)> = php_entries(&ctx.req.post).into_iter().filter(|(k, _)| k != "_ajax_nonce" && k != "action").map(|(k, v)| (k, Some(v))).collect();
    let refs: Vec<(&str, Option<Value>)> = args.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let uri = rf_core::util::add_query_arg_values(&refs, &rf_core::links::admin_url_scheme(ctx, page, "relative"));
    rf_admin::state::set_request_uri(ctx, &uri);
}

fn sanitized_pagenow(ctx: &Ctx) -> String {
    post(ctx, "pagenow").map(|p| sanitize_key(ctx, &p)).unwrap_or_default()
}

/// `wp_ajax_search_plugins()`.
pub fn wp_ajax_search_plugins(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    wp_plugin_update_rows(ctx);
    let pagenow = sanitized_pagenow(ctx);
    if pagenow == "plugins-network" || pagenow == "plugins" {
        rf_admin::screen::set_current_screen(ctx, &pagenow)?;
    }
    let mut table = WpPluginsListTable::new(ctx);
    if !can(ctx, "activate_plugins") {
        return Err(wp_send_json_error(ctx, Some(json!({"errorMessage": __(ctx, "Sorry, you are not allowed to manage plugins for this site.")})), None));
    }
    set_list_request_uri(ctx, "plugins.php");
    ctx.st::<PluginsGlobals>().borrow_mut().s = post_str(ctx, "s");
    table.prepare_items(ctx)?;
    let items = ctx.capture(|| table.display(ctx));
    let count = table.items.len();
    Err(wp_send_json_success(ctx, Some(json!({"count": count, "items": items})), None))
}

/// `wp_ajax_search_install_plugins()`. Only the error / empty list is rendered (plugin
/// cards are not ported, see [`crate::plugin_install_screen`]), so `count` is `0`.
pub fn wp_ajax_search_install_plugins(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "updates", None, true)?;
    let pagenow = sanitized_pagenow(ctx);
    if pagenow == "plugin-install-network" || pagenow == "plugin-install" {
        rf_admin::screen::set_current_screen(ctx, &pagenow)?;
    }
    if !can(ctx, "install_plugins") {
        return Err(wp_send_json_error(ctx, Some(json!({"errorMessage": __(ctx, "Sorry, you are not allowed to manage plugins for this site.")})), None));
    }
    set_list_request_uri(ctx, "plugin-install.php");
    let paged = ctx.req.param_value("paged").map(|p| rf_core::php::value_intval(p).abs()).unwrap_or(0).max(1);
    crate::plugin_install_screen::prepare_items(ctx, paged)?;
    let items = ctx.capture(|| crate::plugin_install_screen::display_table(ctx));
    Err(wp_send_json_success(ctx, Some(json!({"count": 0, "items": items})), None))
}

type Handler = fn(&Ctx) -> RfResult<()>;

/// Registers the handlers with rf-admin's admin-ajax.php dispatcher.
pub fn register(b: &mut rf_core::AppBuilder) {
    let ajax = &mut rf_admin::ajax::ajax_handlers_mut(b).handlers;
    let list: [(&str, Handler); 12] = [
        ("toggle-auto-updates", wp_ajax_toggle_auto_updates),
        ("save-wporg-username", wp_ajax_save_wporg_username),
        ("query-themes", wp_ajax_query_themes),
        ("install-theme", wp_ajax_install_theme),
        ("update-theme", wp_ajax_update_theme),
        ("delete-theme", wp_ajax_delete_theme),
        ("install-plugin", wp_ajax_install_plugin),
        ("activate-plugin", wp_ajax_activate_plugin),
        ("update-plugin", wp_ajax_update_plugin),
        ("delete-plugin", wp_ajax_delete_plugin),
        ("search-plugins", wp_ajax_search_plugins),
        ("search-install-plugins", wp_ajax_search_install_plugins),
    ];
    for (action, h) in list {
        ajax.insert(action.into(), std::sync::Arc::new(h));
    }
}
