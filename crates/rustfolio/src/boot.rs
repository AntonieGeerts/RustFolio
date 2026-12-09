//! Boot sequence — the process-wide half of `wp-settings.php`: load config, connect, let
//! every crate register its registries and hooks (in WordPress' load order), wire the
//! crates to each other ([`crate::glue`]) and freeze the App.
//!
//! The per-request half (request flags, `plugins_loaded` … `init` … `wp_loaded`) is
//! [`crate::bootstrap`].

use rf_core::{App, AppBuilder, Config, Db, RfResult};
use std::path::PathBuf;
use std::sync::Arc;

/// Boot from `RUSTFOLIO_WEB_ROOT` (default `./web`) and its wp-config.php (or the
/// `RUSTFOLIO_DB_*` / `WORDPRESS_DB_*` environment). Refuses unresolvable configurations
/// (see [`Config::load`]).
pub fn boot() -> RfResult<Arc<App>> {
    boot_from(web_root())
}

/// [`boot`] for an explicit web root. The DB pool gets one connection per request worker
/// (`RUSTFOLIO_WORKERS`, default 2 × CPUs), clamped by [`Db::connect_with`].
pub fn boot_from(web_root: PathBuf) -> RfResult<Arc<App>> {
    let cfg = Config::load_from(web_root).map_err(|e| rf_core::RfError::other(e.to_string()))?;
    let workers = crate::server::ServerOptions::from_env().map(|o| o.workers).unwrap_or_else(|_| crate::server::ServerOptions::default().workers);
    let db = Db::connect_with(&cfg, workers)?;
    let mut b = AppBuilder::new(cfg, Some(db));
    register_all(&mut b);
    if std::env::var("RUSTFOLIO_DEBUG_ROUTES").is_ok_and(|v| v == "1") {
        crate::dispatch::register_debug_routes(&mut b);
    }
    Ok(b.build())
}

/// The web root the server runs from (`RUSTFOLIO_WEB_ROOT`, default `./web`, like
/// [`Config::load`]).
pub fn web_root() -> PathBuf {
    std::env::var("RUSTFOLIO_WEB_ROOT").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("web"))
}

/// How the server booted.
pub enum Booted {
    /// `wp-config.php` found: the normal App.
    Normal(Arc<App>),
    /// No `wp-config.php` (wp-load.php's setup-config redirect mode): an App without a
    /// database that answers every dynamic request with `rf_install::no_config::handle`,
    /// plus the signal setup-config.php raises once it wrote (or found) a configuration.
    NoConfig(Arc<App>, rf_install::ReloadSignal),
}

/// Boot in the mode the web root calls for: [`boot`] when a `wp-config.php` exists
/// (`rf_install::config::locate_wp_config`, which honours `RUSTFOLIO_CONFIG`) or the
/// database is configured through the environment, otherwise the no-config App. A
/// `RUSTFOLIO_CONFIG` path that does not exist yet is where setup-config.php writes the
/// file (e.g. a persistent volume in a container).
pub fn boot_any() -> RfResult<Booted> {
    let root = web_root();
    if rf_install::config::locate_wp_config(&root).is_some() || Config::env_db_configured() {
        return boot().map(Booted::Normal);
    }
    let (app, signal) = boot_no_config(root);
    Ok(Booted::NoConfig(app, signal))
}

/// The no-config App (rf-install docs, "no config" mode): no database, the usual crate
/// registrations (they work without a database) and the installer routes.
pub fn boot_no_config(web_root: PathBuf) -> (Arc<App>, rf_install::ReloadSignal) {
    let mut b = rf_install::no_config::no_config_builder(web_root);
    register_all(&mut b);
    let signal = rf_install::config::reload_signal(&mut b);
    (b.build(), signal)
}

/// Registers every crate, in an order equivalent to WordPress' load order
/// (`wp-settings.php` includes, then `default-filters.php`, then the `init`-time
/// registrations), and wires them together.
///
/// The order matters wherever two crates hook the same tag at the same priority
/// (WordPress runs them in `add_filter()` order) and for registries filled by several
/// crates (block types, routes, providers).
///
/// ## Adding a wave-2/3 crate
/// 1. Add `rf-xxx.workspace = true` to `crates/rustfolio/Cargo.toml`.
/// 2. Uncomment its `register()` call below (keep the position: it mirrors the PHP include
///    order). Crates that attach block render callbacks / block supports (`rf_supports`,
///    `rf_theme`, `rf_media`, block library crates) must register *before*
///    [`rf_blocks::init`].
/// 3. Replace the matching interim wiring in [`crate::glue`] (see the TODO list there).
/// 4. Per-request integration, if any, goes through the existing entry points instead of new
///    bootstrap steps (the bootstrap only fires WordPress' actions):
///    * front controller (rf-frontend): `Routes::front(...)`;
///      entry scripts (rf-login, rf-admin, rf-xmlrpc): `Routes::script("wp-login.php", ...)`.
///      [`crate::dispatch`] picks them up; no change there.
///    * rf-rest: call [`crate::bootstrap::set_rest_request`] when `rest_api_loaded()` decides
///      the request is a REST request (it resyncs every crate's request flags).
///    * rf-admin: set `ctx.env_mut().{typenow, taxnow, hook_suffix}` in its admin bootstrap
///      and call [`crate::glue::sync_request_flags`].
///    * rf-query: is_feed()/is_embed() → `rf_auth::request::update_request_flags` /
///      `rf_assets::env::set_request_flags` after `WP_Query` parsing (see glue's TODO).
/// 5. Run `cargo test -p rustfolio` (integration tests against wp-php) and
///    `cargo run --release -p rustfolio --example bench_bootstrap`.
pub fn register_all(b: &mut AppBuilder) {
    register_all_with(b, |_| {});
}

/// [`register_all`] with extra registrations inserted after the wave-2 crates and before the
/// wave-3 crates, glue, plugin boot and `rf_blocks::init`. Wave-3 crates use this in their
/// tests (`register_all_with(&mut b, my_crate::register)`): every wave-3 `register()` is
/// idempotent, so a crate registered by `extra` keeps its (earlier) position and its later
/// built-in registration is a no-op. Glue fills a wave-3 slot only when `extra` left it empty.
pub fn register_all_with(b: &mut AppBuilder, extra: impl FnOnce(&mut AppBuilder)) {
    // wp-settings.php: l10n.php + WP_Textdomain_Registry + WP_Locale_Switcher (loaded early,
    // before default-filters.php).
    rf_l10n::register(b);
    // formatting.php, kses.php, shortcodes.php (+ their default-filters.php hooks).
    rf_formatting::register(b);
    // html-api/*, interactivity-api/* (WP_Interactivity_API::add_hooks()).
    rf_html::register(b);
    // post.php, meta.php, taxonomy.php, comment.php, user.php, capabilities.php, class-wp-roles.php;
    // the `init`@0 registrations (create_initial_post_types/taxonomies) happen at boot.
    rf_models::register(b);
    // pluggable.php / user.php authentication (determine_current_user, authenticate).
    rf_auth::register(b);
    // wp-admin/includes/schema.php + upgrade.php (no hooks).
    rf_schema::register(b);
    // class-wp-theme-json*.php, global-styles-and-settings.php, style-engine, fonts.
    rf_themejson::register(b);
    // script-loader.php, functions.wp-scripts.php / -styles.php, script-modules.php.
    rf_assets::register(b);
    // blocks.php, class-wp-block-*.php, block-patterns.php, block-bindings.php.
    rf_blocks::register(b);

    // ---- wave 2 ----
    // class-wp-rewrite.php, class-wp.php, link-template.php, rewrite.php, canonical.php
    // (after rf-models: fills `ContentBridges::get_permalink`).
    rf_rewrite::register(b);
    // class-wp-query.php, query.php, post-template.php, template.php (after rf-l10n,
    // rf-formatting, rf-models; keeps rf-rewrite's permalink bridge).
    rf_query::register(b);
    // theme.php, class-wp-theme.php, block-template*.php, bundled themes' functions.php
    // (after rf-blocks, rf-themejson, rf-assets, rf-models).
    rf_theme::register(b);
    // block-supports/* (before rf_blocks::init: attaches the support `apply`s).
    rf_supports::register(b);
    // media.php, embed.php, class-wp-oembed*.php, async-upload.php.
    rf_media::register(b);
    // rest-api.php, rest-api/* (after rf-models, rf-auth, rf-blocks).
    rf_rest::register(b);
    // wp-login.php, wp-mail.php, comments-post, trackback, signup/activate, cron, robots.
    rf_login::register(b);
    // wp-admin/* (admin.php bootstrap, admin-ajax, screens).
    rf_admin::register(b);
    // xmlrpc.php (after rf-auth: hooks `determine_current_user`).
    rf_xmlrpc::register(b);

    // ---- extra registrations (wave-3 crates under test) ----
    extra(b);

    // ---- wave 3 ----
    // wp-includes/blocks/*.php (render callbacks before `rf_blocks::init`). PHP includes the
    // block files alphabetically; their priority-10 `render_block_data` filters (gallery <
    // latest-posts < navigation < query) touch different blocks, so crate order is free.
    rf_blocklib_content::register(b);
    rf_blocklib_query::register(b);
    rf_blocklib_site::register(b);
    // widgets.php, class-wp-widget*.php, widgets/*, nav-menu*.php (after rf-blocks, rf-theme,
    // rf-formatting; before `rf_blocks::init`).
    rf_widgets::register(b);
    // REST controllers of the site editor, menus, widgets, themes, plugins … (after rf-rest).
    rf_rest_site::register(b);
    // feed.php, feed templates, sitemaps, embed head (after the wave-2 crates: replaces rf-admin's
    // `rss2_head` generator and moves rf-rewrite's `embed_head` canonical).
    rf_feeds::register(b);
    // index.php → wp() + template-loader.php, wp_head/wp_footer callbacks, comment-template.php
    // (after every wave-2 crate; replaces the earlier placeholder front controller).
    rf_frontend::register(b);
    // wp-admin content screens (edit.php, post.php, upload.php …) and site screens (themes,
    // plugins, site editor, customizer, site health …), both after rf-admin (routes and ajax
    // handlers are last-wins).
    rf_admin_content::register(b);
    rf_admin_site::register(b);

    // ---- side crates ----
    // setup-config.php, install.php, upgrade.php, maint/repair.php.
    rf_install::register(b);
    // wp-content/plugins/hello.php (a `Plugin`, booted with the other plugins below).
    if !b.plugins.iter().any(|p| p.file() == rf_install::hello_dolly::FILE) {
        rf_install::hello_dolly::register(b);
    }

    // Integration of the crates above (slots, bridges, rf_* hooks; see glue, glue::wave2 and
    // glue::wave3).
    crate::glue::wire(b);

    // The RustFolio branding layer (`RUSTFOLIO_BRANDING`, off in parity tests).
    crate::branding::register(b);

    // Plugins (`Plugin::boot` for every installed plugin; activation is checked per request).
    for p in b.plugins.clone() {
        p.boot(b);
    }

    // `init`: register the core block types (needs every render callback / support attached).
    rf_blocks::init(b);

    // Copy boot registrations made by several crates into the consumers that keep their own
    // view of them (block types/styles for theme.json, block assets for the script loader).
    crate::glue::finalize(b);

    // The front-end hooks registered after rf-frontend (glue, plugins, `init`) back into
    // default-filters.php order.
    rf_frontend::order::sort_front_hooks(&mut b.hooks);
}
