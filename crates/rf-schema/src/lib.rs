//! rf-schema — WordPress 7.1.5's database schema, installer and upgrader in Rust.
//!
//! Ports `wp-admin/includes/schema.php` and the install/upgrade parts of
//! `wp-admin/includes/upgrade.php` (plus the few helpers they need from wp-includes:
//! cron scheduling, `sanitize_option()`, the user-creation path of `wp_insert_user()`,
//! `WP_Privacy_Policy_Content::get_default_content()`, `is_blog_installed()`).
//! A RustFolio install produces the same tables (`SHOW CREATE TABLE`), the same options
//! (names, serialized values, autoload flags, insertion order/IDs), roles, posts, terms,
//! comment and user meta as WordPress' web installer.
//!
//! This is a wave-1 crate: it depends only on rf-core. Password hashing (rf-auth) and
//! mail delivery are injected by the caller.
//!
//! # Public API
//!
//! Schema
//! * [`wp_get_db_schema`]`(db, SchemaScope, is_multisite) -> String`,
//!   [`wp_get_db_schema_for`]`(prefix, charset_collate, scope, is_multisite)`,
//!   [`SchemaScope`], [`MAX_INDEX_LENGTH`], [`schema::wpdb_tables`].
//! * [`db_delta`]`(ctx, queries: &str, execute) -> Vec<String>` (`dbDelta()`),
//!   [`db_delta_map`]`(ctx, DbDeltaQueries, execute) -> IndexMap<String, String>` (with PHP keys).
//! * [`create_tables`]`(ctx) -> Vec<String>`, [`make_db_current`], [`make_db_current_silent`],
//!   [`maybe_create_table`], [`maybe_add_column`], [`upgrade::drop_index`],
//!   [`upgrade::add_clean_index`], [`upgrade::maybe_convert_table_to_utf8mb4`].
//!
//! Install
//! * [`install`]`(ctx, InstallArgs) -> RfResult<InstallResult>` (`wp_install()`),
//!   [`InstallArgs`] (title, user, email, public, password, language, site URL,
//!   `hash_password: &dyn Fn(&str) -> String`, optional mailer and pretty-permalink probe),
//!   [`InstallResult`]`{url, user_id, password, password_message}`.
//! * [`wp_install_defaults`]`(ctx, user_id)`, [`install::wp_install_maybe_enable_pretty_permalinks`],
//!   [`install::wp_new_blog_notification`] / [`InstalledEmail`], [`install::wp_guess_url`].
//! * [`populate_options`]`(ctx, &PopulateOptions)`, [`populate::default_options`],
//!   [`populate_roles`]`(ctx)`, [`roles::Roles`], [`roles::default_roles`].
//! * [`privacy::get_default_content`]`(ctx, description, blocks)`.
//! * Localized installs: [`l10n::set_translator`]`(ctx, Rc<dyn Fn(&Ctx, text, context) -> String>)`
//!   — every string WordPress' installer passes through `__()` / `_x()` (default options,
//!   default content, privacy policy, widgets, messages, email) goes through it. Without a
//!   translator the strings stay English but the `gettext*` filters still apply.
//!
//! Upgrade
//! * [`upgrade`]`(ctx) -> RfResult<bool>` (`wp_upgrade()`, run like wp-admin/upgrade.php
//!   does, i.e. with `WP_INSTALLING`: transient deletions only clear the object cache),
//!   [`upgrade_all`], `upgrade_old_slugs` / `upgrade_230_old_tables` / `upgrade_250` …
//!   `upgrade_700` in [`upgrade`](mod@upgrade), [`upgrade::upgrade_430_fix_comments`],
//!   [`upgrade::pre_schema_upgrade`], [`upgrade::wp_set_option_autoload_values`].
//! * [`is_blog_installed`]`(ctx) -> RfResult<bool>` (with `dead_db()`'s error page in the
//!   early form PHP prints from `wp_not_installed()`: bare `dir='ltr'`, no robots tag),
//!   [`wp_check_mysql_version`]`(ctx)`.
//!
//! Helpers
//! * [`cron`]: `wp_schedule_event`, `wp_schedule_single_event`, `wp_unschedule_hook`,
//!   `wp_clear_scheduled_hook`, `_get_cron_array`/`_set_cron_array` — thin wrappers over
//!   [`rf_core::cron`] (the one WP-Cron implementation) keeping this crate's signatures.
//! * [`sanitize`]: `sanitize_option` (delegates to the registered
//!   `rf_core::options::OptionSanitizer`, i.e. rf-formatting's, when there is one; else
//!   `sanitize_option_fallback` + the `sanitize_option_{$option}` filter), `sanitize_email`, `is_email`, `sanitize_user`,
//!   `sanitize_title` (`sanitize_title_ctx`), `sanitize_title_with_dashes`,
//!   `remove_accents`, `utf8_uri_encode`, `esc_url`, `sanitize_url`, `wp_kses_bad_protocol`,
//!   `wp_kses_normalize_entities` (`kses_normalize_entities`), `strip_tags`,
//!   `wp_strip_all_tags`, `get_locale`, `get_available_languages` (`*.mo` and `*.l10n.php`;
//!   `get_available_languages_in(ctx, dir)`), `get_language_files_from_path`, `wp_lang_dir`
//!   — all verified against PHP.
//! * [`users`]: `wp_create_user`, `set_role`, `username_exists`, user meta helpers,
//!   `wp_update_user_counts`, `wp_user_value` (the `WP_User` hook argument).
//! * [`util`]: `version_compare`, `current_time_mysql`, `update_option_wp` (rf-core's
//!   `update_option`, sanitizing exactly once also without a registered sanitizer), `get_option_raw`
//!   (`__get_option()`), `delete_transient_installing`, `wp_die_response` (fully loaded
//!   WordPress), `wp_die_response_early` (errors raised while wp-settings.php loads), `is_rtl`.
//! * `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE` are honoured by `schema::wpdb_tables`,
//!   [`wp_get_db_schema`] and user creation (through `Db::users()` / `Db::usermeta()`).
//! * [`l10n`]: `__`, `_x`, `sprintf`, `set_translator`.
//!
//! # Not ported
//! * `upgrade_100()`, `upgrade_101()`, `upgrade_110()`, `upgrade_130()`, `upgrade_160()`,
//!   `upgrade_210()`, `upgrade_230()` (data migrations for databases older than
//!   WordPress 2.3) and the WordPress < 2.8 widget conversion of `upgrade_330()`.
//! * Multisite: `install_network()`, `populate_network()`, `populate_site_meta()`,
//!   `upgrade_network()` (RustFolio is single-site; the multisite schema text is available).
//! * Writing `.htaccess` / generating rewrite rules on flush (left empty for the rewrite
//!   layer to regenerate lazily, the path WordPress takes when the option is empty).
//! * The custom `wp-content/db-error.php` template of `dead_db()`.

mod accents;
pub mod cron;
pub mod dbdelta;
pub mod install;
pub mod l10n;
pub mod populate;
pub mod privacy;
pub mod roles;
pub mod sanitize;
pub mod schema;
mod schema_sql;
pub mod upgrade;
pub mod users;
pub mod util;

pub use dbdelta::{DbDeltaQueries, db_delta, db_delta_map};
pub use install::{
    InstallArgs, InstallResult, InstalledEmail, install, wp_install, wp_install_defaults,
};
pub use populate::{PopulateOptions, populate_options};
pub use roles::populate_roles;
pub use schema::{MAX_INDEX_LENGTH, SchemaScope, wp_get_db_schema, wp_get_db_schema_for};
pub use upgrade::{
    create_tables, is_blog_installed, make_db_current, make_db_current_silent, maybe_add_column,
    maybe_create_table, upgrade, upgrade_all, wp_check_mysql_version, wp_upgrade,
};

use rf_core::AppBuilder;

/// Install this crate's hooks and registries at boot (rf-schema registers none; its
/// functions are called by the installer/upgrader front ends).
pub fn register(_b: &mut AppBuilder) {}
