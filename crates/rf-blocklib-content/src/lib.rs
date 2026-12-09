//! # rf-blocklib-content — the content, comment and media blocks of the block library
//!
//! A port of the server-side parts (`wp-includes/blocks/*.php`) of WordPress 7.1.5's
//! dynamic / render-filtered core blocks that are neither site/navigation blocks
//! (rf-blocklib-site) nor query/post blocks (rf-blocklib-query).
//!
//! ## Blocks
//! * Comments ([`comments`], [`comment_template`]): `core/comments` (+ the legacy
//!   `core/post-comments`), `core/comment-template`, `core/comment-author-name`,
//!   `core/comment-content`, `core/comment-date`, `core/comment-edit-link`,
//!   `core/comment-reply-link`, `core/comments-title`, `core/comments-pagination`
//!   (+ `-next`, `-previous`, `-numbers`), `core/post-comments-form`,
//!   `core/post-comments-count`, `core/post-comments-link`, `core/latest-comments`,
//!   `core/avatar`.
//! * Media ([`media`]): `core/image` (+ lightbox / Interactivity API, `block_core_image_print_lightbox_overlay`),
//!   `core/gallery` (+ dynamic sources, `render_block_data` / `render_block_context` filters),
//!   `core/cover` (+ embed backgrounds), `core/file`, `core/video`, `core/playlist`,
//!   `core/playlist-track`, `core/media-text`.
//! * Text ([`text`]): `core/paragraph` (`render_block_core/paragraph` filter), `core/heading`,
//!   `core/list`, `core/details` (`render_block_core/details` filter), `core/button`,
//!   `core/shortcode`, `core/footnotes` (+ the revision filters), `core/icon` (+ the icons API:
//!   [`text::IconsRegistry`], [`text::wp_get_icon`]).
//! * Interactivity ([`interactive`]): `core/accordion`, `core/accordion-item`, `core/tabs`
//!   (+ `render_block_context`), `core/tab-list`, `core/tab-panel`.
//!
//! The other `wp-includes/blocks/*.php` files belong to: rf-blocklib-site (`archives`,
//! `block`, `breadcrumbs`, `calendar`, `categories`, `home-link`, `loginout`, `navigation*`,
//! `navigation-overlay-close`, `page-list(-item)`, `pattern`, `rss`, `search`, `site-logo`,
//! `site-tagline`, `site-title`, `social-link`, `tag-cloud`, `template-part`),
//! rf-blocklib-query (`query*`, `post-*` except the comment ones above, `latest-posts`,
//! `read-more`, `term-*`, `terms-query` render, `query-total`, `query-title`,
//! `query-no-results`) and rf-widgets (`legacy-widget`, `widget-group`). `core/embed` has no
//! PHP render callback (its output comes from rf-media's `autoembed` on `the_content`).
//! `core/avatar` (blocks/avatar.php) is also attached by rf-blocklib-query; both are ports
//! of the same PHP and the crate registered last wins (keep one of them).
//!
//! ## Public API
//! * [`register`] — boot registration (see "Wiring"); [`render_callbacks`] — the callbacks
//!   by block name.
//! * [`ContentBlockSlots`] (+ [`CommentFormFn`], [`CommentsTemplateFn`],
//!   [`text::GetIconFn`]) — integration slots.
//! * Every render callback / filter of the block files as a public function with its
//!   WordPress name in [`comments`], [`media`], [`text`], [`interactive`].
//! * Local ports of the template tags the blocks need (rf-frontend owns the canonical ones):
//!   [`comment_template`] (`comment_form`, `get_comment_reply_link`,
//!   `get_cancel_comment_reply_link`, `get_comment_id_fields`, `comment_form_title`,
//!   `get_comment_text`, `get_comment_date`, `get_comments_number`, `get_comments_link`,
//!   `wp_get_unapproved_comment_author_email`, `post_password_required`,
//!   `build_comment_query_vars_from_block`, `get_comments_pagination_arrow` …) and
//!   [`media::get_the_post_thumbnail`] / [`media::get_the_post_thumbnail_url`] /
//!   [`media::get_post_thumbnail_id`].
//! * The icons API: [`text::IconsRegistry`] (App registry, the core collection from
//!   `icon-library-manifest.php`), [`text::wp_get_icon`].
//! * [`text::register_block_core_footnotes_post_meta`] — the `footnotes` meta registration
//!   (`init`@20; call it once every post type is registered).
//! * [`enqueue_script`] / [`enqueue_script_module`] — `wp_enqueue_script( $handle )` /
//!   `wp_enqueue_script_module( $id )` shorthands.
//!
//! ## Wiring
//! * Boot: call [`register`] after the wave-1 and wave-2 crates and **before
//!   `rf_blocks::init`** (it attaches render callbacks with `rf_blocks::attach_render_callback`,
//!   which works before or after the block types are registered; `core/post-comments` is
//!   recreated by rf-blocks at `init` and gets the `core/comments` callback attached here).
//!   With `rustfolio::boot::register_all_with(&mut b, rf_blocklib_content::register)` this
//!   holds. File-level hooks added (WordPress priorities): `comment_form_defaults`
//!   (`comments_block_form_defaults`), `render_block_core/paragraph`,
//!   `render_block_core/details`, `render_block_data` (gallery `data-id`),
//!   `render_block_context` (gallery id, tabs), `_wp_post_revision_fields`,
//!   `_wp_post_revision_field_footnotes`, and default-filters.php's `comment_form` →
//!   `wp_comment_form_unfiltered_html_nonce` (rf-frontend registers the same id; the later
//!   registration replaces the earlier, both are the same code). `rustfolio::glue` also
//!   registers an identical `block_core_paragraph_add_class` with the same id/priority.
//!   The icons of `wp-includes/assets/icon-library-manifest.php` are registered at boot.
//! * Slots exposed ([`ContentBlockSlots`], an App registry, all `Option`; fallbacks in brackets):
//!   * `comment_form(ctx, args, post_id)` — rf-frontend's `comment_form()` [local port
//!     [`comment_template::comment_form_local`]].
//!   * `comments_template(ctx)` — rf-frontend's `comments_template()` with its defaults
//!     (`comments_template( '/comments.php', false )`) for the legacy `core/comments` /
//!     `core/post-comments` rendering [nothing is rendered inside the wrapper; logged at
//!     `warn`]. The block adds/removes `deprecated_file_trigger_error` → `__return_false`
//!     around the call like WordPress.
//!   * `wp_get_icon(ctx, name, {size, class, label})` — an icons API owner [local
//!     [`text::IconsRegistry`]].
//! * Consumed (wave 1/2 only): rf-blocks' render pipeline, rf-html's Interactivity API,
//!   rf-assets (scripts, modules, block styles), rf-themejson (global settings/styles, style
//!   engine), rf-rewrite (links, comment pagination, avatars), rf-media (attachment images,
//!   oEmbed), rf-models (comments, attachments, meta), rf-query (global post / comment state),
//!   rf-theme (block-theme checks, theme supports), rf-auth (nonces, logout URL).
//!
//! ## Tests
//! `tests/` renders block markup through the full app and through the reference PHP
//! WordPress (`tests/php/render.php`, same scratch database) as the same front-end request
//! (optionally with cookies) and compares byte-for-byte: plain and pretty permalinks, paged /
//! threaded / unthreaded / oldest-first comments, logged in / out, commenter cookies,
//! moderation-hash previews, password-protected posts, three bundled themes. Only
//! `uniqid()` ids (image lightbox `imageId` / `data-wp-key`, gallery `galleryId`) are
//! normalized; nonces match without normalization (same user, no session) and comment dates
//! are fixed in the seed data.
//!
//! ## Not ported
//! The legacy `core/comments` (`legacy: true`) / `core/post-comments` body: it is
//! `comments_template()` + `theme-compat/comments.php` + `wp_list_comments()` /
//! `Walker_Comment` (rf-frontend). Without the `comments_template` slot the block renders its
//! wrapper with an empty body.

// `WpError` is the error type of the WordPress API surface throughout the workspace.
#![allow(clippy::result_large_err)]

pub mod comment_template;
pub mod comments;
pub mod interactive;
pub mod media;
pub mod text;
mod util;

use rf_blocks::{Block, RenderCallback};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

/// `(ctx, args, post_id)` — `comment_form( $args, $post )` (echoes).
pub type CommentFormFn = Arc<dyn Fn(&Ctx, &Value, u64) + Send + Sync>;
/// `(ctx)` — `comments_template()` (echoes).
pub type CommentsTemplateFn = Arc<dyn Fn(&Ctx) + Send + Sync>;

/// Integration slots (App registry; see the crate docs, "Wiring").
#[derive(Clone, Default)]
pub struct ContentBlockSlots {
    /// `comment_form()` (rf-frontend).
    pub comment_form: Option<CommentFormFn>,
    /// `comments_template()` (rf-frontend).
    pub comments_template: Option<CommentsTemplateFn>,
    /// `wp_get_icon()`.
    pub wp_get_icon: Option<text::GetIconFn>,
    /// `WP_Icons_Registry::get_instance()->get_registered_icon( $name )['content']` from a
    /// shared registry (rf-rest-site's icons API, so `core/icon` sees icons registered at
    /// runtime). Fallback: the local [`text::IconsRegistry`].
    pub get_icon_content: Option<text::GetIconContentFn>,
}

/// `wp_enqueue_script( $handle )` for an already registered handle.
pub fn enqueue_script(ctx: &Ctx, handle: &str) {
    rf_assets::scripts::wp_enqueue_script(
        ctx,
        handle,
        "",
        &[],
        Value::Bool(false),
        Default::default(),
    );
}

/// `wp_enqueue_script_module( $id )` for an already registered module.
pub fn enqueue_script_module(ctx: &Ctx, id: &str) {
    rf_assets::script_modules::wp_enqueue_script_module(
        ctx,
        id,
        "",
        vec![],
        Value::Bool(false),
        Default::default(),
    );
}

fn cb(f: fn(&Ctx, &Value, &str, &Block) -> String) -> RenderCallback {
    Arc::new(f)
}

/// The render callbacks of this crate, by block name.
pub fn render_callbacks() -> Vec<(&'static str, RenderCallback)> {
    vec![
        ("core/comments", cb(comments::render_block_core_comments)),
        (
            "core/post-comments",
            cb(comments::render_block_core_comments),
        ),
        (
            "core/comment-template",
            cb(comments::render_block_core_comment_template),
        ),
        (
            "core/comment-author-name",
            cb(comments::render_block_core_comment_author_name),
        ),
        (
            "core/comment-content",
            cb(comments::render_block_core_comment_content),
        ),
        (
            "core/comment-date",
            cb(comments::render_block_core_comment_date),
        ),
        (
            "core/comment-edit-link",
            cb(comments::render_block_core_comment_edit_link),
        ),
        (
            "core/comment-reply-link",
            cb(comments::render_block_core_comment_reply_link),
        ),
        (
            "core/comments-pagination",
            cb(comments::render_block_core_comments_pagination),
        ),
        (
            "core/comments-pagination-next",
            cb(comments::render_block_core_comments_pagination_next),
        ),
        (
            "core/comments-pagination-numbers",
            cb(comments::render_block_core_comments_pagination_numbers),
        ),
        (
            "core/comments-pagination-previous",
            cb(comments::render_block_core_comments_pagination_previous),
        ),
        (
            "core/comments-title",
            cb(comments::render_block_core_comments_title),
        ),
        (
            "core/post-comments-count",
            cb(comments::render_block_core_post_comments_count),
        ),
        (
            "core/post-comments-form",
            cb(comments::render_block_core_post_comments_form),
        ),
        (
            "core/post-comments-link",
            cb(comments::render_block_core_post_comments_link),
        ),
        (
            "core/latest-comments",
            cb(comments::render_block_core_latest_comments),
        ),
        // `core/avatar` is attached by rf-blocklib-query (one owner of blocks/avatar.php in the
        // app); [`comments::render_block_core_avatar`] is the identical comment-context port.
        ("core/image", cb(media::render_block_core_image)),
        ("core/gallery", cb(media::block_core_gallery_render)),
        ("core/cover", cb(media::render_block_core_cover)),
        ("core/file", cb(media::render_block_core_file)),
        ("core/video", cb(media::render_block_core_video)),
        ("core/playlist", cb(media::render_block_core_playlist)),
        (
            "core/playlist-track",
            cb(media::render_block_core_playlist_track),
        ),
        ("core/media-text", cb(media::render_block_core_media_text)),
        ("core/heading", cb(text::block_core_heading_render)),
        ("core/list", cb(text::block_core_list_render)),
        ("core/button", cb(text::render_block_core_button)),
        ("core/shortcode", cb(text::render_block_core_shortcode)),
        ("core/footnotes", cb(text::render_block_core_footnotes)),
        ("core/icon", cb(text::render_block_core_icon)),
        (
            "core/accordion",
            cb(interactive::render_block_core_accordion),
        ),
        (
            "core/accordion-item",
            cb(interactive::block_core_accordion_item_render),
        ),
        (
            "core/tabs",
            cb(interactive::block_core_tabs_render_block_callback),
        ),
        (
            "core/tab-list",
            cb(interactive::block_core_tab_list_render_callback),
        ),
        (
            "core/tab-panel",
            cb(interactive::block_core_tab_panel_render),
        ),
    ]
}

fn arg(args: &[Value], i: usize) -> &Value {
    static NULL: Value = Value::Null;
    args.get(i).unwrap_or(&NULL)
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Boot registration: render callbacks, the file-level filters of the block files and the
/// core icon collection. Call before `rf_blocks::init` (see "Wiring").
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    b.registry::<ContentBlockSlots>();
    for (name, f) in render_callbacks() {
        rf_blocks::attach_render_callback(b, name, f);
    }
    let h = &mut b.hooks;
    h.add_filter(
        "comment_form_defaults",
        "comments_block_form_defaults",
        10,
        |ctx, v, _| comments::comments_block_form_defaults(ctx, v),
    );
    h.add_filter(
        "render_block_core/paragraph",
        "block_core_paragraph_add_class",
        10,
        |_ctx, v, _| Value::String(text::block_core_paragraph_add_class(&to_php_string(&v))),
    );
    h.add_filter(
        "render_block_core/details",
        "block_core_details_set_img_fetchpriority_low",
        10,
        |_ctx, v, args| {
            Value::String(text::block_core_details_set_img_fetchpriority_low(
                &to_php_string(&v),
                arg(args, 0),
            ))
        },
    );
    h.add_filter(
        "render_block_data",
        "block_core_gallery_data_id_backcompatibility",
        10,
        |ctx, v, _| media::block_core_gallery_data_id_backcompatibility(ctx, v),
    );
    h.add_filter(
        "render_block_context",
        "block_core_gallery_render_context",
        10,
        |_ctx, v, args| media::block_core_gallery_render_context(v, arg(args, 0)),
    );
    h.add_filter(
        "render_block_context",
        "block_core_tabs_provide_context",
        10,
        |ctx, v, args| interactive::block_core_tabs_provide_context(ctx, v, arg(args, 0)),
    );
    h.add_filter(
        "_wp_post_revision_fields",
        "wp_add_footnotes_to_revision",
        10,
        |ctx, v, _| text::wp_add_footnotes_to_revision(ctx, v),
    );
    h.add_filter(
        "_wp_post_revision_field_footnotes",
        "wp_get_footnotes_from_revision",
        10,
        |ctx, _v, args| {
            text::wp_get_footnotes_from_revision(ctx, &to_php_string(arg(args, 0)), arg(args, 1))
        },
    );
    h.add_action(
        "comment_form",
        "wp_comment_form_unfiltered_html_nonce",
        10,
        |ctx, _| comment_template::wp_comment_form_unfiltered_html_nonce(ctx),
    );
    text::register_default_icons(b);
}
