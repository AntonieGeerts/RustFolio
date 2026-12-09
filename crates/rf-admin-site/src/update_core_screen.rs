//! `wp-admin/update-core.php` (Dashboard → Updates), offline: the update offers come from
//! the `update_core` / `update_plugins` / `update_themes` transients (which the offline
//! update checks of [`crate::update_api`] never refresh from WordPress.org), and every
//! install path ends in the download failure of [`crate::upgrader`].

use crate::plugin_api::{_get_plugin_data_markup_translate, ds, get_plugins, is_php_version_compatible, is_wp_version_compatible, php_version, wp_get_update_php_annotation, wp_get_update_php_url};
use crate::plugins_screen::{add_thickbox, wp_is_auto_update_enabled_for_type};
use crate::update_api::{automatic_updater_is_disabled, wp_get_auto_update_message, wp_version_check};
use crate::upgrader::{SkinKind, Upgrader, core_upgrade, language_pack_bulk_upgrade, show_error_message, show_message};
use crate::util::*;
use rf_admin::header::version_compare;
use rf_admin::menu::{get_core_updates, wp_get_translation_updates};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, submit_button, wp_admin_notice};
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::options::{get_site_option, get_site_transient, update_site_option};
use rf_core::php::truthy;
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_l10n::l10n::get_locale;
use std::rc::Rc;

#[derive(Default)]
struct FirstPass(bool);

fn gs(v: &Value, k: &str) -> String {
    v.get(k).map(vs).unwrap_or_default()
}

fn mysql_version(ctx: &Ctx) -> String {
    ctx.db().db_version().unwrap_or_default()
}

/// `list_core_update( $update )`.
pub fn list_core_update(ctx: &Ctx, update: &Value) {
    let first_pass = !ctx.st::<FirstPass>().borrow().0;
    let wp_ver = wp_version();
    let locale = get_locale(ctx);
    let current_v = gs(update, "current");
    let up_locale = gs(update, "locale");
    let partial = update.get("packages").and_then(|p| p.get("partial")).is_some_and(truthy);
    let partial_version = gs(update, "partial_version");
    let mut version_string = format!("{current_v}&ndash;{locale}");
    if up_locale == "en_US" && locale == "en_US" {
        version_string = current_v.clone();
    } else if up_locale == "en_US" && partial && wp_ver == partial_version {
        if get_core_updates(ctx, true, false).is_some_and(|u| u.len() == 1) {
            version_string = current_v.clone();
        }
    } else if up_locale == "en_US" && locale != "en_US" {
        version_string = format!("{current_v}&ndash;{up_locale}");
    }
    let response = update.get("response").map(vs);
    let current = response.is_none() || response.as_deref() == Some("latest");
    let mut message = String::new();
    let mut form_action = "update-core.php?action=do-core-upgrade";
    let mut show_buttons = true;
    let mut submit = if regex::Regex::new(r"-\w+-\d+").expect("static regex").is_match(&current_v) {
        let major = regex::Regex::new(r"^\d+.\d+").expect("static regex").find(&current_v).map(|m| m.as_str().to_string()).unwrap_or_default();
        sprintf(&__(ctx, "Update to latest %s nightly"), &[&major])
    } else {
        sprintf(&__(ctx, "Update to version %s"), &[&version_string])
    };
    if response.as_deref() == Some("development") {
        message = __(ctx, "You can update to the latest nightly build manually:");
    } else if current {
        submit = sprintf(&__(ctx, "Re-install version %s"), &[&version_string]);
        form_action = "update-core.php?action=do-core-reinstall";
    } else {
        let php_v = php_version();
        let mysql_v = mysql_version(ctx);
        let php_compat = version_compare(php_v, &gs(update, "php_version")) >= 0;
        let db_dropin = std::path::Path::new(&crate::plugin_api::content_dir(ctx)).join("db.php").exists();
        let mysql_compat = db_dropin || version_compare(&mysql_v, &gs(update, "mysql_version")) >= 0;
        let version_url = sprintf(&esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/wordpress-version/version-%s/")), &[&sanitize_title(ctx, &current_v)]);
        let mut php_update_message = format!("</p><p>{}", sprintf(&__(ctx, "<a href=\"%s\">Learn more about updating PHP</a>."), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
        let annotation = wp_get_update_php_annotation(ctx);
        if !annotation.is_empty() {
            php_update_message.push_str(&format!("</p><p><em>{annotation}</em>"));
        }
        let (req_php, req_mysql) = (gs(update, "php_version"), gs(update, "mysql_version"));
        message = if !mysql_compat && !php_compat {
            sprintf(
                &__(ctx, "You cannot update because <a href=\"%1$s\">WordPress %2$s</a> requires PHP version %3$s or higher and MySQL version %4$s or higher. You are running PHP version %5$s and MySQL version %6$s."),
                &[&version_url, &current_v, &req_php, &req_mysql, php_v, &mysql_v],
            ) + &php_update_message
        } else if !php_compat {
            sprintf(&__(ctx, "You cannot update because <a href=\"%1$s\">WordPress %2$s</a> requires PHP version %3$s or higher. You are running version %4$s."), &[&version_url, &current_v, &req_php, php_v]) + &php_update_message
        } else if !mysql_compat {
            sprintf(&__(ctx, "You cannot update because <a href=\"%1$s\">WordPress %2$s</a> requires MySQL version %3$s or higher. You are running version %4$s."), &[&version_url, &current_v, &req_mysql, &mysql_v])
        } else {
            sprintf(&__(ctx, "You can update from WordPress %1$s to <a href=\"%2$s\">WordPress %3$s</a> manually:"), &[wp_ver, &version_url, &version_string])
        };
        if !mysql_compat || !php_compat {
            show_buttons = false;
        }
    }
    e(ctx, &format!("<p>{message}</p>"));
    e(ctx, &format!("<form method=\"post\" action=\"{}\" name=\"upgrade\" class=\"upgrade\">", esc_url(ctx, form_action)));
    e(ctx, &wp_nonce_field(ctx, "upgrade-core", "_wpnonce", true));
    e(ctx, "<p>");
    e(ctx, &format!("<input name=\"version\" value=\"{}\" type=\"hidden\" />", esc_attr(ctx, &current_v)));
    e(ctx, &format!("<input name=\"locale\" value=\"{}\" type=\"hidden\" />", esc_attr(ctx, &up_locale)));
    if show_buttons {
        if first_pass {
            submit_button(ctx, &submit, if current { "" } else { "primary regular" }, "upgrade", false, None);
            ctx.st::<FirstPass>().borrow_mut().0 = true;
        } else {
            submit_button(ctx, &submit, "", "upgrade", false, None);
        }
    }
    if up_locale != "en_US" {
        if !update.get("dismissed").is_some_and(truthy) {
            submit_button(ctx, &__(ctx, "Hide this update"), "", "dismiss", false, None);
        } else {
            submit_button(ctx, &__(ctx, "Bring back this update"), "", "undismiss", false, None);
        }
    }
    e(ctx, "</p>");
    let local_package = ctx.constant("wp_local_package").map(|v| vs(&v));
    if up_locale != "en_US" && local_package.as_deref() != Some(up_locale.as_str()) {
        e(ctx, &format!("<p class=\"hint\">{}</p>", __(ctx, "This localized version contains both the translation and various other localization fixes.")));
    } else if up_locale == "en_US" && locale != "en_US" && (!partial && wp_ver == partial_version) {
        let v = if response.as_deref() != Some("development") { current_v.clone() } else { String::new() };
        e(
            ctx,
            &format!(
                "<p class=\"hint\">{}</p>",
                sprintf(&__(ctx, "You are about to install WordPress %s <strong>in English (US)</strong>. There is a chance this update will break your translation. You may prefer to wait for the localized version to be released."), &[&v])
            ),
        );
    }
    e(ctx, "</form>");
}

/// `dismissed_updates()`.
fn dismissed_updates(ctx: &Ctx) {
    let Some(dismissed) = get_core_updates(ctx, false, true).filter(|d| !d.is_empty()) else {
        return;
    };
    let show_text = esc_js(ctx, &__(ctx, "Show hidden updates"));
    let hide_text = esc_js(ctx, &__(ctx, "Hide hidden updates"));
    e(ctx, &format!("\t\t<script>\n\t\t\tjQuery( function( $ ) {{\n\t\t\t\t$( '#show-dismissed' ).on( 'click', function() {{\n\t\t\t\t\tvar isExpanded = ( 'true' === $( this ).attr( 'aria-expanded' ) );\n\n\t\t\t\t\tif ( isExpanded ) {{\n\t\t\t\t\t\t$( this ).text( '{show_text}' ).attr( 'aria-expanded', 'false' );\n\t\t\t\t\t}} else {{\n\t\t\t\t\t\t$( this ).text( '{hide_text}' ).attr( 'aria-expanded', 'true' );\n\t\t\t\t\t}}\n\n\t\t\t\t\t$( '#dismissed-updates' ).toggle( 'fast' );\n\t\t\t\t}});\n\t\t\t}});\n\t\t</script>\n\t\t"));
    e(ctx, &format!("<p class=\"hide-if-no-js\"><button type=\"button\" class=\"button\" id=\"show-dismissed\" aria-expanded=\"false\">{}</button></p>", __(ctx, "Show hidden updates")));
    e(ctx, "<ul id=\"dismissed-updates\" class=\"core-updates dismissed\">");
    for u in &dismissed {
        e(ctx, "<li>");
        list_core_update(ctx, u);
        e(ctx, "</li>");
    }
    e(ctx, "</ul>");
}

/// `core_upgrade_preamble()`.
fn core_upgrade_preamble(ctx: &Ctx) {
    let updates = get_core_updates(ctx, true, false);
    let wp_ver = wp_version();
    let is_dev = regex::Regex::new("alpha|beta|RC").expect("static regex").is_match(wp_ver);
    let first_version = updates.as_ref().and_then(|u| u.first()).and_then(|u| u.get("version")).map(vs);
    if first_version.as_deref().is_some_and(|v| version_compare(v, wp_ver) > 0) {
        e(ctx, "<h2 class=\"response\">");
        e(ctx, &__(ctx, "An updated version of WordPress is available."));
        e(ctx, "</h2>");
        let message = sprintf(
            &__(ctx, "<strong>Important:</strong> Before updating, please <a href=\"%1$s\">back up your database and files</a>. For help with updates, visit the <a href=\"%2$s\">Updating WordPress</a> documentation page."),
            &[&__(ctx, "https://developer.wordpress.org/advanced-administration/security/backup/"), &__(ctx, "https://wordpress.org/documentation/article/updating-wordpress/")],
        );
        wp_admin_notice(ctx, &message, &NoticeArgs { kind: "warning".into(), additional_classes: vec!["inline".into()], ..Default::default() });
    } else if is_dev {
        e(ctx, &format!("<h2 class=\"response\">{}</h2>", __(ctx, "You are using a development version of WordPress.")));
    } else {
        e(ctx, &format!("<h2 class=\"response\">{}</h2>", __(ctx, "You have the latest version of WordPress.")));
    }
    e(ctx, "<ul class=\"core-updates\">");
    for u in updates.iter().flatten() {
        e(ctx, "<li>");
        list_core_update(ctx, u);
        e(ctx, "</li>");
    }
    e(ctx, "</ul>");
    let list = updates.unwrap_or_default();
    if !list.is_empty() && (list.len() > 1 || gs(&list[0], "response") != "latest") {
        e(ctx, &format!("<p>{}</p>", __(ctx, "While your site is being updated, it will be in maintenance mode. As soon as your updates are complete, this mode will be deactivated.")));
    } else if list.is_empty() {
        let normalized = wp_ver.split('-').next().unwrap_or("");
        e(ctx, &format!("<p>{}</p>", sprintf(&__(ctx, "<a href=\"%1$s\">Learn more about WordPress %2$s</a>."), &[&esc_url(ctx, &self_admin_url(ctx, "about.php")), normalized])));
    }
    dismissed_updates(ctx);
}

/// `WP_Automatic_Updater::is_vcs_checkout( $context )`.
pub fn is_vcs_checkout(ctx: &Ctx, context: &str) -> bool {
    let abspath = format!("{}/", ctx.cfg().web_root.to_string_lossy().trim_end_matches('/'));
    let mut context_dirs = vec![context.trim_end_matches(['/', '\\']).to_string()];
    if context != abspath {
        context_dirs.push(abspath.clone());
    }
    let mut check_dirs: Vec<String> = Vec::new();
    for dir in context_dirs {
        let mut d = dir;
        loop {
            if !check_dirs.contains(&d) {
                check_dirs.push(d.clone());
            }
            let parent = php_dirname(&d);
            if parent == d || parent.is_empty() {
                break;
            }
            d = parent;
        }
    }
    let mut checkout = false;
    'outer: for vcs in [".svn", ".git", ".hg", ".bzr"] {
        for dir in &check_dirs {
            if std::path::Path::new(&format!("{}/{vcs}", dir.trim_end_matches(['/', '\\']))).is_dir() {
                checkout = true;
                break 'outer;
            }
        }
    }
    truthy(&apply_filters(ctx, "automatic_updates_is_vcs_checkout", json!(checkout), &[json!(context)]))
}

/// PHP `dirname()` for absolute Unix paths.
fn php_dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".into();
    }
    match t.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => t[..i].to_string(),
        None => ".".into(),
    }
}

/// `core_auto_updates_settings()`.
fn core_auto_updates_settings(ctx: &Ctx) {
    match get(ctx, "core-major-auto-updates-saved").as_deref() {
        Some("enabled") => wp_admin_notice(ctx, &__(ctx, "Automatic updates for all WordPress versions have been enabled. Thank you!"), &NoticeArgs { kind: "success".into(), dismissible: true, ..Default::default() }),
        Some("disabled") => wp_admin_notice(ctx, &__(ctx, "WordPress will only receive automatic security and maintenance releases from now on."), &NoticeArgs { kind: "success".into(), dismissible: true, ..Default::default() }),
        _ => {}
    }
    let so = |k: &str, d: &str| vs(&get_site_option(ctx, k, json!(d)));
    let mut dev = so("auto_update_core_dev", "enabled") == "enabled";
    let mut minor = so("auto_update_core_minor", "enabled") == "enabled";
    let mut major = so("auto_update_core_major", "unset") == "enabled";
    let mut can_set = true;
    if let Some(c) = ctx.constant("WP_AUTO_UPDATE_CORE") {
        let cs = vs(&c);
        if c == Value::Bool(false) || (c.is_string() && cs.is_empty()) {
            (dev, minor, major) = (false, false, false);
        } else if c == Value::Bool(true) || cs == "1" || ["beta", "rc", "development", "branch-development"].contains(&cs.as_str()) {
            (dev, minor, major) = (true, true, true);
        } else if cs == "minor" {
            (dev, minor, major) = (false, true, false);
        }
        can_set = false;
    }
    if automatic_updater_is_disabled(ctx) {
        (dev, minor, major) = (false, false, false);
        can_set = false;
    }
    if has_filter(ctx, "allow_major_auto_core_updates") {
        can_set = false;
    }
    let dev = truthy(&apply_filters(ctx, "allow_dev_auto_core_updates", json!(dev), &[]));
    let minor = truthy(&apply_filters(ctx, "allow_minor_auto_core_updates", json!(minor), &[]));
    let major = truthy(&apply_filters(ctx, "allow_major_auto_core_updates", json!(major), &[]));
    if major {
        let updates = get_core_updates(ctx, true, false);
        if updates.as_ref().and_then(|u| u.first()).and_then(|u| u.get("version")).map(vs).is_some_and(|v| version_compare(&v, wp_version()) > 0) {
            e(ctx, &format!("<p>{}</p>", wp_get_auto_update_message(ctx)));
        }
    }
    let action_url = self_admin_url(ctx, "update-core.php?action=core-major-auto-updates-settings");
    e(ctx, "\n\t<p class=\"auto-update-status\">\n\t\t");
    let abspath = format!("{}/", ctx.cfg().web_root.to_string_lossy().trim_end_matches('/'));
    if is_vcs_checkout(ctx, &abspath) {
        e(ctx, &__(ctx, "This site appears to be under version control. Automatic updates are disabled."));
    } else if major {
        e(ctx, &__(ctx, "This site is automatically kept up to date with each new version of WordPress."));
        if can_set {
            e(ctx, "<br />");
            e(
                ctx,
                &format!(
                    "<a href=\"{}\" class=\"core-auto-update-settings-link core-auto-update-settings-link-disable\">{}</a>",
                    wp_nonce_url(ctx, &rf_core::util::add_query_arg(&[("value", Some("disable"))], &action_url), "core-major-auto-updates-nonce"),
                    __(ctx, "Switch to automatic updates for maintenance and security releases only.")
                ),
            );
        }
    } else if minor {
        e(ctx, &__(ctx, "This site is automatically kept up to date with maintenance and security releases of WordPress only."));
        if can_set {
            e(ctx, "<br />");
            e(
                ctx,
                &format!(
                    "<a href=\"{}\" class=\"core-auto-update-settings-link core-auto-update-settings-link-enable\">{}</a>",
                    wp_nonce_url(ctx, &rf_core::util::add_query_arg(&[("value", Some("enable"))], &action_url), "core-major-auto-updates-nonce"),
                    __(ctx, "Enable automatic updates for all new versions of WordPress.")
                ),
            );
        }
    } else {
        e(ctx, &__(ctx, "This site will not receive automatic updates for new versions of WordPress."));
    }
    e(ctx, "\t</p>\n\n\t");
    do_action(ctx, "after_core_auto_updates_settings", &[json!({"dev": dev, "minor": minor, "major": major})]);
}

/// `get_plugin_updates()`: `(file, plugin data, update object)`.
pub fn get_plugin_updates(ctx: &Ctx) -> Vec<(String, crate::plugin_api::PluginData, Value)> {
    let current = get_site_transient(ctx, "update_plugins");
    let mut out = Vec::new();
    for (file, data) in get_plugins(ctx, "") {
        if let Some(u) = current.get("response").and_then(|r| r.get(&file)) {
            out.push((file, data, u.clone()));
        }
    }
    out
}

/// `get_theme_updates()`: `(stylesheet, theme, update array)`.
pub fn get_theme_updates(ctx: &Ctx) -> Vec<(String, Rc<rf_theme::theme::WpTheme>, Value)> {
    let current = get_site_transient(ctx, "update_themes");
    crate::plugin_api::php_entries(current.get("response").unwrap_or(&Value::Null))
        .into_iter()
        .map(|(ss, data)| {
            let t = rf_theme::themes::wp_get_theme(ctx, &ss, "");
            (ss, t, data)
        })
        .collect()
}

fn select_all(ctx: &Ctx, id: &str) -> String {
    format!("\t<tr>\n\t\t<td class=\"manage-column check-column\"><input type=\"checkbox\" id=\"{id}\" /></td>\n\t\t<td class=\"manage-column\"><label for=\"{id}\">{}</label></td>\n\t</tr>\n", __(ctx, "Select All"))
}

/// `list_plugin_updates()`.
fn list_plugin_updates(ctx: &Ctx) {
    let cur_wp_version = regex::Regex::new("-.*$").expect("static regex").replace(wp_version(), "").into_owned();
    let plugins = get_plugin_updates(ctx);
    if plugins.is_empty() {
        e(ctx, &format!("<h2>{}</h2>", __(ctx, "Plugins")));
        e(ctx, &format!("<p>{}</p>", __(ctx, "Your plugins are all up to date.")));
        return;
    }
    let core_updates = get_core_updates(ctx, true, false).unwrap_or_default();
    let core_update_version = core_updates.first().and_then(|c| {
        let resp = c.get("response").map(vs)?;
        let cur = gs(c, "current");
        if resp == "latest" || resp == "development" || version_compare(&cur, &cur_wp_version) == 0 { None } else { Some(cur) }
    });
    e(ctx, "<h2>\n\t");
    e(ctx, &format!("{} <span class=\"count\">({})</span>", __(ctx, "Plugins"), rf_core::php::value_intval(&json!(number_format_i18n(ctx, plugins.len() as i64)))));
    e(ctx, "</h2>\n<p>");
    e(ctx, &__(ctx, "The following plugins have new versions available. Check the ones you want to update and then click &#8220;Update Plugins&#8221;."));
    e(ctx, &format!("</p>\n<form method=\"post\" action=\"{}\" name=\"upgrade-plugins\" class=\"upgrade\">\n\t", esc_url(ctx, "update-core.php?action=do-plugin-upgrade")));
    e(ctx, &wp_nonce_field(ctx, "upgrade-core", "_wpnonce", true));
    e(ctx, &format!("<p><input id=\"upgrade-plugins\" class=\"button\" type=\"submit\" value=\"{}\" name=\"upgrade\" /></p>\n<table class=\"widefat updates-table\" id=\"update-plugins-table\">\n\t<thead>\n", esc_attr__(ctx, "Update Plugins")));
    e(ctx, &select_all(ctx, "plugins-select-all"));
    e(ctx, "\t</thead>\n\n\t<tbody class=\"plugins\">\n\t");
    let mut auto_updates: Vec<String> = Vec::new();
    let mut auto_update_notice = String::new();
    if wp_is_auto_update_enabled_for_type(ctx, "plugin") {
        auto_updates = crate::plugin_api::php_entries(&get_site_option(ctx, "auto_update_plugins", json!([]))).into_iter().map(|(_, v)| vs(&v)).collect();
        auto_update_notice = format!(" | {}", wp_get_auto_update_message(ctx));
    }
    for (file, data, update) in plugins {
        let pd = _get_plugin_data_markup_translate(ctx, &file, data, false, true);
        let name = ds(&pd, "Name");
        let mut icon = "<span class=\"dashicons dashicons-admin-plugins\"></span>".to_string();
        for pref in ["svg", "2x", "1x", "default"] {
            if let Some(i) = update.get("icons").and_then(|i| i.get(pref)).filter(|v| truthy(v)) {
                icon = format!("<img src=\"{}\" alt=\"\" class=\"plugin-icon\" />", esc_url(ctx, &vs(i)));
                break;
            }
        }
        let tested = update.get("tested").filter(|v| !v.is_null()).map(vs);
        let compat_line = |ver: &str| -> String {
            if tested.as_deref().is_some_and(|t| version_compare(t, ver) >= 0) {
                format!("<br />{}", sprintf(&__(ctx, "Compatibility with WordPress %s: Yes (according to its author)"), &[ver]))
            } else {
                format!("<br />{}", sprintf(&__(ctx, "Compatibility with WordPress %s: Not tested"), &[ver]))
            }
        };
        let mut compat = compat_line(&cur_wp_version);
        if let Some(cv) = &core_update_version {
            compat.push_str(&compat_line(cv));
        }
        let requires_php = update.get("requires_php").filter(|v| !v.is_null()).map(vs).unwrap_or_default();
        let compatible_php = is_php_version_compatible(&requires_php);
        if !compatible_php && can(ctx, "update_php") {
            compat.push_str(&format!("<br />{}&nbsp;", __(ctx, "This update does not work with your version of PHP.")));
            compat.push_str(&sprintf(&__(ctx, "<a href=\"%s\">Learn more about updating PHP</a>."), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
            let annotation = wp_get_update_php_annotation(ctx);
            if !annotation.is_empty() {
                compat.push_str(&format!("</p><p><em>{annotation}</em>"));
            }
        }
        let upgrade_notice = match update.get("upgrade_notice").filter(|v| !v.is_null()) {
            Some(n) => format!("<br />{}", strip_tags(&vs(n))),
            None => String::new(),
        };
        let new_version = gs(&update, "new_version");
        let details_url = self_admin_url(ctx, &format!("plugin-install.php?tab=plugin-information&plugin={}&section=changelog&TB_iframe=true&width=640&height=662", gs(&update, "slug")));
        let details = format!(
            "<a href=\"{}\" class=\"thickbox open-plugin-details-modal\" aria-label=\"{}\">{}</a>",
            esc_url(ctx, &details_url),
            esc_attr(ctx, &sprintf(&__(ctx, "View %1$s version %2$s details"), &[&name, &new_version])),
            sprintf(&__(ctx, "View version %s details."), &[&new_version])
        );
        let checkbox_id = format!("checkbox_{}", md5(&file));
        e(ctx, "\t<tr>\n\t\t<td class=\"check-column\">\n\t\t\t");
        if compatible_php {
            e(ctx, &format!("\t\t\t\t<input type=\"checkbox\" name=\"checked[]\" id=\"{checkbox_id}\" value=\"{}\" />\n\t\t\t\t<label for=\"{checkbox_id}\">\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t", esc_attr(ctx, &file)));
            printf(ctx, &__(ctx, "Select %s"), &[&name]);
            e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</label>\n\t\t\t");
        }
        e(ctx, "\t\t</td>\n\t\t<td class=\"plugin-title\"><p>\n\t\t\t");
        e(ctx, &icon);
        e(ctx, &format!("\t\t\t<strong>{name}</strong>\n\t\t\t"));
        printf(ctx, &__(ctx, "You have version %1$s installed. Update to %2$s."), &[&ds(&pd, "Version"), &new_version]);
        e(ctx, &format!(" {details}{compat}"));
        if auto_updates.contains(&file) {
            e(ctx, &auto_update_notice);
        }
        e(ctx, &upgrade_notice);
        e(ctx, "\t\t</p></td>\n\t</tr>\n\t\t\t");
    }
    e(ctx, "\t</tbody>\n\n\t<tfoot>\n");
    e(ctx, &select_all(ctx, "plugins-select-all-2"));
    e(ctx, &format!("\t</tfoot>\n</table>\n<p><input id=\"upgrade-plugins-2\" class=\"button\" type=\"submit\" value=\"{}\" name=\"upgrade\" /></p>\n</form>\n\t", esc_attr__(ctx, "Update Plugins")));
}

/// `list_theme_updates()`.
fn list_theme_updates(ctx: &Ctx) {
    let themes = get_theme_updates(ctx);
    if themes.is_empty() {
        e(ctx, &format!("<h2>{}</h2>", __(ctx, "Themes")));
        e(ctx, &format!("<p>{}</p>", __(ctx, "Your themes are all up to date.")));
        return;
    }
    e(ctx, "<h2>\n\t");
    e(ctx, &format!("{} <span class=\"count\">({})</span>", __(ctx, "Themes"), rf_core::php::value_intval(&json!(number_format_i18n(ctx, themes.len() as i64)))));
    e(ctx, "</h2>\n<p>");
    e(ctx, &__(ctx, "The following themes have new versions available. Check the ones you want to update and then click &#8220;Update Themes&#8221;."));
    e(ctx, "</p>\n<p>\n\t");
    printf(
        ctx,
        &__(ctx, "<strong>Please Note:</strong> Any customizations you have made to theme files will be lost. Please consider using <a href=\"%s\">child themes</a> for modifications."),
        &[&__(ctx, "https://developer.wordpress.org/themes/advanced-topics/child-themes/")],
    );
    e(ctx, &format!("</p>\n<form method=\"post\" action=\"{}\" name=\"upgrade-themes\" class=\"upgrade\">\n\t", esc_url(ctx, "update-core.php?action=do-theme-upgrade")));
    e(ctx, &wp_nonce_field(ctx, "upgrade-core", "_wpnonce", true));
    e(ctx, &format!("<p><input id=\"upgrade-themes\" class=\"button\" type=\"submit\" value=\"{}\" name=\"upgrade\" /></p>\n<table class=\"widefat updates-table\" id=\"update-themes-table\">\n\t<thead>\n", esc_attr__(ctx, "Update Themes")));
    e(ctx, &select_all(ctx, "themes-select-all"));
    e(ctx, "\t</thead>\n\n\t<tbody class=\"plugins\">\n\t");
    let mut auto_updates: Vec<String> = Vec::new();
    let mut auto_update_notice = String::new();
    if wp_is_auto_update_enabled_for_type(ctx, "theme") {
        auto_updates = crate::plugin_api::php_entries(&get_site_option(ctx, "auto_update_themes", json!([]))).into_iter().map(|(_, v)| vs(&v)).collect();
        auto_update_notice = format!(" | {}", wp_get_auto_update_message(ctx));
    }
    for (stylesheet, theme, update) in themes {
        let requires_wp = update.get("requires").filter(|v| !v.is_null()).map(vs).unwrap_or_default();
        let requires_php = update.get("requires_php").filter(|v| !v.is_null()).map(vs).unwrap_or_default();
        let compatible_wp = is_wp_version_compatible(&requires_wp);
        let compatible_php = is_php_version_compatible(&requires_php);
        let mut compat = String::new();
        let php_link = |c: &mut String| {
            c.push_str(&sprintf(&__(ctx, "<a href=\"%s\">Learn more about updating PHP</a>."), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
            let annotation = wp_get_update_php_annotation(ctx);
            if !annotation.is_empty() {
                c.push_str(&format!("</p><p><em>{annotation}</em>"));
            }
        };
        let core_link = || sprintf(&__(ctx, "<a href=\"%s\">Please update WordPress</a>."), &[&esc_url(ctx, &self_admin_url(ctx, "update-core.php"))]);
        if !compatible_wp && !compatible_php {
            compat.push_str(&format!("<br />{}&nbsp;", __(ctx, "This update does not work with your versions of WordPress and PHP.")));
            if can(ctx, "update_core") && can(ctx, "update_php") {
                compat.push_str(&sprintf(
                    &__(ctx, "<a href=\"%1$s\">Please update WordPress</a>, and then <a href=\"%2$s\">learn more about updating PHP</a>."),
                    &[&esc_url(ctx, &self_admin_url(ctx, "update-core.php")), &esc_url(ctx, &wp_get_update_php_url(ctx))],
                ));
                let annotation = wp_get_update_php_annotation(ctx);
                if !annotation.is_empty() {
                    compat.push_str(&format!("</p><p><em>{annotation}</em>"));
                }
            } else if can(ctx, "update_core") {
                compat.push_str(&core_link());
            } else if can(ctx, "update_php") {
                php_link(&mut compat);
            }
        } else if !compatible_wp {
            compat.push_str(&format!("<br />{}&nbsp;", __(ctx, "This update does not work with your version of WordPress.")));
            if can(ctx, "update_core") {
                compat.push_str(&core_link());
            }
        } else if !compatible_php {
            compat.push_str(&format!("<br />{}&nbsp;", __(ctx, "This update does not work with your version of PHP.")));
            if can(ctx, "update_php") {
                php_link(&mut compat);
            }
        }
        let name = vs(&theme.display(ctx, "Name", true, true));
        let checkbox_id = format!("checkbox_{}", md5(&vs(&theme.get(ctx, "Name"))));
        e(ctx, "\t<tr>\n\t\t<td class=\"check-column\">\n\t\t\t");
        if compatible_wp && compatible_php {
            e(ctx, &format!("\t\t\t\t<input type=\"checkbox\" name=\"checked[]\" id=\"{checkbox_id}\" value=\"{}\" />\n\t\t\t\t<label for=\"{checkbox_id}\">\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t", esc_attr(ctx, &stylesheet)));
            printf(ctx, &__(ctx, "Select %s"), &[&name]);
            e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</label>\n\t\t\t");
        }
        let shot = theme.get_screenshot(ctx, "uri").unwrap_or_default();
        e(
            ctx,
            &format!(
                "\t\t</td>\n\t\t<td class=\"plugin-title\"><p>\n\t\t\t<img src=\"{}\" width=\"85\" height=\"64\" class=\"updates-table-screenshot\" alt=\"\" />\n\t\t\t<strong>{name}</strong>\n\t\t\t",
                esc_url(ctx, &format!("{shot}?ver={}", vs(&theme.get(ctx, "Version"))))
            ),
        );
        printf(ctx, &__(ctx, "You have version %1$s installed. Update to %2$s."), &[&vs(&theme.display(ctx, "Version", true, true)), &gs(&update, "new_version")]);
        e(ctx, &format!(" {compat}"));
        if auto_updates.contains(&stylesheet) {
            e(ctx, &auto_update_notice);
        }
        e(ctx, "\t\t</p></td>\n\t</tr>\n\t\t\t");
    }
    e(ctx, "\t</tbody>\n\n\t<tfoot>\n");
    e(ctx, &select_all(ctx, "themes-select-all-2"));
    e(ctx, &format!("\t</tfoot>\n</table>\n<p><input id=\"upgrade-themes-2\" class=\"button\" type=\"submit\" value=\"{}\" name=\"upgrade\" /></p>\n</form>\n\t", esc_attr__(ctx, "Update Themes")));
}

/// `list_translation_updates()`.
fn list_translation_updates(ctx: &Ctx) {
    if wp_get_translation_updates(ctx).is_empty() {
        if get_locale(ctx) != "en_US" {
            e(ctx, &format!("<h2>{}</h2>", __(ctx, "Translations")));
            e(ctx, &format!("<p>{}</p>", __(ctx, "Your translations are all up to date.")));
        }
        return;
    }
    e(ctx, &format!("\t<h2>{}</h2>\n", __(ctx, "Translations")));
    e(ctx, &format!("\t<form method=\"post\" action=\"{}\" name=\"upgrade-translations\" class=\"upgrade\">\n\t\t<p>{}</p>\n\t\t", esc_url(ctx, "update-core.php?action=do-translation-upgrade"), __(ctx, "New translations are available.")));
    e(ctx, &wp_nonce_field(ctx, "upgrade-translations", "_wpnonce", true));
    e(ctx, &format!("\t\t<p><input class=\"button\" type=\"submit\" value=\"{}\" name=\"upgrade\" /></p>\n\t</form>\n\t", esc_attr__(ctx, "Update Translations")));
}

/// `find_core_update( $version, $locale )`.
pub fn find_core_update(ctx: &Ctx, version: &str, locale: &str) -> Option<Value> {
    let from_api = get_site_transient(ctx, "update_core");
    let Some(Value::Array(updates)) = from_api.get("updates") else {
        return None;
    };
    updates.iter().find(|u| gs(u, "current") == version && gs(u, "locale") == locale).cloned()
}

/// `do_core_upgrade( $reinstall )`.
fn do_core_upgrade(ctx: &Ctx, reinstall: bool) -> RfResult<()> {
    let version = post(ctx, "version").unwrap_or_default();
    let locale = post(ctx, "locale").unwrap_or_else(|| "en_US".into());
    let Some(update) = find_core_update(ctx, &version, &locale).filter(|_| post_isset(ctx, "version")) else {
        return Ok(());
    };
    e(ctx, "\t<div class=\"wrap\">\n\t<h1>");
    e(ctx, &__(ctx, "Update WordPress"));
    e(ctx, "</h1>\n\t");
    match core_upgrade(ctx, &update, reinstall)? {
        Err(err) => {
            show_error_message(ctx, &err);
            if err.get_error_code() != "up_to_date" && err.get_error_code() != "locked" {
                show_message(ctx, &__(ctx, "Installation failed."));
            }
            e(ctx, "</div>");
        }
        Ok(_) => e(ctx, "</div>"),
    }
    Ok(())
}

fn localize_counts(ctx: &Ctx) {
    rf_assets::scripts::wp_localize_script(ctx, "updates", "_wpUpdatesItemCounts", json!({"totals": rf_admin::menu::wp_get_update_data(ctx)}));
}

fn help_tabs(ctx: &Ctx) {
    let Some(screen) = get_current_screen(ctx) else {
        return;
    };
    let mut sc = screen.borrow_mut();
    let overview = format!(
        "<p>{}</p><p>{} {}</p>",
        __(ctx, "On this screen, you can update to the latest version of WordPress, as well as update your themes, plugins, and translations."),
        __(ctx, "If an update is available, you&#8127;ll see a notification appear in the Toolbar and navigation menu."),
        __(ctx, "Keeping your site updated is important for security. It also makes the internet a safer place for you and your readers.")
    );
    sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &overview));
    let mut howto = format!(
        "<p>{} {}</p><p>{}</p>",
        __(ctx, "<strong>WordPress</strong> &mdash; Updating your WordPress installation is a simple one-click procedure: just <strong>click on the &#8220;Update now&#8221; button</strong> when you are notified that a new version is available."),
        __(ctx, "In most cases, WordPress will automatically apply maintenance and security updates in the background for you."),
        __(ctx, "<strong>Themes and Plugins</strong> &mdash; To update individual themes or plugins from this screen, use the checkboxes to make your selection, then <strong>click on the appropriate &#8220;Update&#8221; button</strong>. To update all of your themes or plugins at once, you can check the box at the top of the section to select all before clicking the update button.")
    );
    if get_locale(ctx) != "en_US" {
        howto.push_str(&format!(
            "<p>{}</p>",
            __(ctx, "<strong>Translations</strong> &mdash; The files translating WordPress into your language are updated for you whenever any other updates occur. But if these files are out of date, you can <strong>click the &#8220;Update Translations&#8221;</strong> button.")
        ));
    }
    sc.add_help_tab(ctx, HelpTab::new("how-to-update", &__(ctx, "How to Update"), &howto));
    let mut sidebar_auto = String::new();
    if (can(ctx, "update_themes") && wp_is_auto_update_enabled_for_type(ctx, "theme")) || (can(ctx, "update_plugins") && wp_is_auto_update_enabled_for_type(ctx, "plugin")) {
        let t = format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "Auto-updates can be enabled or disabled for WordPress major versions and for each individual theme or plugin. Themes or plugins with auto-updates enabled will display the estimated date of the next auto-update. Auto-updates depends on the WP-Cron task scheduling system."),
            __(ctx, "Please note: Third-party themes and plugins, or custom code, may override WordPress scheduling.")
        );
        sc.add_help_tab(ctx, HelpTab::new("plugins-themes-auto-updates", &__(ctx, "Auto-updates"), &t));
        sidebar_auto = format!("<p>{}</p>", __(ctx, "<a href=\"https://wordpress.org/documentation/article/plugins-themes-auto-updates/\">Documentation on Auto-updates</a>"));
    }
    let mut sidebar_rollback = String::new();
    if can(ctx, "update_themes") || can(ctx, "update_plugins") {
        let t = format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "This feature will create a temporary backup of a plugin or theme before it is upgraded. This backup is used to restore the plugin or theme back to its previous state if there is an error during the update process."),
            __(ctx, "On systems with fewer resources, this may lead to server timeouts or resource limits being reached. If you encounter an issue during the update process, please create a support forum topic and reference <strong>Rollback</strong> in the issue title.")
        );
        sc.add_help_tab(ctx, HelpTab::new("rollback-plugins-themes", &__(ctx, "Restore Plugin or Theme"), &t));
        sidebar_rollback = format!("<p>{}</p>", __(ctx, "<a href=\"https://developer.wordpress.org/advanced-administration/wordpress/common-errors/\">Common Errors</a>"));
    }
    sc.set_help_sidebar(&format!(
        "<p><strong>{}</strong></p><p>{}</p>{sidebar_auto}<p>{}</p>{sidebar_rollback}",
        __(ctx, "For more information:"),
        __(ctx, "<a href=\"https://wordpress.org/documentation/article/dashboard-updates-screen/\">Documentation on Updating WordPress</a>"),
        __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
    ));
}

fn not_allowed(ctx: &Ctx) -> rf_core::RfError {
    die(ctx, &__(ctx, "Sorry, you are not allowed to update this site."))
}

/// `wp-admin/update-core.php`.
pub fn update_core_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    rf_assets::styles::wp_enqueue_style_handle(ctx, "plugin-install");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "plugin-install");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    add_thickbox(ctx);
    if !can(ctx, "update_core") && !can(ctx, "update_themes") && !can(ctx, "update_plugins") && !can(ctx, "update_languages") {
        return Err(not_allowed(ctx));
    }
    let mut action = get(ctx, "action").unwrap_or_else(|| "upgrade-core".into());
    let mut upgrade_error: Option<&str> = None;
    if (action == "do-theme-upgrade" || (action == "do-plugin-upgrade" && !get_isset(ctx, "plugins"))) && !post_isset(ctx, "checked") {
        upgrade_error = Some(if action == "do-theme-upgrade" { "themes" } else { "plugins" });
        action = "upgrade-core".into();
    }
    rf_admin::state::set_title(ctx, &__(ctx, "WordPress Updates"));
    rf_admin::state::set_parent_file(ctx, "index.php");
    help_tabs(ctx);
    match action.as_str() {
        "upgrade-core" => {
            wp_version_check(ctx, get(ctx, "force-check").is_some_and(|v| !v.is_empty() && v != "0"))?;
            admin_header(ctx)?;
            e(ctx, "\t<div class=\"wrap\">\n\t<h1>");
            e(ctx, &__(ctx, "WordPress Updates"));
            e(ctx, "</h1>\n\t<p>");
            e(ctx, &__(ctx, "Updates may take several minutes to complete. If there is no feedback after 5 minutes, or if there are errors please refer to the Help section above."));
            e(ctx, "</p>\n\n\t");
            match upgrade_error {
                Some("themes") if !get_theme_updates(ctx).is_empty() => {
                    wp_admin_notice(ctx, &__(ctx, "Please select one or more themes to update."), &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
                }
                Some("plugins") if !get_plugin_updates(ctx).is_empty() => {
                    wp_admin_notice(ctx, &__(ctx, "Please select one or more plugins to update."), &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
                }
                _ => {}
            }
            let current = get_site_transient(ctx, "update_core");
            let last_update_check = current.get("last_checked").filter(|_| current.is_object()).map(|t| {
                let gmt = rf_core::php::floatval(&opt(ctx, "gmt_offset"));
                rf_core::php::value_intval(t) + (gmt * 3600.0) as i64
            });
            e(ctx, "<h2 class=\"wp-current-version\">");
            printf(ctx, &__(ctx, "Current version: %s"), &[&esc_html(ctx, wp_version())]);
            e(ctx, "</h2>");
            e(ctx, "<p class=\"update-last-checked\">");
            // date_i18n( $format, false ) uses the current time.
            let ts = last_update_check.unwrap_or_else(|| rf_l10n::date::current_time_timestamp(ctx, false));
            printf(ctx, &__(ctx, "Last checked on %1$s at %2$s."), &[&rf_l10n::date::date_i18n(ctx, &__(ctx, "F j, Y"), Some(ts), false), &rf_l10n::date::date_i18n(ctx, &__(ctx, "g:i a T"), Some(ts), false)]);
            e(ctx, &format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &self_admin_url(ctx, "update-core.php?force-check=1")), __(ctx, "Check again.")));
            e(ctx, "</p>");
            if can(ctx, "update_core") {
                core_auto_updates_settings(ctx);
                core_upgrade_preamble(ctx);
            }
            if can(ctx, "update_plugins") {
                list_plugin_updates(ctx);
            }
            if can(ctx, "update_themes") {
                list_theme_updates(ctx);
            }
            if can(ctx, "update_languages") {
                list_translation_updates(ctx);
            }
            do_action(ctx, "core_upgrade_preamble", &[]);
            e(ctx, "</div>");
            localize_counts(ctx);
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "do-core-upgrade" | "do-core-reinstall" => {
            if !can(ctx, "update_core") {
                return Err(not_allowed(ctx));
            }
            check_admin_referer(ctx, "upgrade-core", "_wpnonce")?;
            if post_isset(ctx, "dismiss") || post_isset(ctx, "undismiss") {
                let version = post(ctx, "version").unwrap_or_default();
                let locale = post(ctx, "locale").unwrap_or_else(|| "en_US".into());
                if let Some(update) = find_core_update(ctx, &version, &locale).filter(|_| post_isset(ctx, "version")) {
                    let mut dismissed = get_site_option(ctx, "dismissed_update_core", Value::Bool(false));
                    let key = format!("{}|{}", gs(&update, "current"), gs(&update, "locale"));
                    let changed = if post_isset(ctx, "dismiss") {
                        if !dismissed.is_object() {
                            dismissed = json!({});
                        }
                        dismissed[&key] = json!(true);
                        true
                    } else if let Value::Object(m) = &mut dismissed {
                        m.remove(&format!("{version}|{locale}")).is_some()
                    } else {
                        false
                    };
                    if changed {
                        update_site_option(ctx, "dismissed_update_core", dismissed)?;
                    }
                    return Err(redirect_status_exit(ctx, &wp_nonce_url(ctx, "update-core.php?action=upgrade-core", "upgrade-core"), 302));
                }
            }
            admin_header(ctx)?;
            if post_isset(ctx, "upgrade") {
                do_core_upgrade(ctx, action == "do-core-reinstall")?;
            }
            localize_counts(ctx);
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "do-plugin-upgrade" | "do-theme-upgrade" => {
            let plugins = action == "do-plugin-upgrade";
            if !can(ctx, if plugins { "update_plugins" } else { "update_themes" }) {
                return Err(not_allowed(ctx));
            }
            check_admin_referer(ctx, "upgrade-core", "_wpnonce")?;
            let key = if plugins { "plugins" } else { "themes" };
            let items: Vec<String> = if let Some(g) = get(ctx, key) {
                g.split(',').map(str::to_string).collect()
            } else if post_isset(ctx, "checked") {
                req_list(ctx, "checked")
            } else {
                return Err(redirect_status_exit(ctx, &admin_url(ctx, "update-core.php"), 302));
            };
            let (bulk_action, nonce, title) = if plugins {
                ("update-selected&plugins=", "bulk-update-plugins", __(ctx, "Update Plugins"))
            } else {
                ("update-selected-themes&themes=", "bulk-update-themes", __(ctx, "Update Themes"))
            };
            let url = wp_nonce_url(ctx, &format!("update.php?action={bulk_action}{}", rf_core::util::urlencode(&items.join(","))), nonce);
            rf_admin::state::set_title(ctx, &title);
            admin_header(ctx)?;
            e(ctx, &format!("\t<div class=\"wrap\">\n\t\t<h1>{title}</h1>\n\t\t<iframe src=\"{url}\" style=\"width: 100%; height: 100%; min-height: 750px;\" frameborder=\"0\" title=\"{}\"></iframe>\n\t</div>\n\t", esc_attr__(ctx, "Update progress")));
            localize_counts(ctx);
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "do-translation-upgrade" => {
            if !can(ctx, "update_languages") {
                return Err(not_allowed(ctx));
            }
            check_admin_referer(ctx, "upgrade-translations", "_wpnonce")?;
            admin_header(ctx)?;
            let mut up = Upgrader::new(ctx, SkinKind::LanguagePack, Some(&__(ctx, "Update Translations")), "update-core.php?action=do-translation-upgrade", "upgrade-translations", "");
            language_pack_bulk_upgrade(ctx, &mut up)?;
            localize_counts(ctx);
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "core-major-auto-updates-settings" => {
            if !can(ctx, "update_core") {
                return Err(not_allowed(ctx));
            }
            let mut redirect_url = self_admin_url(ctx, "update-core.php");
            if let Some(value) = get(ctx, "value") {
                check_admin_referer(ctx, "core-major-auto-updates-nonce", "_wpnonce")?;
                if value == "enable" {
                    update_site_option(ctx, "auto_update_core_major", json!("enabled"))?;
                    redirect_url = rf_core::util::add_query_arg(&[("core-major-auto-updates-saved", Some("enabled"))], &redirect_url);
                } else if value == "disable" {
                    update_site_option(ctx, "auto_update_core_major", json!("disabled"))?;
                    redirect_url = rf_core::util::add_query_arg(&[("core-major-auto-updates-saved", Some("disabled"))], &redirect_url);
                }
            }
            Err(redirect_status_exit(ctx, &redirect_url, 302))
        }
        other => {
            do_action(ctx, &format!("update-core-custom_{other}"), &[]);
            Ok(finish(ctx))
        }
    }
}
