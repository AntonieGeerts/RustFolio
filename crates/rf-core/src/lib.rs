//! rf-core — the RustFolio foundation.
//!
//! Everything in RustFolio is built on the types in this crate:
//!
//! * [`App`] — process-wide state built once at boot (config, DB pool, base hooks,
//!   typed registries in [`TypeMap`]).
//! * [`Ctx`] — per-request state (the request, the current user, per-request hooks,
//!   object cache, per-request typed state, pending response headers/cookies).
//!   WordPress keeps this in PHP globals; RustFolio passes `&Ctx` explicitly.
//! * [`Db`] — a `$wpdb` equivalent over a MySQL pool. Rows are string maps, exactly
//!   like PHP's `$wpdb->get_results()`.
//! * [`Value`] — the dynamic value type used wherever WordPress uses PHP mixed values
//!   (hook arguments, option values, meta values). It is `serde_json::Value` with
//!   insertion-ordered objects; see [`php`] for PHP `serialize()` interop.
//! * [`hooks`] — actions and filters (`add_filter`, `apply_filters`, `do_action` ...).
//! * [`options`] — `get_option`/`update_option`/transients with the alloptions cache, and
//!   the Settings API registry (`register_setting`).
//! * [`http_api`] — `wp_remote_*()` / `WP_Http`, `wp_send_json*()`, CORS origin helpers.
//! * [`cron`] — WP-Cron (`wp_schedule_event()` …, `spawn_cron()`, the runner).
//! * [`bloginfo`] — `get_bloginfo()` with pluggable providers for later crates.
//! * [`l10n`] — the translator slot used by rf-core's own strings.
//!
//! Conventions every crate follows:
//! * Request data is **not** slashed (no magic quotes); `wp_unslash` is unnecessary.
//! * Fatal flow (`wp_die`, `exit` after redirect) is `Err(RfError::Halt(Response))`.
//! * Each crate exposes `pub fn register(b: &mut AppBuilder)` to install its hooks and
//!   registries at boot.

pub mod app;
pub mod bloginfo;
pub mod cache;
pub mod config;
pub mod cron;
pub mod db;
pub mod error;
pub mod escape;
pub mod hooks;
pub mod http;
pub mod http_api;
pub mod l10n;
pub mod links;
pub mod options;
pub mod php;
pub mod phpdata;
pub mod plugin;
pub mod routes;
pub mod testing;
pub mod typemap;
pub mod url;
pub mod util;
pub mod wpconfig;

pub use app::{App, AppBuilder, Ctx, CurrentUserResolver, ReqEnv};
pub use hooks::Hooks;
pub use config::Config;
pub use db::{Db, DbRow};
pub use error::{RfError, RfResult, WpError};
pub use http::{Request, Response, UploadedFile};
pub use serde_json::{Map, json};
pub use typemap::TypeMap;

/// The dynamic PHP-like value type (insertion-ordered JSON value).
pub type Value = serde_json::Value;

/// The WordPress version RustFolio mirrors.
pub const WP_VERSION: &str = "7.1.5";
/// The WordPress database schema version RustFolio mirrors.
pub const WP_DB_VERSION: u64 = 61833;
/// RustFolio's own version.
pub const RUSTFOLIO_VERSION: &str = env!("CARGO_PKG_VERSION");
