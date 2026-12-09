//! RustFolio server library: the WordPress bootstrap (`wp-settings.php`), the integration
//! glue between the crates, request dispatch and the HTTP layer.
//!
//! * [`boot`] — process start: config, database, [`boot::register_all`] (every crate's
//!   `register()` in `wp-settings.php` order), freeze the [`rf_core::App`].
//! * [`glue`] — connects the pluggable slots the crates expose to each other.
//! * [`bootstrap`] — the per-request part of `wp-settings.php` (request flags,
//!   `plugins_loaded` … `init` … `wp_loaded`).
//! * [`dispatch`] — routes a request to its entry-script handler (`rf_core::routes::Routes`).
//! * [`front`] — shortcuts to rf-frontend's front controller (`index.php`: `wp()` +
//!   template-loader.php), registered by [`boot::register_all`].
//! * [`branding`] — the switchable RustFolio branding layer (`RUSTFOLIO_BRANDING`).
//! * [`http_server`] — axum front: request conversion, limits, dispatch on the worker pool.
//! * [`server`] — accept loop (connection cap, header timeout), worker pool, limit settings.
//! * [`static_files`] — static delivery (conditional/range requests, streaming, `.htaccess`).
//!
//! Tests and tools build the same application with
//! `rf_core::testing::test_builder(db)` + [`boot::register_all`].

pub mod boot;
pub mod bootstrap;
pub mod dispatch;
pub mod branding;

/// The front controller lives in rf-frontend; these shortcuts keep the paths tests use.
pub mod front {
    pub use rf_frontend::controller::{front_controller, rest_api_loaded};

    /// `wp()` with no query arguments (`$wp->main( '' )`).
    pub fn wp(ctx: &rf_core::Ctx) -> rf_core::RfResult<()> {
        rf_frontend::controller::wp(ctx, &rf_core::json!(""))
    }
}
pub mod glue;
pub mod http_server;
pub mod server;
pub mod static_files;
