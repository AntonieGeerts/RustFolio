//! rf-install — WordPress 7.1.5's installation and maintenance entry scripts, plus the
//! bundled Hello Dolly plugin.
//!
//! | PHP script | Handler |
//! |---|---|
//! | `wp-admin/setup-config.php` | [`setup_config::handle`] |
//! | `wp-admin/install.php` | [`install::handle`] |
//! | `wp-admin/upgrade.php` | [`upgrade::handle`] |
//! | `wp-admin/maint/repair.php` | [`repair::handle`] |
//! | `wp-load.php` without `wp-config.php` | [`no_config::handle`] (the server's no-config mode) |
//! | `wp-content/plugins/hello.php` | [`hello_dolly::HelloDolly`] (`rf_core::plugin::Plugin`) |
//!
//! Markup is byte-identical to PHP (tests compare every screen with throwaway PHP WordPress
//! copies). The installer prints `install.css` and its dependencies (`dashicons`, `buttons`,
//! `forms`, `l10n`, `wp-base-styles`) and the scripts of each screen through rf-assets.
//!
//! # Wiring (server binary)
//!
//! ```ignore
//! // boot, normal mode (wp-config.php found), after the wave-1 crates:
//! rf_install::register(&mut b);              // routes for the four scripts
//! rf_install::hello_dolly::register(&mut b);  // the plugin (before the `Plugin::boot` loop)
//!
//! // boot, no-config mode (rf_install::config::locate_wp_config(&web_root) == None):
//! let mut b = rf_install::no_config::no_config_builder(web_root);
//! register_all(&mut b);                       // same crate registrations, no database
//! rf_install::register(&mut b);
//! let signal = rf_install::config::reload_signal(&mut b);
//! let app = b.build();
//! // every dynamic request: if signal.take() { reboot normally and swap the App }
//! //                        else rf_install::no_config::handle(&ctx)
//! ```
//!
//! See [`no_config`] for the reload protocol, [`config::InstallSettings`] for the boot
//! settings (config/sample paths, permalink probe).
//!
//! Request flags: the handlers set `ReqEnv::{installing, setup_config, pagenow}` like the
//! PHP `define()`s and resync rf-l10n / rf-auth / rf-assets. The server's bootstrap must not
//! redirect to install.php for `wp-admin/maint/repair.php` (`WP_REPAIRING`).
//!
//! The handlers rely on the server's glue being registered in *both* boot modes (normal
//! and no-config): the gettext bridge (rf-assets' `is_rtl()` → `install-rtl.css` & co. and
//! its script strings, rf-formatting / rf-auth strings) and the `rf_is_rtl` filter of
//! rf-auth's `wp_die()`. The tests register an equivalent (`tests/common/mod.rs`).
//! rf-schema's installer strings get rf-l10n as translator ([`common::ensure_schema_translator`],
//! kept when the bootstrap already installed one).
//!
//! # Public API
//! * [`register`], [`InstallSettings`], [`config::ReloadSignal`], [`config::reload_signal`],
//!   [`config::locate_wp_config`], [`config::read_config_sample`], [`config::WP_CONFIG_SAMPLE`].
//! * [`setup_config`]: `handle`, `check_db_settings` → [`setup_config::DbCheck`],
//!   `build_config_lines`, `generate_secret_keys`, `db_connect_fail_message`,
//!   `db_select_fail_message`.
//! * [`install`]: `handle`, `mysql_compat`, `version_url`.
//! * [`upgrade`]: `handle`. [`repair`]: `handle`, `wpdb_tables_all`.
//! * [`translations`]: `translations_api`, `wp_get_available_translations`,
//!   `wp_install_language_form`, `wp_download_language_pack`, `wp_can_install_language_pack`.
//! * [`no_config`]: `no_config_builder`, `handle`, `wp_load_without_config`.
//! * [`hello_dolly`]: `HelloDolly`, `plugin`, `register`, `hello_dolly`, `dolly_css`, `lyric`.
//! * [`translations`] also: `get_filesystem_method`.
//! * [`common`]: `wp_guess_url`, `get_submit_button`, `htmlentities_compat`, `early_wp_die`,
//!   `is_blog_installed_early`, `ensure_schema_translator`, `ensure_l10n_php_languages`, … .

pub mod common;
pub mod config;
pub mod hello_dolly;
pub mod install;
pub mod no_config;
pub mod repair;
pub mod setup_config;
pub mod translations;
pub mod upgrade;

pub use config::{InstallSettings, ReloadSignal};

use rf_core::AppBuilder;
use rf_core::routes::Routes;
use std::sync::Arc;

/// Register the routes of setup-config.php, install.php, upgrade.php and maint/repair.php.
pub fn register(b: &mut AppBuilder) {
    b.registry::<InstallSettings>();
    b.registry::<ReloadSignal>();
    let r = b.registry::<Routes>();
    r.script(setup_config::SCRIPT, Arc::new(setup_config::handle));
    r.script(install::SCRIPT, Arc::new(install::handle));
    r.script(upgrade::SCRIPT, Arc::new(upgrade::handle));
    r.script(repair::SCRIPT, Arc::new(repair::handle));
}

/// [`register`] with explicit settings.
pub fn register_with(b: &mut AppBuilder, settings: InstallSettings) {
    *b.registry::<InstallSettings>() = settings;
    register(b);
}
