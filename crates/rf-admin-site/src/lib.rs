//! # rf-admin-site — site-management admin screens (WordPress 7.1.5 port)
//!
//! Byte-identical ports of the single-site wp-admin screens that manage the site itself
//! (themes, plugins, updates, file editors, Site Health, Site Editor, Customizer, privacy
//! tools), driven by the same database, options and files as the PHP install. No `ms-*`
//! (network) screens.
//!
//! ## Screens (see [`routes`])
//!
//! | Script | Handler | Notes |
//! |---|---|---|
//! | `about.php` (+ `credits`/`freedoms`/`privacy`/`contribute` tabs) | [`about::about_php`] | |
//! | `themes.php` (+ `activate`/`delete`/`resume`/auto-update actions) | [`themes_screen::themes_php`] | |
//! | `theme-install.php` | [`theme_install_screen::theme_install_php`] | api.wordpress.org offline → WP's error paths |
//! | `plugins.php` (+ all row/bulk actions) | [`plugins_screen::plugins_php`] | |
//! | `plugin-install.php` | [`plugin_install_screen::plugin_install_php`] | offline, as above |
//! | `plugin-editor.php`, `theme-editor.php` | [`file_editor`] | honour `DISALLOW_FILE_EDIT` / `DISALLOW_FILE_MODS` |
//! | `update-core.php` (+ `do-core-upgrade`, `do-plugin-upgrade`, `do-theme-upgrade`, `do-translation-upgrade`) | [`update_core_screen::update_core_php`] | |
//! | `update.php` (`install-plugin`, `upgrade-plugin`, `activate-plugin`, `install-theme`, `upgrade-theme`, `update-selected`, `update-selected-themes`, upload actions) | [`update_screen::update_php`] | |
//! | `site-health.php` (Status + `?tab=debug` Info) | [`site_health::site_health_php`] | |
//! | `site-editor.php` | [`site_editor::site_editor_php`] | block themes |
//! | `customize.php` (+ `?theme=` / `customize_theme=` theme preview) | [`customize::customize_php`] | controls pane; see its limits below |
//! | `export-personal-data.php`, `erase-personal-data.php` | [`privacy`] | `WP_Privacy_Requests_Table`, notices, actions |
//!
//! Ajax actions installed by [`register`]: `edit-theme-plugin-file`,
//! `health-check-site-status-result`, `health-check-dotorg-communication`,
//! `health-check-background-updates`, `health-check-loopback-requests`,
//! `health-check-get-sizes`, `wp-privacy-export-personal-data`,
//! `wp-privacy-erase-personal-data` (via [`privacy::register`]), and the `updates.js`
//! actions of [`ajax_updates`] (via [`ajax_updates::register`]): `toggle-auto-updates`,
//! `save-wporg-username`, `query-themes`, `install-theme`, `update-theme`, `delete-theme`,
//! `install-plugin`, `activate-plugin`, `update-plugin`, `delete-plugin`,
//! `search-plugins`, `search-install-plugins`.
//!
//! Hooks installed by [`register`] (WordPress's default-filters.php / admin-filters.php
//! registrations owned here): `plugins_loaded` → `_wp_customize_include` (10) (the
//! Customizer theme switch, [`customize::wp_customize_include`]); `admin_notices` →
//! `deactivated_plugins_notice` (5); `load-plugins.php` → `wp_plugin_update_rows` (20, after
//! `wp_update_plugins` at 10); the update-check hooks of [`update_api::register_hooks`];
//! `install_plugins_pre_plugin-information` / `install_themes_pre_theme-information`
//! (the information modals, [`plugin_install_screen::register_hooks`] /
//! [`theme_install_screen::register_hooks`]); and the default `install_plugins_*` /
//! `install_themes_*` tab actions.
//!
//! ## Public API (beyond the handlers)
//!
//! * [`customize::Manager`] — the `WP_Customize_Manager` subset customize.php needs
//!   (settings/controls/sections/panels with PHP instance numbering, changeset and
//!   autosave-revision lookup and preview of their values, `customize_pane_settings()`),
//!   [`customize::ThemePreview`] / [`customize::is_theme_active`] /
//!   [`customize::wp_customize_include`] (`?theme=` preview: `start_previewing_theme()`'s
//!   `template` / `stylesheet` / `pre_option_*` filters) and
//!   [`customize::CustomizeNavMenusSlot`].
//! * [`site_health`] — `WP_Site_Health` (`get_tests()`, every `get_test_*()`),
//!   [`site_health::SiteHealthTests`] (backend for rf-rest-site); [`debug_data`] —
//!   `WP_Debug_Data` (`debug_data()`, `format()`, `get_sizes()`).
//! * [`code_editor`] — `wp_get_code_editor_settings()` / `wp_enqueue_code_editor()`.
//! * [`block_editor`] — `get_block_editor_settings()`, `block_editor_rest_api_preload()`,
//!   `wp_get_iframed_editor_assets()`, … (site-editor.php's needs).
//! * [`plugin_api`] — `get_plugins()`, `get_plugin_data()`, `validate_plugin()`,
//!   `is_plugin_active()`, …; [`wporg`] — `plugins_api()` / `themes_api()` (offline
//!   `WP_Error`s); [`update_api`] — `wp_version_check()`, `wp_update_plugins()`,
//!   `wp_update_themes()`, `_maybe_update_*()`; [`upgrader`] — the `WP_Upgrader` skins
//!   (including `WP_Ajax_Upgrader_Skin`, [`upgrader::Upgrader::new_ajax`]) and
//!   `install()` / `bulk_upgrade()`.
//! * [`plugins_screen::wp_plugin_update_rows`] / [`plugins_screen::wp_plugin_update_row`],
//!   [`plugins_screen::resume_plugin`], [`themes_screen::resume_theme`],
//!   [`plugin_api::deactivated_plugins_notice`]; [`util::validate_file`] (the faithful
//!   `validate_file()`, shadowing rf-admin's simplified one inside this crate).
//! * [`ajax_updates`] — the update Ajax handlers listed above.
//! * [`privacy`] — `wp_privacy_anonymize_ip()`, exporters/erasers, the export file,
//!   [`privacy::PersonalDataCallbacks`].
//! * [`php_env`] — the PHP runtime facts (`ini_get()`, `extension_loaded()`, …) the
//!   Site Health / debug screens report, emulating the reference PHP install.
//! * [`php_tokens`] — the `token_get_all()` subset the file editors use; [`iframe`] —
//!   `iframe_header()` / `iframe_footer()`.
//!
//! ## Wiring
//!
//! Slots this crate **exposes** (all optional; every one has a WordPress-plain fallback):
//!
//! * [`privacy::PersonalDataCallbacks`] `{ callbacks: IndexMap<name, PersonalDataCallback> }`
//!   — the callables behind the string `callback` names in
//!   `wp_privacy_personal_data_exporters` / `_erasers`. [`register`] inserts the core
//!   ones (`entry().or_insert`, so registering earlier overrides them); crates owning
//!   other exporters insert theirs at boot.
//! * [`customize::CustomizeNavMenusSlot`] `{ registered_nav_menus: Option<RegisteredNavMenusFn> }`
//!   — `get_registered_nav_menus()` for the Customizer's menu locations. rf-widgets
//!   (`rf_widgets::nav_menu::get_registered_nav_menus`) or rf-rest-site should provide it.
//!   Without it the theme is treated as registering no locations (exact for block themes
//!   that call no `register_nav_menus()`).
//!
//! Slots of other crates this crate can **fill** (done by the integrator, since a wave-3
//! crate cannot depend on another):
//!
//! * rf-rest-site `SiteHealthSlot { backend }` ← an adapter over
//!   [`site_health::SiteHealthTests`] (`test()` / `get_sizes()` have the exact
//!   `SiteHealthBackend` signatures), e.g.
//!   `struct B(SiteHealthTests); impl SiteHealthBackend for B { … self.0.test(ctx, t) … }`.
//! * rf-widgets `WidgetsSlots { wp_enqueue_code_editor }` ←
//!   `Arc::new(rf_admin_site::code_editor::wp_enqueue_code_editor)`.
//!
//! Slots this crate **consumes**: rf-admin's `AjaxHandlers` and rf-core's `Routes`
//! (written by [`register`]); rf-rest routes registered by rf-rest-site for
//! site-editor.php's `block_editor_rest_api_preload()` (without them the preloads hold
//! the REST 404 responses).
//!
//! ### `register` ordering
//!
//! * Call **after** `rf_admin::register`: `Routes::script` is last-wins, so this crate's
//!   screens replace any placeholder route registered earlier for the same script, and
//!   this crate's Ajax handlers (plain `insert`) replace earlier ones with the same action.
//! * A crate that wants to replace one of these screens must register after this one.
//!   Personal-data callbacks are the opposite (`entry().or_insert`): register an override
//!   of a core callback name **before** [`register`].
//! * The `after_setup_theme` fix `rf_admin_content::footer_scripts_order` (priority 11)
//!   is shared by id with rf-admin-content: registering both crates is idempotent, in any
//!   order.
//! * Slots ([`customize::CustomizeNavMenusSlot`], rf-rest-site / rf-widgets slots above)
//!   may be filled before or after [`register`]; they are read per request.
//!
//! ## Deliberate limits
//!
//! * **Network**: api.wordpress.org / downloads are never reached; installs and upgrades
//!   (screens and Ajax) render WordPress's own "download failed" / offline error paths.
//!   Uploaded ZIP installs are refused; packages are never unpacked (a download that does
//!   succeed is reported as `download_failed` with [`upgrader::OFFLINE_MESSAGE`]).
//!   Translation-pack updates are approximate. Plugin cards of a *successful*
//!   `plugins_api()` are not rendered (`search-install-plugins` then reports `count: 0`);
//!   the success branches of `wp_ajax_install_*()` / `wp_ajax_update_*()` are unreachable.
//!   The automatic (cron) updater is not ported.
//! * **File editors**: saving to the active theme's / an active plugin's PHP file runs
//!   WordPress's loopback check, which cannot execute PHP, so such edits are reverted
//!   with WP's scrape error; the filesystem method is always `direct`.
//! * **Site Health**: PHP runtime facts come from [`php_env`] (`SERVER_SOFTWARE`
//!   unset); core `check_files` integrity and `wp_cron_scheduled_check` are not ported.
//! * **customize.php**: the controls pane (active theme or `?theme=` preview). Not
//!   ported: the preview iframe front end (`customize_preview_init`), saving / all
//!   `customize_*` Ajax, a POSTed `customized` payload, starter content, widgets panel,
//!   classic menu sections/items (`nav_menu` sections, menu item controls), header image
//!   / background position control markup (registered for instance numbering but render
//!   no content), scheduled-changeset auto-publish, `send_origin_headers()`.
//! * **Recovery mode / multisite only**: `paused_plugins_notice()` /
//!   `paused_themes_notice()`, `network_admin_*` hooks, `wp_theme_update_rows()` (network
//!   themes list) and `in_theme_update_message-*` are not ported; resuming a paused
//!   extension fails as in PHP outside recovery mode.
//! * **site-editor.php**: preload payloads depend on rf-rest-site's routes.
//! * No `ms-*` screens; `is_multisite()` branches follow the single-site path.
#![allow(clippy::too_many_arguments)]
// `Result<_, WpError>` mirrors `WP_Error` returns; `WpError` (rf-core) is deliberately unboxed.
#![allow(clippy::result_large_err)]

pub mod about;
pub mod ajax_updates;
pub mod block_editor;
pub mod code_editor;
pub mod customize;
pub mod debug_data;
pub mod file_editor;
pub mod iframe;
pub mod php_env;
pub mod php_tokens;
pub mod plugin_api;
pub mod plugin_install_screen;
pub mod plugins_screen;
pub mod privacy;
pub mod site_editor;
pub mod site_health;
pub mod theme_install_screen;
pub mod themes_screen;
pub mod update_api;
pub mod update_core_screen;
pub mod update_screen;
pub mod upgrader;
pub mod util;
pub mod wporg;

use rf_core::AppBuilder;
use rf_core::routes::{Handler, Routes};
use std::sync::Arc;

/// `(script path, handler)` for every screen this crate serves.
pub fn routes() -> Vec<(&'static str, Handler)> {
    vec![
        ("wp-admin/about.php", Arc::new(about::about_php)),
        ("wp-admin/plugins.php", Arc::new(plugins_screen::plugins_php)),
        ("wp-admin/themes.php", Arc::new(themes_screen::themes_php)),
        ("wp-admin/export-personal-data.php", Arc::new(privacy::export_personal_data_php)),
        ("wp-admin/erase-personal-data.php", Arc::new(privacy::erase_personal_data_php)),
        ("wp-admin/plugin-install.php", Arc::new(plugin_install_screen::plugin_install_php)),
        ("wp-admin/theme-install.php", Arc::new(theme_install_screen::theme_install_php)),
        ("wp-admin/update-core.php", Arc::new(update_core_screen::update_core_php)),
        ("wp-admin/update.php", Arc::new(update_screen::update_php)),
        ("wp-admin/plugin-editor.php", Arc::new(file_editor::plugin_editor_php)),
        ("wp-admin/theme-editor.php", Arc::new(file_editor::theme_editor_php)),
        ("wp-admin/site-health.php", Arc::new(site_health::site_health_php)),
        ("wp-admin/site-editor.php", Arc::new(site_editor::site_editor_php)),
        ("wp-admin/customize.php", Arc::new(customize::customize_php)),
    ]
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Install routes, hooks and Ajax handlers.
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    update_api::register_hooks(&mut b.hooks);
    // admin-filters.php: after `wp_update_plugins()` (priority 10) has refreshed the transient.
    b.hooks.add_action("load-plugins.php", "wp_plugin_update_rows", 20, |ctx, _| plugins_screen::wp_plugin_update_rows(ctx));
    b.hooks.add_action("admin_notices", "deactivated_plugins_notice", 5, |ctx, _| {
        if let Err(e) = plugin_api::deactivated_plugins_notice(ctx) {
            tracing::error!("deactivated_plugins_notice: {e}");
        }
    });
    // default-filters.php: the Customizer's theme switch must be in place before `setup_theme`.
    b.hooks.add_action("plugins_loaded", "_wp_customize_include", 10, |ctx, _| customize::wp_customize_include(ctx));
    privacy::register(b);
    plugin_install_screen::register_hooks(&mut b.hooks);
    theme_install_screen::register_hooks(&mut b.hooks);
    rf_admin::ajax::ajax_handlers_mut(b).handlers.insert("edit-theme-plugin-file".into(), Arc::new(file_editor::wp_ajax_edit_theme_plugin_file));
    let ajax = &mut rf_admin::ajax::ajax_handlers_mut(b).handlers;
    ajax.insert("health-check-site-status-result".into(), Arc::new(site_health::wp_ajax_health_check_site_status_result));
    ajax.insert("health-check-dotorg-communication".into(), Arc::new(site_health::wp_ajax_health_check_dotorg_communication));
    ajax.insert("health-check-background-updates".into(), Arc::new(site_health::wp_ajax_health_check_background_updates));
    ajax.insert("health-check-loopback-requests".into(), Arc::new(site_health::wp_ajax_health_check_loopback_requests));
    ajax.insert("health-check-get-sizes".into(), Arc::new(site_health::wp_ajax_health_check_get_sizes));
    ajax_updates::register(b);
    // `_wp_footer_scripts` is added by admin-filters.php, i.e. after the script-module
    // printers `WP_Script_Modules::add_hooks()` adds: same fix and callback id as
    // rf-admin-content (whichever runs, `_wp_footer_scripts` ends up last at priority 10).
    b.hooks.add_action("after_setup_theme", "rf_admin_content::footer_scripts_order", 11, |ctx, _| {
        if !ctx.is_admin() {
            return;
        }
        if let Some((prio, cb)) = rf_core::hooks::get_callback(ctx, "admin_print_footer_scripts", "_wp_footer_scripts") {
            rf_core::hooks::remove_filter(ctx, "admin_print_footer_scripts", "_wp_footer_scripts", Some(prio));
            rf_core::hooks::add_filter_arc(ctx, "admin_print_footer_scripts", "_wp_footer_scripts", prio, cb);
        }
    });
    let r = b.registry::<Routes>();
    for (path, h) in routes() {
        r.script(path, h);
    }
}
