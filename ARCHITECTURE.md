# RustFolio — architecture & contributor guide

RustFolio is a 1:1 re-implementation of **WordPress 7.1.5** in Rust. Goals:

* **Same database**: identical schema, option names/values, meta keys, serialized formats.
  An existing WordPress database works unchanged, and vice versa.
* **Same URLs and same output**: front end, wp-admin, wp-login.php, REST API (`/wp-json/`),
  feeds, sitemaps, XML-RPC — byte-for-byte identical HTML/JSON where practical.
* **Same browser assets**: WordPress' static JS/CSS/images (block editor, admin CSS, block
  library styles, themes' assets) are served unchanged from `web/`. All server-side logic
  that PHP performed is re-implemented in Rust. **No PHP is ever executed.** PHP files that
  are pure data (`blocks-json.php`, `*.asset.php`, theme `patterns/*.php`) are *read* as data.
* **Plugins** are Rust crates implementing `rf_core::plugin::Plugin`.

## Layout

```
rustfolio/
  Cargo.toml            workspace; all shared dependency versions live here
  web/                  web root: wp-admin/ wp-includes/ wp-content/ (copied from WordPress 7.1.5;
                        static files are served from here, .php files are never served)
  crates/
    rf-core             foundation (App, Ctx, Db, hooks, options, PHP serialize, http types, URLs)
    rf-formatting       formatting.php, kses.php, shortcodes.php (esc_*, sanitize_*, wpautop, wptexturize ...)
    rf-l10n             l10n.php, WP_Locale, date/time (wp_date, mysql2date, PHP date() formats), translations
    rf-models           posts, meta, post types, terms, taxonomies, comments, users, roles, capabilities
    rf-auth             passwords, auth cookies, sessions, nonces, application passwords, authentication
    rf-schema           DB schema, dbDelta, populate_options/roles, wp_install, upgrades
    rf-html             HTML API (WP_HTML_Tag_Processor/Processor), entity decoding, Interactivity API SSR
    rf-blocks           block parser/serializer, block type registry, WP_Block rendering, patterns registry, bindings, hooks
    rf-themejson        WP_Theme_JSON, resolver, global styles/settings, global stylesheet
    rf-assets           WP_Scripts/WP_Styles/script modules, default scripts/styles/packages, printing
    --- wave 2 (depend on rf-core + any wave-1 crate) ---
    rf-query            WP_Query, WP_Tax_Query, conditional tags, the Loop, template hierarchy, post-template.php
    rf-rewrite          WP_Rewrite, rewrite rules, WP::parse_request/send_headers, link-template.php, url_to_postid
    rf-theme            WP_Theme, theme mods/supports, block templates & parts, theme patterns, bundled themes' functions.php
    rf-supports         block supports (wp-includes/block-supports/*): colors, typography, layout, duotone, ...
    rf-rest             REST API server/request/response, rest-api.php, schema validation, core wp/v2 controllers
    rf-media            uploads, image editing & sizes, attachment metadata, img tags/srcset, media shortcodes, embeds
    rf-login            wp-login.php, mail, registration, comments-post, cron runner, robots/favicon, misc entry scripts
    rf-admin            wp-admin framework (admin bootstrap, menu, header/footer, screens, list tables, settings API,
                        admin-ajax), dashboard and the non-editor admin screens
    rf-xmlrpc           xmlrpc.php (WP_XMLRPC_Server, IXR)
    --- wave 3 ---
    rf-blocklib*, rf-frontend (front controller, template canvas, wp_head/wp_footer, feeds, sitemaps,
    canonical), rf-rest-site, rf-admin-content ...
    rustfolio           the server binary: HTTP, static files, bootstrap (wp-settings.php), routing, glue
```

Dependency rule: crates only depend on crates of an *earlier wave* (plus rf-core). Crates of
the same wave never depend on each other: when you need something a sibling crate will
provide, expose a small hook/registry slot in your own crate (or use a WordPress filter) and
document it for the integrator.

## The PHP source

The pristine WordPress 7.1.5 PHP source is at **`/var/www/wprust/wordpress/`** (read-only:
never modify it). Port behavior from it faithfully: same function semantics, same filter and
action names and arguments, same output markup, same defaults. Keep WordPress' names for
functions (`wp_insert_post`, `esc_html`, `get_option` ...), so the codebase is navigable by
anyone who knows WordPress. Each Rust function's doc comment should name the PHP function it
ports.

## Reference installations (for differential testing)

* MySQL 8 dev server: `127.0.0.1:3307`, user `wp`, password `wp` (root has no password).
  If it is down: `/var/www/wprust/.devdb/start.sh`.
* `wp_ref` database + http://127.0.0.1:8081 — pristine PHP WordPress install. **Never modify.**
* `wp_eval` database + http://127.0.0.1:8082 — a *mutable* PHP WordPress (admin/admin).
* **`/var/www/wprust/reference/wp-php '<php code>'`** runs PHP inside fully-loaded WordPress
  (on `wp_eval`). Use it to obtain ground truth for tests, e.g.
  `wp-php 'echo wpautop("a\n\nb");'` or `wp-php 'echo json_encode(get_post_type_object("page"));'`.
  `WP_USER=1 wp-php '...'` runs as the admin user.
* Rust tests that need a DB: `rf_core::testing::test_builder("rf_test_<crate>_<name>")` creates a
  fresh copy of `wp_ref` (use a **unique db name per test** — tests run in parallel).

Write tests that compare RustFolio output with outputs captured from the reference (hard-code
the expected strings produced by `wp-php`, or call `wp-php` from a test-only helper if
convenient — tests must not fail just because PHP is unavailable: skip gracefully).

## Core concepts (rf-core)

* `App` — process-wide, immutable after boot: `cfg`, `db()`, boot `hooks`, typed registries
  (`app.get::<PostTypeRegistry>()`), plugins. Built via `AppBuilder`; every crate exposes
  `pub fn register(b: &mut AppBuilder)` that installs its registries/hooks.
* `Ctx` — per request (sync, single-threaded): `req` (Request), `db()`, `hooks` (copy-on-write
  view of the boot hooks), `cache` (object cache), `st::<T>()` typed per-request state
  (`Rc<RefCell<T>>`), `current_user_id()`, `header()/status()/set_cookie()`. WordPress globals
  (`$post`, `$wp_query`, enqueued scripts ...) become per-request state types.
  * Request flags: `ctx.env()` / `ctx.env_mut()` → `ReqEnv { is_admin, pagenow, doing_ajax,
    doing_cron, rest_request, xmlrpc_request, iframe_request, installing, typenow, taxnow,
    hook_suffix, .. }`; shortcuts `ctx.is_admin()`, `ctx.installing()`.
  * Output: PHP `echo` → `ctx.echo(s)`; `ob_start()` → `ctx.ob_start()` / `ctx.ob_start_with(cb)`,
    `ctx.ob_get_clean()`, `ctx.ob_end_flush()`, `ctx.capture(|| ...)`, `ctx.take_output()`.
    Template-style code (admin screens, login page, templates) echoes into the buffer and the
    handler returns `Response::html(ctx.take_output())`.
  * `exit`: `ctx.exit(Some(resp))` / `ctx.exit(None)` from anywhere (also inside hook callbacks;
    remaining callbacks are skipped). Handlers call `ctx.check_exit()?` after running hooks.
* Routing: `rf_core::routes::Routes` registry — `b.registry::<Routes>().script("wp-login.php", h)`
  for PHP entry scripts (`wp-admin/edit.php`, `wp-admin/admin-ajax.php`, `xmlrpc.php` ...) and
  `.front(h)` for `index.php` (permalinks, REST, feeds). `Handler = Arc<dyn Fn(&Ctx) -> RfResult<Response>>`.
* Boot-time filters: `AppBuilder::with_ctx(|ctx| ...)` gives a temporary Ctx during registration.
* `Value` = `serde_json::Value` with ordered maps — the PHP `mixed` equivalent.
  `rf_core::php::{serialize, unserialize, maybe_serialize, maybe_unserialize, truthy, intval}`.
  `rf_core::phpdata::parse_php_return()` reads PHP data files.
* Hooks: `rf_core::hooks::{apply_filters, apply_filters_str, do_action, do_action_ref, add_filter,
  add_action, remove_filter, has_filter_id, get_callback, add_filter_arc, hook_version, did_action,
  did_filter ...}`. Use the exact WordPress hook names and argument order. Callbacks have string
  ids for removal/lookup. Iteration matches `WP_Hook` (callbacks added/removed at other priorities
  while a hook runs are honoured); the `all` hook is supported.
* Errors: `RfResult<T>`; `RfError::Halt(Box<Response>)` = `wp_die()`/`exit` (use `rf_auth::die::wp_die`
  for WordPress' die pages); `RfError::Wp(Box<WpError>)`; `WpError` = `WP_Error`.
* DB: `ctx.db().get_results(sql, params)` → `Vec<DbRow>` (string values like `$wpdb`); `?`
  placeholders; `ctx.db().posts()` etc. for prefixed table names.
* Options: `rf_core::options::{get_option, update_option, add_option, delete_option, get_transient,
  get_site_option ...}` — a faithful port of option.php (alloptions/notoptions caching, autoload
  rules, `sanitize_option()` via the `OptionSanitizer` registry slot, `WP_HOME`/`WP_SITEURL`).
* URLs: `rf_core::links::{home_url, site_url, admin_url, includes_url, content_url, rest_url ...}`.
* JSON output must match PHP: use `rf_core::util::wp_json_encode` / `php_json_encode(v, JsonFlags)`
  (escapes `/` and unicode like PHP, PHP float formatting, `0..n-1` keyed objects → lists).
  PHP `(string)$float` → `rf_core::php::float_to_string` (precision 14).
* Query strings: `rf_core::util::{add_query_arg, add_query_arg_values, remove_query_arg,
  wp_build_query, http_build_query_ex, build_query}` behave like WordPress (existing query
  re-encoded).
* Request data is NOT slashed (no magic quotes); never add `wp_unslash`/`wp_slash` semantics.
* Server is synchronous per request (handlers run in a blocking thread). No async in library crates.

## Conventions

* Rust 2024 edition, `cargo fmt`. No `unsafe`. No panics on bad input in request paths.
* Prefer straightforward ports over clever abstractions; keep WordPress' structure.
* Hard-coded strings that are translatable in WP go through `rf_l10n::__()` etc. once rf-l10n
  exists; wave-1 crates (which cannot depend on rf-l10n) keep English strings verbatim.
* Each crate has unit tests; aim for coverage of the behaviors you port.
* When working in parallel with other agents: only edit files of the crate/modules you own.
  Use your own target dir to avoid build-lock contention:
  `CARGO_TARGET_DIR=/var/www/wprust/rustfolio/target-<crate> cargo test -p <crate>`.
  If you need a new dependency, add it to `[workspace.dependencies]` in the root Cargo.toml only
  if it isn't there yet (keep that edit minimal), then `dep.workspace = true` in your crate.
