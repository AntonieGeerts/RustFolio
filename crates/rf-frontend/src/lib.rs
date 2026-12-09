//! # rf-frontend — the front controller and the front-end page shell
//!
//! A port of WordPress 7.1.5's `index.php` → `wp-blog-header.php` (`wp()` + `template-loader.php`),
//! the front-end parts of `default-filters.php` that no earlier crate installs (`wp_robots`,
//! `rsd_link`, `wp_generator`, `wp_site_icon`, `wp_post_preview_js`, `wp_preload_resources`,
//! speculative loading, `wp_ob_end_flush_all`, `_show_post_preview` ...), the template
//! hierarchy resolver (`locate_template()` over the theme directories and
//! `wp-includes/theme-compat`, `locate_block_template()` through rf-theme) and the
//! front-end functions of `comment-template.php` (`comments_template()`, `comment_form()`,
//! `wp_list_comments()`, `Walker_Comment`, `get_comments_number()` ...).
//!
//! ## Modules
//! * [`controller`] — [`controller::front_controller`] (`index.php`),
//!   [`controller::wp_blog_header_php`] / [`controller::wp_activate_php`] (those entry scripts
//!   requested directly), [`controller::wp`]
//!   (`wp()` = `WP::main()` with rf-rewrite's request parser and rf-query's main query,
//!   `handle_404()`, `send_headers()`, `register_globals()`), [`controller::wp_using_themes`],
//!   [`controller::template_loader`]
//!   (template-loader.php: `template_redirect`, HEAD exit, robots / favicon / feeds /
//!   trackbacks, the template hierarchy, `template_include`, `wp_before_include_template`
//!   and the include of the template: block template canvas or `theme-compat/embed.php`),
//!   [`controller::rest_api_loaded`] (`parse_request` → the REST server), [`controller::do_feed`].
//! * [`resolver`] — [`resolver::ThemeTemplateResolver`], rf-query's `TemplateResolver`:
//!   `locate_template()`, `_wp_is_template_path_allowed()`, `locate_block_template()`
//!   (returns `ABSPATH . WPINC . '/template-canvas.php'` like PHP), `render_template()`.
//! * [`head`] — `wp_head` / `wp_footer` callbacks of default-filters.php not ported elsewhere:
//!   `rsd_link()`, `wp_generator()` / `the_generator()` / `get_the_generator()`,
//!   `wp_preload_resources()`, `wp_post_preview_js()`, `_show_post_preview()`, `_set_preview()`
//!   (+ `_wp_preview_terms_filter()`, `_wp_preview_post_thumbnail_filter()`,
//!   `_wp_preview_meta_filter()`),
//!   `wp_print_speculation_rules()` / `wp_get_speculation_rules()` /
//!   `wp_get_speculation_rules_configuration()`, `wp_ob_end_flush_all()`.
//! * [`order`] — re-sorts the boot hooks of `wp_head`, `wp_footer`, `wp_enqueue_scripts`,
//!   `embed_head`, `embed_footer`, `the_content` and `template_redirect` into default-filters.php
//!   order (callbacks registered by several crates in crate order would otherwise run in a
//!   different order within one priority).
//! * [`comments`] — comment-template.php, class-walker-comment.php and
//!   theme-compat/comments.php: [`comments::comments_template`] (+
//!   [`comments::theme_compat_comments`]), [`comments::comment_form`],
//!   [`comments::wp_list_comments`] with [`comments::WalkerComment`] (`paged_walk`, the
//!   max-depth `display_element` override, `html5_comment` / `comment` / `ping`,
//!   `filter_comment_text`), and the template tags `get_comment()`, `get_comment_ID()`,
//!   `get_comment_date()`, `get_comment_time()`, `get_comment_text()`, `comment_text()`,
//!   `get_comments_number()`, `get_comments_number_text()`, `get_comments_link()`,
//!   `get_comment_reply_link()`, `get_post_reply_link()`, `get_cancel_comment_reply_link()`,
//!   `get_comment_id_fields()`, `comment_form_title()`, `_get_comment_reply_id()`,
//!   `get_comment_author_email_link()`, `get_comment_author_IP()`,
//!   `get_comment_author_url_link()`, `get_trackback_url()`, `trackback_rdf()`,
//!   `comments_popup_link()`, `wp_required_field_indicator()`, `wp_required_field_message()`,
//!   `wp_comment_form_unfiltered_html_nonce()`, `_deprecated_file()`. The echoing wrappers
//!   (`comment_ID()`, `comment_date()` …) are not separate functions: callers echo the
//!   getters' result into `ctx`. The data-only
//!   functions (`get_comment_author*()`, `get_comment_class()`, `get_comment_link()`,
//!   `get_comment_pages_count()`) are rf-models'; the comments navigation links rf-rewrite's.

//! ## Public API
//! * [`register`] — boot registration (see "Wiring").
//! * [`FrontendSlots`] — integration slots (see "Wiring").
//! * The module functions above.
//!
//! ## Wiring
//! * Boot: call [`register`] **after every wave-2 crate** (it sorts their `wp_head` /
//!   `wp_footer` / `wp_enqueue_scripts` / `template_redirect` callbacks into WordPress order,
//!   installs the rf-query `TemplateResolver` and registers the front controller with
//!   `Routes::front`). It replaces `crates/rustfolio/src/front.rs`: remove `front::register`
//!   from `register_all` (otherwise the placeholder front controller registered after it wins).
//!   **Call [`order::sort_front_hooks`] again at the very end of the boot** (after
//!   `glue::wire`, plugins, `rf_blocks::init`, `glue::finalize`): callbacks registered after
//!   [`register`] are otherwise left in registration order. Re-running it is harmless.
//! * `WP_USE_THEMES`: [`controller::front_controller`] defines it (index.php) before `wp()`;
//!   PHP defines it before wp-load.php, so a plugin calling `wp_using_themes()` during `init`
//!   sees `false` in RustFolio unless the dispatcher defines it before the bootstrap for
//!   front-controller requests. Only template-loader.php reads it in core.
//! * Slots this crate exposes ([`FrontendSlots`], an App registry; every slot has a
//!   WordPress-plain fallback):
//!   * `set_rest_request` — `define( 'REST_REQUEST', true )` for the integrator's flag sync
//!     (`rustfolio::bootstrap::set_rest_request`). Fallback: sets `ctx.env_mut().rest_request`
//!     and resyncs the wave-1/2 request flags itself ([`controller::sync_request_flags`]).
//!   * `sync_query_flags` — after the main query ran (`rustfolio::glue::sync_query_flags`).
//!     Fallback: [`controller::sync_query_flags`] (same code).
//!   * `render_classic_template` — renders a classic theme PHP template file (theme PHP cannot
//!     run in RustFolio). Fallback: nothing is rendered (see "Not supported").
//!   * `error_response` — the critical-error page for a failed REST request
//!     (`rustfolio::dispatch::error_response`). Fallback: a 500 with WordPress' critical-error text.
//! * Slots this crate consumes: rf-query `TemplateRegistry` (filled here), rf-theme
//!   `ThemeSlots` (query facts, body class, document title — wired by the integrator),
//!   rf-rewrite `RewriteBridges::main_query` (used by `handle_404()` / `redirect_canonical()`).
//!   Feeds are dispatched WordPress' way: `do_feed()` fires `do_feed_{$feed}`; the feeds crate
//!   (rf-feeds) adds those actions (`do_feed_rss2` …). Without them the request ends with
//!   `wp_die( 'This is not a valid feed template.', 404 )` like PHP.
//! * For the comment blocks: rf-blocklib-content's `ContentBlockSlots::comment_form` ←
//!   [`comments::comment_form`] and `ContentBlockSlots::comments_template` ←
//!   `|ctx| comments_template(ctx, "/comments.php", false)` (wired by the integrator; a
//!   wave-3 crate cannot depend on another).
//! * rf-models `CommentTemplateBridges::in_comment_loop` is filled by [`register`] when empty
//!   (`$in_comment_loop` of [`comments::wp_list_comments`]).
//! * rf-login `LoginBridges::main_query_post_id` should be
//!   [`controller::trackback_main_query_post_id`] (runs `wp( array( 'tb' => '1' ) )` for a
//!   direct wp-trackback.php request); the integrator's current closure does not run `wp()`.
//! * `wp_list_comments()` `callback` / `end-callback` arguments name callbacks registered with
//!   [`comments::register_comment_callback`].
//! * Embeds: `is_admin_bar_showing()` (rf-admin) does not check `is_embed()`; the front
//!   controller calls `show_admin_bar( false )` for embeds before `template_redirect`.
//!
//! ## Not supported
//! Classic (PHP) themes: their template files are PHP and cannot run. Every bundled theme of
//! WordPress 7.1.5 that RustFolio ships (Twenty Twenty-Five/-Four/-Three, RustFolio One) is a
//! block theme. A classic theme template chosen by the hierarchy is handed to the
//! `render_classic_template` slot; without an implementation the response body is empty
//! (logged at `warn`). Likewise a theme `comments.php` found by `comments_template()` goes to
//! that slot; without it theme-compat/comments.php is used. Custom `walker` objects for
//! `wp_list_comments()` are not supported (the default `Walker_Comment` is used).

// `WpError` is the error type of the WordPress API surface throughout the workspace.
#![allow(clippy::result_large_err)]

pub mod comments;
pub mod controller;
pub mod head;
pub mod order;
pub mod resolver;

use rf_core::routes::Routes;
use rf_core::{AppBuilder, Ctx, Response, RfError};
use std::sync::Arc;

/// `(ctx)` callback.
pub type CtxFn = Arc<dyn Fn(&Ctx) + Send + Sync>;
/// `(ctx, template path)` renderer of a classic template (echoes into `ctx`).
pub type TemplateRenderFn = Arc<dyn Fn(&Ctx, &str) + Send + Sync>;
/// `(ctx, error) -> response` for a request that failed.
pub type ErrorResponseFn = Arc<dyn Fn(&Ctx, RfError) -> Response + Send + Sync>;

/// Integration slots (App registry, filled by the integrator; see the crate docs, "Wiring").
#[derive(Clone, Default)]
pub struct FrontendSlots {
    /// `define( 'REST_REQUEST', true )` + request-flag resync.
    pub set_rest_request: Option<CtxFn>,
    /// Sync the main query's `is_feed()` / `is_embed()` into the crates' request flags.
    pub sync_query_flags: Option<CtxFn>,
    /// Render a classic theme PHP template.
    pub render_classic_template: Option<TemplateRenderFn>,
    /// The critical-error response.
    pub error_response: Option<ErrorResponseFn>,
}

/// The installed slots (defaults when the registry is missing).
pub fn slots(ctx: &Ctx) -> FrontendSlots {
    ctx.reg::<FrontendSlots>().cloned().unwrap_or_default()
}

/// Mutable access to the slots at boot.
pub fn slots_mut(b: &mut AppBuilder) -> &mut FrontendSlots {
    b.registry::<FrontendSlots>()
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Boot registration: the front controller (`index.php`), the rf-query template resolver, the
/// default-filters.php hooks listed in [`head::register_hooks`], `parse_request` →
/// `rest_api_loaded`, and the WordPress order of the front-end hooks ([`order::sort_front_hooks`]).
/// Must run after every wave-2 crate's `register()`.
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    b.registry::<FrontendSlots>();
    b.registry::<Routes>()
        .front(Arc::new(controller::front_controller))
        .script("wp-blog-header.php", Arc::new(controller::wp_blog_header_php))
        // Replaces rf-login's handler (registered earlier): it runs wp-blog-header.php first.
        .script("wp-activate.php", Arc::new(controller::wp_activate_php));
    rf_query::template::set_template_resolver(b, Arc::new(resolver::ThemeTemplateResolver));
    // default-filters.php: add_action( 'parse_request', 'rest_api_loaded' ).
    b.hooks
        .add_action("parse_request", "rest_api_loaded", 10, |ctx, _| {
            controller::rest_api_loaded(ctx)
        });
    head::register_hooks(b);
    comments::register_hooks(b);
    order::sort_front_hooks(&mut b.hooks);
}
