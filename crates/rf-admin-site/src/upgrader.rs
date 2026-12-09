//! The offline half of the upgrader classes (`WP_Upgrader`, `Plugin_Upgrader`,
//! `Theme_Upgrader`, `Core_Upgrader`, `Language_Pack_Upgrader`) and their skins
//! (`WP_Upgrader_Skin`, `Plugin_Upgrader_Skin`, `Theme_Upgrader_Skin`,
//! `Bulk_Plugin_Upgrader_Skin`, `Bulk_Theme_Upgrader_Skin`, `Language_Pack_Upgrader_Skin`).
//!
//! RustFolio never installs packages: every path runs exactly like WordPress up to the
//! package download (`download_url()` through rf-core's HTTP API, so
//! `WP_HTTP_BLOCK_EXTERNAL` / `pre_http_request` behave as in PHP). When the download is
//! blocked or fails, the output is WordPress' byte for byte; when the package server answers,
//! the download is reported as failed with "RustFolio does not install update packages."
//! The filesystem is always the `direct` method (no credentials form) and maintenance mode
//! (`.maintenance`) is not written since no files are replaced.

use crate::plugin_api::{dirname, get_plugin_data, is_php_version_compatible, is_plugin_active, is_wp_version_compatible, plugin_dir, wp_clean_plugins_cache};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::http_api::{HttpArgs, wp_safe_remote_request};
use rf_core::options::{get_option, get_site_transient, update_option};
use rf_core::{Ctx, RfResult, Value, WpError, json};

/// `show_message( $message )` for a string.
pub fn show_message(ctx: &Ctx, message: &str) {
    e(ctx, &format!("<p>{message}</p>\n"));
}

/// `show_message( $wp_error )`.
pub fn show_error_message(ctx: &Ctx, err: &WpError) {
    let msg = match err.get_error_data(None).filter(|d| d.is_string() && truthy_str(d)) {
        Some(d) => format!("{}: {}", err.get_error_message(), vs(d)),
        None => err.get_error_message().to_string(),
    };
    show_message(ctx, &msg);
}

fn truthy_str(v: &Value) -> bool {
    rf_core::php::truthy(v)
}

/// The skin result (`$skin->result`).
#[derive(Clone, Debug, PartialEq)]
pub enum SkinResult {
    /// `false` / unset.
    False,
    /// `true` (or any successful value).
    True,
    /// The string `'up_to_date'`.
    UpToDate,
    /// A `WP_Error`.
    Error,
}

impl SkinResult {
    fn truthy(&self) -> bool {
        !matches!(self, SkinResult::False)
    }
}

/// Which skin class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkinKind {
    /// `WP_Upgrader_Skin` (core updates).
    Default,
    /// `Plugin_Upgrader_Skin`.
    Plugin,
    /// `Theme_Upgrader_Skin`.
    Theme,
    /// `Bulk_Plugin_Upgrader_Skin`.
    BulkPlugin,
    /// `Bulk_Theme_Upgrader_Skin`.
    BulkTheme,
    /// `Language_Pack_Upgrader_Skin`.
    LanguagePack,
}

/// An upgrader together with its skin (the PHP objects reference each other).
pub struct Upgrader {
    /// The skin class.
    pub kind: SkinKind,
    /// `$skin->options['title']`.
    pub title: String,
    /// `$skin->options['url']`.
    pub url: String,
    /// `$skin->options['nonce']`.
    pub nonce: String,
    /// `Plugin_Upgrader_Skin::$plugin` / `Theme_Upgrader_Skin::$theme`.
    pub item: String,
    /// `Plugin_Upgrader_Skin::$plugin_active`.
    pub plugin_active: bool,
    done_header: bool,
    done_footer: bool,
    /// `$skin->result`.
    pub result: SkinResult,
    in_loop: bool,
    error: Option<String>,
    /// `$upgrader->strings`.
    pub strings: IndexMap<String, String>,
    update_current: usize,
    update_count: usize,
    /// Bulk skins: the title of the current item (`plugin_info['Title']` / theme name).
    bulk_title: String,
    /// `WP_Ajax_Upgrader_Skin`: no output; feedback and errors are collected.
    ajax: bool,
    /// `WP_Ajax_Upgrader_Skin::$errors`.
    pub ajax_errors: WpError,
    /// `Automatic_Upgrader_Skin::$messages` (`get_upgrade_messages()`).
    pub messages: std::cell::RefCell<Vec<String>>,
}

impl Upgrader {
    /// `new X_Upgrader( new Skin( $args ) )` (the skin's constructor defaults applied).
    pub fn new(ctx: &Ctx, kind: SkinKind, title: Option<&str>, url: &str, nonce: &str, item: &str) -> Upgrader {
        let title = match (title, kind) {
            (Some(t), _) => t.to_string(),
            (None, SkinKind::Plugin) => __(ctx, "Update Plugin"),
            (None, SkinKind::Theme) => __(ctx, "Update Theme"),
            (None, SkinKind::LanguagePack) => __(ctx, "Update Translations"),
            (None, _) => String::new(),
        };
        let plugin_active = kind == SkinKind::Plugin && is_plugin_active(ctx, item);
        Upgrader {
            kind,
            title,
            url: url.into(),
            nonce: nonce.into(),
            item: item.into(),
            plugin_active,
            done_header: false,
            done_footer: false,
            result: SkinResult::False,
            in_loop: false,
            error: None,
            strings: IndexMap::new(),
            update_current: 0,
            update_count: 0,
            bulk_title: String::new(),
            ajax: false,
            ajax_errors: WpError::default(),
            messages: Default::default(),
        }
    }

    /// `new Plugin_Upgrader( new WP_Ajax_Upgrader_Skin() )` (`plugins`) or
    /// `new Theme_Upgrader( new WP_Ajax_Upgrader_Skin() )`, for [`bulk_upgrade`] and
    /// [`install`].
    pub fn new_ajax(ctx: &Ctx, plugins: bool) -> Upgrader {
        let mut up = Upgrader::new(ctx, if plugins { SkinKind::BulkPlugin } else { SkinKind::BulkTheme }, Some(""), "", "", "");
        up.ajax = true;
        up
    }

    /// `WP_Ajax_Upgrader_Skin::get_error_messages()`.
    pub fn ajax_error_messages(&self, ctx: &Ctx) -> String {
        let errors = &self.ajax_errors;
        errors
            .get_error_codes()
            .into_iter()
            .map(|code| match errors.get_error_data(Some(code)).filter(|d| d.is_string() && truthy_str(d)) {
                Some(d) => format!("{} {}", errors.get_error_message_for(code), esc_html(ctx, &strip_tags(&vs(d)))),
                None => errors.get_error_message_for(code).to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// `$this->upgrader->strings[ $string ]` when not `empty()`, else `$string`.
    fn string_or(&self, key: &str) -> String {
        self.strings.get(key).filter(|v| !v.is_empty() && *v != "0").cloned().unwrap_or_else(|| key.to_string())
    }

    /// `Automatic_Upgrader_Skin::feedback()` for a string.
    fn ajax_feedback(&self, ctx: &Ctx, feedback: &str, args: &[&str]) {
        let mut s = self.string_or(feedback);
        if s.contains('%') && !args.is_empty() {
            s = sprintf(&s, args);
        }
        let s = s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'));
        let allowed = json!({"a": {"href": true}, "br": true, "em": true, "strong": true});
        let s = rf_formatting::kses::wp_kses(ctx, s, rf_formatting::kses::AllowedHtml::Html(&allowed), &[]);
        if s.is_empty() || s == "0" {
            return;
        }
        self.messages.borrow_mut().push(s);
    }

    fn is_bulk(&self) -> bool {
        !self.ajax && matches!(self.kind, SkinKind::BulkPlugin | SkinKind::BulkTheme)
    }

    fn s(&mut self, k: &str, v: String) {
        self.strings.insert(k.into(), v);
    }

    /// `WP_Upgrader::init()`: skin strings, generic strings, the temp-backup cleanup event.
    pub fn init(&mut self, ctx: &Ctx) -> RfResult<()> {
        if self.is_bulk() {
            self.s("skin_upgrade_start", __(ctx, "The update process is starting. This process may take a while on some hosts, so please be patient."));
            self.s("skin_update_failed_error", __(ctx, "An error occurred while updating %1$s: %2$s"));
            self.s("skin_update_failed", __(ctx, "The update of %s failed."));
            self.s("skin_update_successful", __(ctx, "%s updated successfully."));
            self.s("skin_upgrade_end", __(ctx, "All updates have been completed."));
            let header = if self.kind == SkinKind::BulkPlugin { __(ctx, "Updating Plugin %1$s (%2$d/%3$d)") } else { __(ctx, "Updating Theme %1$s (%2$d/%3$d)") };
            self.s("skin_before_update_header", header);
        }
        self.s("no_package", __(ctx, "Package not available."));
        self.s("download_failed", __(ctx, "Download failed."));
        self.s("maintenance_start", __(ctx, "Enabling Maintenance mode&#8230;"));
        self.s("maintenance_end", __(ctx, "Disabling Maintenance mode&#8230;"));
        if !ctx.installing() && rf_core::cron::wp_next_scheduled(ctx, "wp_delete_temp_updater_backups", &json!([]))?.is_none() {
            rf_core::cron::wp_schedule_event(ctx, &json!(ctx.time()), "weekly", "wp_delete_temp_updater_backups", &json!([]), false)?;
        }
        Ok(())
    }

    /// `upgrade_strings()` of the upgrader class matching the skin.
    pub fn upgrade_strings(&mut self, ctx: &Ctx) {
        let up_to_date = match self.kind {
            SkinKind::Plugin | SkinKind::BulkPlugin => __(ctx, "The plugin is at the latest version."),
            SkinKind::Theme | SkinKind::BulkTheme => __(ctx, "The theme is at the latest version."),
            SkinKind::Default => __(ctx, "WordPress is at the latest version."),
            SkinKind::LanguagePack => __(ctx, "Your translations are all up to date."),
        };
        self.s("up_to_date", up_to_date);
        self.s("no_package", __(ctx, "Update package not available."));
        if self.kind == SkinKind::Default {
            self.s("locked", __(ctx, "Another update is currently in progress."));
        }
        let downloading = if self.kind == SkinKind::LanguagePack { __(ctx, "Downloading translation from %s&#8230;") } else { __(ctx, "Downloading update from %s&#8230;") };
        self.s("downloading_package", sprintf(&downloading, &["<span class=\"code pre\">%s</span>"]));
    }

    /// `$skin->feedback( $feedback, ...$args )`.
    pub fn feedback(&self, ctx: &Ctx, feedback: &str, args: &[&str]) {
        if self.ajax {
            return self.ajax_feedback(ctx, feedback, args);
        }
        let mut feedback = self.strings.get(feedback).cloned().unwrap_or_else(|| feedback.to_string());
        if feedback.contains('%') && !args.is_empty() {
            let args: Vec<String> = args.iter().map(|a| esc_html(ctx, &strip_tags(a))).collect();
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            feedback = sprintf(&feedback, &refs);
        }
        if feedback.is_empty() || feedback == "0" {
            return;
        }
        if self.is_bulk() {
            if self.in_loop {
                e(ctx, &format!("{feedback}<br />\n"));
            } else {
                e(ctx, &format!("<p>{feedback}</p>\n"));
            }
        } else {
            show_message(ctx, &feedback);
        }
    }

    /// `$skin->header()`.
    pub fn header(&mut self, ctx: &Ctx) {
        // Automatic_Upgrader_Skin::header() only starts an output buffer (the Ajax
        // handlers send JSON; anything printed is discarded).
        if self.ajax || self.is_bulk() || self.done_header {
            return;
        }
        self.done_header = true;
        e(ctx, &format!("<div class=\"wrap\"><h1>{}</h1>", self.title));
    }

    /// `$skin->footer()`.
    pub fn footer(&mut self, ctx: &Ctx) {
        if self.ajax || self.is_bulk() || self.done_footer {
            return;
        }
        self.done_footer = true;
        e(ctx, "</div>");
    }

    fn error_lines(err: &WpError, ctx: &Ctx) -> Vec<String> {
        let data = err.get_error_data(None).filter(|d| d.is_string() && truthy_str(d)).map(vs);
        err.get_error_messages()
            .iter()
            .map(|m| match &data {
                Some(d) => format!("{m} {}", esc_html(ctx, &strip_tags(d))),
                None => m.to_string(),
            })
            .collect()
    }

    /// `$skin->error( $string_key )`.
    pub fn error_str(&mut self, ctx: &Ctx, key: &str) {
        if self.ajax {
            let code = format!("unknown_upgrade_error_{}", self.ajax_errors.get_error_codes().len() + 1);
            self.ajax_errors.add(code, self.string_or(key), None);
            self.feedback(ctx, key, &[]);
            return;
        }
        if self.is_bulk() {
            if let Some(s) = self.strings.get(key) {
                self.error = Some(s.clone());
            }
            e(ctx, &format!("<script>jQuery('.waiting-{}').hide();</script>", self.update_current));
            return;
        }
        if self.kind == SkinKind::LanguagePack {
            e(ctx, "<div class=\"lp-error\">");
        }
        if !self.done_header {
            self.header(ctx);
        }
        self.feedback(ctx, key, &[]);
        if self.kind == SkinKind::LanguagePack {
            e(ctx, "</div>");
        }
    }

    /// `$skin->error( $wp_error )`.
    pub fn error_wp(&mut self, ctx: &Ctx, err: &WpError) {
        let lines = Self::error_lines(err, ctx);
        if self.ajax {
            for code in err.get_error_codes() {
                self.ajax_errors.add(code, err.get_error_message_for(code), err.get_error_data(Some(code)).cloned());
            }
            for l in lines {
                self.feedback(ctx, &l, &[]);
            }
            return;
        }
        if self.is_bulk() {
            self.error = Some(lines.join(", "));
            e(ctx, &format!("<script>jQuery('.waiting-{}').hide();</script>", self.update_current));
            return;
        }
        if !self.done_header {
            self.header(ctx);
        }
        for l in lines {
            self.feedback(ctx, &l, &[]);
        }
    }

    /// `$skin->before()`.
    pub fn before(&mut self, ctx: &Ctx) {
        if self.is_bulk() {
            self.in_loop = true;
            let header = self.strings.get("skin_before_update_header").cloned().unwrap_or_default();
            let cur = self.update_current.to_string();
            let total = self.update_count.to_string();
            e(ctx, &sprintf(&format!("<h2>{header} <span class=\"spinner waiting-{cur}\"></span></h2>"), &[&self.bulk_title, &cur, &total]));
            e(ctx, &format!("<script>jQuery('.waiting-{cur}').css(\"display\", \"inline-block\");</script>"));
            e(ctx, &format!("<div class=\"update-messages hide-if-js\" id=\"progress-{cur}\"><p>"));
        }
    }

    /// `$skin->after()`.
    pub fn after(&mut self, ctx: &Ctx) {
        if self.ajax {
            return;
        }
        match self.kind {
            SkinKind::BulkPlugin | SkinKind::BulkTheme => {
                let cur = self.update_current.to_string();
                let title = self.bulk_title.clone();
                e(ctx, "</p></div>");
                if self.error.is_some() || !self.result.truthy() {
                    let msg = match &self.error {
                        Some(err) => sprintf(self.strings.get("skin_update_failed_error").map(String::as_str).unwrap_or(""), &[&title, &format!("<strong>{err}</strong>")]),
                        None => sprintf(self.strings.get("skin_update_failed").map(String::as_str).unwrap_or(""), &[&title]),
                    };
                    rf_admin::template::wp_admin_notice(ctx, &msg, &rf_admin::template::NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
                    e(ctx, &format!("<script>jQuery('#progress-{cur}').show();</script>"));
                }
                if self.result.truthy() && self.result != SkinResult::Error {
                    if self.error.is_none() {
                        e(
                            ctx,
                            &format!(
                                "<div class=\"updated js-update-details\" data-update-details=\"progress-{cur}\"><p>{} <button type=\"button\" class=\"hide-if-no-js button-link js-update-details-toggle\" aria-expanded=\"false\">{}<span class=\"dashicons dashicons-arrow-down\" aria-hidden=\"true\"></span></button></p></div>",
                                sprintf(self.strings.get("skin_update_successful").map(String::as_str).unwrap_or(""), &[&title]),
                                __(ctx, "More details.")
                            ),
                        );
                    }
                    e(ctx, &format!("<script>jQuery('.waiting-{cur}').hide();</script>"));
                }
                self.in_loop = false;
                self.error = None;
                self.decrement_update_count(ctx, if self.kind == SkinKind::BulkPlugin { "plugin" } else { "theme" });
            }
            SkinKind::Plugin => {
                // plugin_info() is false: nothing was installed.
                self.decrement_update_count(ctx, "plugin");
                let mut actions: IndexMap<String, Value> = IndexMap::new();
                actions.insert(
                    "activate_plugin".into(),
                    json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", wp_nonce_url(ctx, "plugins.php?action=activate&amp;plugin=", "activate-plugin_"), __(ctx, "Activate Plugin"))),
                );
                actions.insert("plugins_page".into(), json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", self_admin_url(ctx, "plugins.php"), __(ctx, "Go to Plugins page"))));
                if self.plugin_active || !self.result.truthy() || self.result == SkinResult::Error || !can(ctx, "activate_plugin") {
                    actions.shift_remove("activate_plugin");
                }
                let actions = apply_filters(ctx, "update_plugin_complete_actions", map_value(actions), &[json!(false)]);
                self.feedback_actions(ctx, &actions);
            }
            SkinKind::Theme => {
                self.decrement_update_count(ctx, "theme");
                let mut actions: IndexMap<String, Value> = IndexMap::new();
                actions.insert("themes_page".into(), json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", self_admin_url(ctx, "themes.php"), __(ctx, "Go to Themes page"))));
                let actions = apply_filters(ctx, "update_theme_complete_actions", map_value(actions), &[json!(self.item)]);
                self.feedback_actions(ctx, &actions);
            }
            SkinKind::LanguagePack => e(ctx, "</div>"),
            SkinKind::Default => {}
        }
    }

    fn feedback_actions(&self, ctx: &Ctx, actions: &Value) {
        let parts: Vec<String> = crate::plugin_api::php_entries(actions).into_iter().map(|(_, v)| vs(&v)).collect();
        if !parts.is_empty() {
            self.feedback(ctx, &parts.join(" | "), &[]);
        }
    }

    /// `decrement_update_count( $type )`.
    fn decrement_update_count(&self, ctx: &Ctx, kind: &str) {
        if !self.result.truthy() || self.result == SkinResult::Error || self.result == SkinResult::UpToDate {
            return;
        }
        if ctx.env().iframe_request {
            e(ctx, &format!("<script>\n\t\t\t\t\tif ( window.postMessage && JSON ) {{\n\t\t\t\t\t\twindow.parent.postMessage(\n\t\t\t\t\t\t\tJSON.stringify( {{\n\t\t\t\t\t\t\t\taction: \"decrementUpdateCount\",\n\t\t\t\t\t\t\t\tupgradeType: \"{kind}\"\n\t\t\t\t\t\t\t}} ),\n\t\t\t\t\t\t\twindow.location.protocol + \"//\" + window.location.hostname\n\t\t\t\t\t\t\t\t+ ( \"\" !== window.location.port ? \":\" + window.location.port : \"\" )\n\t\t\t\t\t\t);\n\t\t\t\t\t}}\n\t\t\t\t</script>"));
        } else {
            e(ctx, &format!("<script>\n\t\t\t\t\t(function( wp ) {{\n\t\t\t\t\t\tif ( wp && wp.updates && wp.updates.decrementCount ) {{\n\t\t\t\t\t\t\twp.updates.decrementCount( \"{kind}\" );\n\t\t\t\t\t\t}}\n\t\t\t\t\t}})( window.wp );\n\t\t\t\t</script>"));
        }
    }

    /// Bulk skins' `bulk_header()`.
    fn bulk_header(&self, ctx: &Ctx) {
        if self.ajax {
            return;
        }
        self.feedback(ctx, "skin_upgrade_start", &[]);
    }

    /// Bulk skins' `bulk_footer()`.
    fn bulk_footer(&self, ctx: &Ctx) {
        if self.ajax {
            return;
        }
        match self.kind {
            SkinKind::BulkPlugin | SkinKind::BulkTheme => {
                self.feedback(ctx, "skin_upgrade_end", &[]);
                let mut actions: IndexMap<String, Value> = IndexMap::new();
                let (page, label, hook) = if self.kind == SkinKind::BulkPlugin {
                    ("plugins_page", (self_admin_url(ctx, "plugins.php"), __(ctx, "Go to Plugins page")), "update_bulk_plugins_complete_actions")
                } else {
                    ("themes_page", (self_admin_url(ctx, "themes.php"), __(ctx, "Go to Themes page")), "update_bulk_theme_complete_actions")
                };
                actions.insert(page.into(), json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", label.0, label.1)));
                actions.insert("updates_page".into(), json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", self_admin_url(ctx, "update-core.php"), __(ctx, "Go to WordPress Updates page"))));
                let keep = if self.kind == SkinKind::BulkPlugin { can(ctx, "activate_plugins") } else { can(ctx, "switch_themes") || can(ctx, "edit_theme_options") };
                if !keep {
                    actions.shift_remove(page);
                }
                let actions = apply_filters(ctx, hook, map_value(actions), &[json!(false)]);
                self.feedback_actions(ctx, &actions);
            }
            SkinKind::LanguagePack => {
                self.decrement_update_count(ctx, "translation");
                let mut actions: IndexMap<String, Value> = IndexMap::new();
                actions.insert("updates_page".into(), json!(format!("<a href=\"{}\" target=\"_parent\">{}</a>", self_admin_url(ctx, "update-core.php"), __(ctx, "Go to WordPress Updates page"))));
                let actions = apply_filters(ctx, "update_translations_complete_actions", map_value(actions), &[]);
                self.feedback_actions(ctx, &actions);
            }
            _ => {}
        }
    }

    /// `WP_Upgrader::download_package( $package )`.
    fn download_package(&self, ctx: &Ctx, package: &str, hook_extra: &Value) -> Result<String, WpError> {
        let reply = apply_filters(ctx, "upgrader_pre_download", Value::Bool(false), &[json!(package), json!({}), hook_extra.clone()]);
        if reply != Value::Bool(false) {
            return match WpError::from_value(&reply) {
                Some(e) => Err(e),
                None => Ok(vs(&reply)),
            };
        }
        if package.is_empty() {
            return Err(WpError::new("no_package", self.strings.get("no_package").cloned().unwrap_or_default()));
        }
        self.feedback(ctx, "downloading_package", &[package]);
        match download_url(ctx, package) {
            Ok(()) => Ok(String::new()),
            Err(err) => Err(WpError::with_data("download_failed", self.strings.get("download_failed").cloned().unwrap_or_default(), json!(err.get_error_message()))),
        }
    }

    /// `WP_Upgrader::run( $options )` up to the download, which never yields an installable
    /// package. `options`: the caller's `package`, `destination`, `clear_destination`,
    /// `clear_working`, `is_multi`, `hook_extra` (defaults as in PHP).
    fn run(&mut self, ctx: &Ctx, options: Value) -> WpError {
        let mut o = json!({
            "package": "", "destination": "", "clear_destination": false, "clear_working": true,
            "abort_if_destination_exists": true, "is_multi": false, "hook_extra": [],
        });
        if let (Value::Object(d), Value::Object(given)) = (&mut o, options) {
            d.extend(given);
        }
        let o = apply_filters(ctx, "upgrader_package_options", o, &[]);
        let package = o.get("package").map(vs).unwrap_or_default();
        let is_multi = o.get("is_multi").is_some_and(rf_core::php::truthy);
        let hook_extra = o.get("hook_extra").cloned().unwrap_or(json!([]));
        let package = package.as_str();
        if !is_multi {
            self.header(ctx);
        }
        self.before(ctx);
        let err = match self.download_package(ctx, package, &hook_extra) {
            Err(e) => e,
            Ok(_) => WpError::with_data("download_failed", self.strings.get("download_failed").cloned().unwrap_or_default(), json!(OFFLINE_MESSAGE)),
        };
        self.error_wp(ctx, &err);
        self.after(ctx);
        if !is_multi {
            self.footer(ctx);
        }
        err
    }
}

/// The download error reported when a package server did answer.
pub const OFFLINE_MESSAGE: &str = "RustFolio does not install update packages.";

fn map_value(m: IndexMap<String, Value>) -> Value {
    Value::Object(m.into_iter().collect())
}

/// `download_url( $url )` without keeping the file: `Ok` when the server answered 200.
pub fn download_url(ctx: &Ctx, url: &str) -> Result<(), WpError> {
    if url.is_empty() {
        return Err(WpError::new("http_no_url", __(ctx, "No URL Provided.")));
    }
    let args = HttpArgs { method: "GET".into(), timeout: Some(300.0), limit_response_size: Some(1), ..HttpArgs::default() };
    let resp = wp_safe_remote_request(ctx, url, args)?;
    if resp.response_code() != 200 {
        return Err(WpError::new("http_404", resp.response_message().trim()));
    }
    Ok(())
}

fn transient_response(ctx: &Ctx, name: &str, item: &str) -> Option<Value> {
    let current = get_site_transient(ctx, name);
    current.get("response").and_then(|r| r.get(item)).cloned()
}

/// `$upgrader->upgrade( $plugin )` / `$upgrader->upgrade( $theme )` (single item, from
/// update.php).
pub fn upgrade_item(ctx: &Ctx, up: &mut Upgrader) -> RfResult<()> {
    up.init(ctx)?;
    up.upgrade_strings(ctx);
    let (transient, item) = (if up.kind == SkinKind::Plugin { "update_plugins" } else { "update_themes" }, up.item.clone());
    let Some(data) = transient_response(ctx, transient, &item) else {
        up.before(ctx);
        up.result = SkinResult::False;
        up.error_str(ctx, "up_to_date");
        up.after(ctx);
        return Ok(());
    };
    let package = data.get("package").cloned().unwrap_or(Value::Null);
    let options = if up.kind == SkinKind::Plugin {
        let dir = plugin_dir(ctx);
        json!({
            "package": package, "destination": dir, "clear_destination": true, "clear_working": true,
            "hook_extra": {"plugin": item, "type": "plugin", "action": "update", "temp_backup": {"slug": dirname(&item), "src": dir, "dir": "plugins"}},
        })
    } else {
        let root = rf_theme::dirs::get_theme_root(ctx, &item);
        json!({
            "package": package, "destination": root, "clear_destination": true, "clear_working": true,
            "hook_extra": {"theme": item, "type": "theme", "action": "update", "temp_backup": {"slug": item, "src": root, "dir": "themes"}},
        })
    };
    up.run(ctx, options);
    Ok(())
}

/// `Plugin_Upgrader::install( $package )` / `Theme_Upgrader::install( $package )` (`up.kind`
/// is a plugin or theme kind). The download never yields an installable package, so
/// `$this->result` stays `array()`: the outcome is in the skin (errors, messages).
pub fn install(ctx: &Ctx, up: &mut Upgrader, package: &Value) -> RfResult<()> {
    up.init(ctx)?;
    // install_strings(): the strings used up to the download.
    up.s("no_package", __(ctx, "Installation package not available."));
    up.s("downloading_package", sprintf(&__(ctx, "Downloading installation package from %s&#8230;"), &["<span class=\"code pre\">%s</span>"]));
    let options = if matches!(up.kind, SkinKind::Plugin | SkinKind::BulkPlugin) {
        json!({"package": package, "destination": plugin_dir(ctx), "clear_destination": false, "clear_working": true, "hook_extra": {"type": "plugin", "action": "install"}})
    } else {
        json!({"package": package, "destination": rf_theme::dirs::get_theme_root(ctx, ""), "clear_destination": false, "clear_working": true, "hook_extra": {"type": "theme", "action": "install"}})
    };
    up.run(ctx, options);
    Ok(())
}

/// `Plugin_Upgrader::bulk_upgrade()` / `Theme_Upgrader::bulk_upgrade()`. Returns the
/// items with whether their result is `true` (already up to date); every other result
/// is an error reported through the skin.
pub fn bulk_upgrade(ctx: &Ctx, up: &mut Upgrader, items: &[String]) -> RfResult<Vec<(String, bool)>> {
    let plugins = up.kind == SkinKind::BulkPlugin;
    up.init(ctx)?;
    up.upgrade_strings(ctx);
    let current = get_site_transient(ctx, if plugins { "update_plugins" } else { "update_themes" });
    up.header(ctx);
    up.bulk_header(ctx);
    let maintenance = items.iter().any(|item| {
        if plugins {
            is_plugin_active(ctx, item) && current.get("response").and_then(|r| r.get(item)).is_some()
        } else {
            *item == rf_theme::dirs::get_stylesheet(ctx) || *item == rf_theme::dirs::get_template(ctx)
        }
    });
    // maintenance_mode( true ): the `.maintenance` file itself is not written (no files are
    // replaced offline), only the feedback is printed.
    if maintenance {
        up.feedback(ctx, "maintenance_start", &[]);
    }
    up.update_count = items.len();
    up.update_current = 0;
    let mut results: Vec<(String, bool)> = Vec::new();
    for item in items {
        up.update_current += 1;
        up.bulk_title = if plugins {
            crate::plugin_api::ds(&get_plugin_data(ctx, &format!("{}/{item}", plugin_dir(ctx)), false, true), "Title")
        } else {
            vs(&rf_theme::themes::wp_get_theme(ctx, item, "").display(ctx, "Name", true, true))
        };
        let Some(data) = current.get("response").and_then(|r| r.get(item)) else {
            up.result = if plugins { SkinResult::UpToDate } else { SkinResult::True };
            up.before(ctx);
            up.feedback(ctx, "up_to_date", &[]);
            up.after(ctx);
            results.push((item.clone(), true));
            continue;
        };
        let requires = data.get("requires").filter(|v| !v.is_null()).map(vs);
        let requires_php = data.get("requires_php").filter(|v| !v.is_null()).map(vs);
        let what = if plugins { "plugin" } else { "theme" };
        if let Some(r) = requires.filter(|r| !is_wp_version_compatible(r)) {
            let err = WpError::new(
                "incompatible_wp_required_version",
                sprintf(&__(ctx, &format!("Your WordPress version is %1$s, however the new {what} version requires %2$s.")), &[wp_version(), &r]),
            );
            up.before(ctx);
            up.error_wp(ctx, &err);
            up.after(ctx);
        } else if let Some(r) = requires_php.filter(|r| !is_php_version_compatible(r)) {
            let err = WpError::new(
                "incompatible_php_required_version",
                sprintf(&__(ctx, &format!("The PHP version on your server is %1$s, however the new {what} version requires %2$s.")), &[crate::plugin_api::php_version(), &r]),
            );
            up.before(ctx);
            up.error_wp(ctx, &err);
            up.after(ctx);
        } else {
            let package = data.get("package").cloned().unwrap_or(Value::Null);
            let options = if plugins {
                let dir = plugin_dir(ctx);
                json!({
                    "package": package, "destination": dir, "clear_destination": true, "clear_working": true, "is_multi": true,
                    "hook_extra": {"plugin": item, "temp_backup": {"slug": dirname(item), "src": dir, "dir": "plugins"}},
                })
            } else {
                let root = rf_theme::dirs::get_theme_root(ctx, item);
                json!({
                    "package": package, "destination": root, "clear_destination": true, "clear_working": true, "is_multi": true,
                    "hook_extra": {"theme": item, "temp_backup": {"slug": item, "src": root, "dir": "themes"}},
                })
            };
            up.run(ctx, options);
        }
        results.push((item.clone(), false));
    }
    if maintenance {
        up.feedback(ctx, "maintenance_end", &[]);
    }
    if plugins {
        wp_clean_plugins_cache(ctx, true)?;
    } else {
        rf_theme::themes::wp_clean_themes_cache(ctx, true);
    }
    let extra = if plugins {
        json!({"action": "update", "type": "plugin", "bulk": true, "plugins": items})
    } else {
        json!({"action": "update", "type": "theme", "bulk": true, "themes": items})
    };
    do_action(ctx, "upgrader_process_complete", &[json!({}), extra]);
    up.bulk_footer(ctx);
    up.footer(ctx);
    let mut past = get_option(ctx, "auto_plugin_theme_update_emails");
    if past == Value::Bool(false) {
        past = json!([]);
    }
    for (item, ok) in &results {
        if *ok && let Value::Object(m) = &mut past {
            m.remove(item);
        }
    }
    update_option(ctx, "auto_plugin_theme_update_emails", past, None)?;
    Ok(results)
}

/// `Language_Pack_Upgrader::bulk_upgrade()` when there is nothing to update (the only
/// offline outcome: translation updates come from the update transients, which the
/// offline update checks never fill).
pub fn language_pack_bulk_upgrade(ctx: &Ctx, up: &mut Upgrader) -> RfResult<()> {
    up.init(ctx)?;
    up.upgrade_strings(ctx);
    let updates = rf_admin::menu::wp_get_translation_updates(ctx);
    if updates.is_empty() {
        up.header(ctx);
        up.result = SkinResult::True;
        up.feedback(ctx, "up_to_date", &[]);
        up.bulk_footer(ctx);
        up.footer(ctx);
        return Ok(());
    }
    up.header(ctx);
    // PHP's loop returns on the first (always failing, offline) download.
    if let Some(u) = updates.first() {
        let package = u.get("package").map(vs).unwrap_or_default();
        let name = vs(u.get("slug").unwrap_or(&Value::Null));
        let lang = vs(u.get("language").unwrap_or(&Value::Null));
        e(ctx, "<div class=\"update-messages lp-show-latest\">");
        printf(ctx, &format!("<h2>{}</h2>", __(ctx, "Updating translations for %1$s (%2$s)&#8230;")), &[&name, &lang]);
        let err = match up.download_package(ctx, &package, &json!({})) {
            Err(e) => e,
            Ok(_) => WpError::with_data("download_failed", up.strings.get("download_failed").cloned().unwrap_or_default(), json!(OFFLINE_MESSAGE)),
        };
        e(ctx, "<div class=\"lp-error\">");
        up.error_wp(ctx, &err);
        e(ctx, "</div>");
        e(ctx, "</div>");
    }
    up.footer(ctx);
    Ok(())
}

/// `Core_Upgrader::upgrade( $update )` (with `do_core_upgrade()`'s error display).
pub fn core_upgrade(ctx: &Ctx, update: &Value, reinstall: bool) -> RfResult<Result<String, WpError>> {
    let mut up = Upgrader::new(ctx, SkinKind::Default, None, "", "", "");
    up.init(ctx)?;
    up.upgrade_strings(ctx);
    let response = if reinstall { "reinstall".to_string() } else { update.get("response").map(vs).unwrap_or_default() };
    if response.is_empty() || response == "latest" {
        return Ok(Err(WpError::new("up_to_date", up.strings["up_to_date"].clone())));
    }
    let packages = update.get("packages").cloned().unwrap_or(Value::Null);
    let pkg = |k: &str| packages.get(k).filter(|v| truthy_str(v)).map(vs);
    // check_files() needs the core checksums from api.wordpress.org: offline it fails, so
    // the partial package is never used.
    let to_download = if false {
        "partial"
    } else if pkg("new_bundled").is_some()
        && rf_admin::header::version_compare(wp_version(), &update.get("new_bundled").map(vs).unwrap_or_default()) < 0
        && !ctx.constant_bool("CORE_UPGRADE_SKIP_NEW_BUNDLED", false)
    {
        "new_bundled"
    } else if pkg("no_content").is_some() {
        "no_content"
    } else {
        "full"
    };
    // WP_Upgrader::create_lock( 'core_updater' ) / release_lock(): no net change.
    let package = pkg(to_download).unwrap_or_default();
    match up.download_package(ctx, &package, &json!({})) {
        Err(e) => Ok(Err(e)),
        Ok(_) => Ok(Err(WpError::with_data("download_failed", up.strings["download_failed"].clone(), json!(OFFLINE_MESSAGE)))),
    }
}
