//! `wp-admin/update.php`: the plugin/theme install, upload and upgrade actions, offline.
//!
//! * `install-plugin` / `install-theme` die with the `plugins_api()` / `themes_api()` error
//!   (WordPress.org is unreachable), exactly as PHP does offline.
//! * `upgrade-plugin` / `upgrade-theme` / `update-selected` / `update-selected-themes` run
//!   the upgrader up to the package download ([`crate::upgrader`]).
//! * `activate-plugin` re-activates a plugin inside the update iframe.
//! * `upload-plugin` / `upload-theme` handle the "no file" errors of
//!   `File_Upload_Upgrader`; installing an uploaded ZIP is not supported (the request dies
//!   with the same "Please select a file" message).

use crate::iframe::{iframe_footer, iframe_header};
use crate::plugin_api::activate_plugin;
use crate::upgrader::{SkinKind, Upgrader, bulk_upgrade, upgrade_item};
use crate::util::*;
use crate::wporg::{plugins_api, themes_api};
use rf_core::hooks::do_action;
use rf_core::util::{urldecode, urlencode};
use rf_core::{Ctx, Response, RfResult, json};

/// `wp_die( $wp_error )` (status 500).
fn wp_die_error(ctx: &Ctx, err: &rf_core::WpError) -> rf_core::RfError {
    die_status(ctx, err.get_error_message(), 500)
}

/// `wp-admin/update.php`.
pub fn update_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-a11y");
    if !get_isset(ctx, "action") {
        return Ok(finish(ctx));
    }
    let plugin = req(ctx, "plugin").map(|p| p.trim().to_string()).unwrap_or_default();
    let theme = req(ctx, "theme").map(|t| urldecode(&t)).unwrap_or_default();
    let action = req(ctx, "action").unwrap_or_default();
    let cant_update_plugins = || die(ctx, &__(ctx, "Sorry, you are not allowed to update plugins for this site."));
    let cant_update_themes = || die(ctx, &__(ctx, "Sorry, you are not allowed to update themes for this site."));
    match action.as_str() {
        "update-selected" | "update-selected-themes" => {
            let plugins = action == "update-selected";
            if !can(ctx, if plugins { "update_plugins" } else { "update_themes" }) {
                return Err(if plugins { cant_update_plugins() } else { cant_update_themes() });
            }
            check_admin_referer(ctx, if plugins { "bulk-update-plugins" } else { "bulk-update-themes" }, "_wpnonce")?;
            let key = if plugins { "plugins" } else { "themes" };
            let items: Vec<String> = if let Some(g) = get(ctx, key) {
                g.split(',').map(str::to_string).collect()
            } else if post_isset(ctx, "checked") {
                req_list(ctx, "checked")
            } else {
                Vec::new()
            };
            let items: Vec<String> = items.iter().map(|i| urldecode(i)).collect();
            let (url, nonce, kind) = if plugins {
                (format!("update.php?action=update-selected&amp;plugins={}", urlencode(&items.join(","))), "bulk-update-plugins", SkinKind::BulkPlugin)
            } else {
                (format!("update.php?action=update-selected-themes&amp;themes={}", urlencode(&items.join(","))), "bulk-update-themes", SkinKind::BulkTheme)
            };
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
            iframe_header(ctx, "")?;
            let mut up = Upgrader::new(ctx, kind, None, &url, nonce, "");
            bulk_upgrade(ctx, &mut up, &items)?;
            iframe_footer(ctx);
            Ok(finish(ctx))
        }
        "upgrade-plugin" | "upgrade-theme" => {
            let plugins = action == "upgrade-plugin";
            if !can(ctx, if plugins { "update_plugins" } else { "update_themes" }) {
                return Err(if plugins { cant_update_plugins() } else { cant_update_themes() });
            }
            let item = if plugins { plugin.clone() } else { theme.clone() };
            check_admin_referer(ctx, &format!("{action}_{item}"), "_wpnonce")?;
            let (title, page) = if plugins { (__(ctx, "Update Plugin"), "plugins.php") } else { (__(ctx, "Update Theme"), "themes.php") };
            rf_admin::state::set_title(ctx, &title);
            rf_admin::state::set_parent_file(ctx, page);
            rf_admin::state::set_submenu_file(ctx, page);
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
            admin_header(ctx)?;
            let (kind, url) = if plugins {
                (SkinKind::Plugin, format!("update.php?action=upgrade-plugin&plugin={}", urlencode(&item)))
            } else {
                (SkinKind::Theme, format!("update.php?action=upgrade-theme&theme={}", urlencode(&item)))
            };
            let mut up = Upgrader::new(ctx, kind, Some(&title), &url, &format!("{action}_{item}"), &item);
            upgrade_item(ctx, &mut up)?;
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "activate-plugin" => {
            if !can(ctx, "update_plugins") {
                return Err(cant_update_plugins());
            }
            check_admin_referer(ctx, &format!("activate-plugin_{plugin}"), "_wpnonce")?;
            if !get_isset(ctx, "failure") && !get_isset(ctx, "success") {
                let nonce = get(ctx, "_wpnonce").unwrap_or_default();
                let _ = rf_auth::redirect::wp_redirect(ctx, &admin_url(ctx, &format!("update.php?action=activate-plugin&failure=true&plugin={}&_wpnonce={nonce}", urlencode(&plugin))), 302);
                let _ = activate_plugin(ctx, &plugin, "", true)?;
                return Err(redirect_status_exit(ctx, &admin_url(ctx, &format!("update.php?action=activate-plugin&success=true&plugin={}&_wpnonce={nonce}", urlencode(&plugin))), 302));
            }
            iframe_header(ctx, &__(ctx, "Plugin Reactivation"))?;
            if get_isset(ctx, "success") {
                e(ctx, &format!("<p>{}</p>", __(ctx, "Plugin reactivated successfully.")));
            }
            if get_isset(ctx, "failure") {
                // PHP includes the plugin file to display its fatal error; RustFolio cannot
                // execute PHP plugins, so only the message is shown.
                e(ctx, &format!("<p>{}</p>", __(ctx, "Plugin failed to reactivate due to a fatal error.")));
            }
            iframe_footer(ctx);
            Ok(finish(ctx))
        }
        "install-plugin" | "install-theme" => {
            let plugins = action == "install-plugin";
            if !can(ctx, if plugins { "install_plugins" } else { "install_themes" }) {
                let msg = if plugins { __(ctx, "Sorry, you are not allowed to install plugins on this site.") } else { __(ctx, "Sorry, you are not allowed to install themes on this site.") };
                return Err(die(ctx, &msg));
            }
            let item = if plugins { plugin.clone() } else { theme.clone() };
            check_admin_referer(ctx, &format!("{action}_{item}"), "_wpnonce")?;
            let api = if plugins {
                plugins_api(ctx, "plugin_information", json!({"slug": item, "fields": {"sections": false}}))
            } else {
                themes_api(ctx, "theme_information", json!({"slug": item, "fields": {"sections": false, "tags": false}}))
            };
            match api {
                Err(err) => Err(wp_die_error(ctx, &err)),
                Ok(_) => {
                    // A reachable API would lead to the package download; RustFolio does not
                    // install packages.
                    Err(wp_die_error(ctx, &rf_core::WpError::new("download_failed", crate::upgrader::OFFLINE_MESSAGE)))
                }
            }
        }
        "upload-plugin" | "upload-theme" => {
            let plugins = action == "upload-plugin";
            if !can(ctx, if plugins { "upload_plugins" } else { "upload_themes" }) {
                let msg = if plugins { __(ctx, "Sorry, you are not allowed to install plugins on this site.") } else { __(ctx, "Sorry, you are not allowed to install themes on this site.") };
                return Err(die(ctx, &msg));
            }
            check_admin_referer(ctx, if plugins { "plugin-upload" } else { "theme-upload" }, "_wpnonce")?;
            // File_Upload_Upgrader without an uploaded file (and without a `package`
            // attachment): "Please select a file".
            Err(die(ctx, &__(ctx, "Please select a file")))
        }
        "upload-plugin-cancel-overwrite" | "upload-theme-cancel-overwrite" => {
            let plugins = action == "upload-plugin-cancel-overwrite";
            if !can(ctx, if plugins { "upload_plugins" } else { "upload_themes" }) {
                let msg = if plugins { __(ctx, "Sorry, you are not allowed to install plugins on this site.") } else { __(ctx, "Sorry, you are not allowed to install themes on this site.") };
                return Err(die(ctx, &msg));
            }
            check_admin_referer(ctx, if plugins { "plugin-upload-cancel-overwrite" } else { "theme-upload-cancel-overwrite" }, "_wpnonce")?;
            let pkg = req_int(ctx, "package");
            if pkg > 0 && rf_models::posts::get_post(ctx, pkg as u64)?.is_some() {
                // File_Upload_Upgrader::cleanup(): delete the uploaded package attachment.
                rf_models::attachments::wp_delete_attachment(ctx, pkg as u64, false)?;
            }
            Err(redirect_status_exit(ctx, &self_admin_url(ctx, if plugins { "plugin-install.php" } else { "theme-install.php" }), 302))
        }
        other => {
            do_action(ctx, &format!("update-custom_{other}"), &[]);
            Ok(finish(ctx))
        }
    }
}
