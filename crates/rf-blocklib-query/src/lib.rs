//! rf-blocklib-query (wave 3): the dynamic core blocks of the query / post / term family
//! and the widget-like listing blocks, ported from `wp-includes/blocks/*.php` (WordPress
//! 7.1.5).
//!
//! # What is ported
//!
//! | PHP file | Rust |
//! |---|---|
//! | `query.php` (enhanced pagination, `block_core_query_disable_enhanced_pagination`) | [`query`] |
//! | `post-template.php` | [`post_template`] |
//! | `query-pagination*.php` (pagination, next, previous, numbers) | [`pagination`] |
//! | `query-no-results.php`, `query-title.php`, `query-total.php` | [`query_misc`] |
//! | `post-title`, `post-content`, `post-date`, `post-excerpt`, `post-terms` (+ variations), `post-author`, `post-author-name`, `post-author-biography`, `post-navigation-link`, `post-time-to-read`, `read-more` | [`post_blocks`] |
//! | `post-featured-image.php`, `avatar.php` | [`featured_image`] |
//! | `term-template`, `term-name`, `term-count`, `term-description` | [`terms`] |
//! | `latest-posts`, `archives`, `calendar`, `categories`, `tag-cloud` | [`lists`] |
//! | `rss.php` (+ a `fetch_feed()` slot) | [`rss`] |
//! | `build_query_vars_from_query_block()`, `get_query_pagination_arrow()` (blocks.php) | [`query_vars`] |
//! | `update_post_thumbnail_cache()`, `get_the_post_thumbnail()` (post-thumbnail-template.php) | [`thumbnail`] |
//!
//! # Public API
//!
//! * [`register`]: attaches every render callback (`rf_blocks::attach_render_callback`),
//!   the `core/post-terms` variation callback and the boot hooks of these PHP files.
//! * Every `render_block_core_*` function is `pub` with the rf-blocks `RenderCallback`
//!   signature `(ctx, prepared attributes, content, block)`.
//! * The pure helpers ([`query_vars::build_query_vars_from_query_block`],
//!   [`post_blocks::block_core_post_time_to_read_word_count`],
//!   [`lists::block_core_latest_posts_migrate_categories`], [`rss::parse_feed`] returning
//!   `Result<Feed, FeedParseError>`, [`rss::fix_protocol`], [`util::title_of`] …).
//!
//! # Wiring
//!
//! Slots exposed (all optional, WordPress-plain fallback, see [`BlocklibQuerySlots`]):
//!
//! * `fetch_feed` — `fetch_feed( $url )` (SimplePie, owned by rf-feeds). Set with
//!   `rf_blocklib_query::slots_mut(&mut b).fetch_feed = Some(Arc::new(|ctx, url| ..))`.
//!   Fallback: [`rss::fetch_feed_fallback`] — `WP_SimplePie_File` (`wp_safe_remote_request`,
//!   timeout 10, 5 redirects, SimplePie's `Accept` header, status 200 / 207-299 accepted),
//!   SimplePie's `Locator` (`fix_protocol`, `<link rel=alternate>` autodiscovery, then
//!   `<a>` links by extension and body, at most 10 candidates), a small RSS 2.0 / RSS 1.0 /
//!   Atom reader (newest first like SimplePie) and SimplePie's error messages. No
//!   transient cache and no SimplePie sanitizer.
//!
//! Slots consumed: none from other wave-3 crates. Everything else comes from wave 1/2
//! (rf-query's `WP_Query` and template tags, rf-rewrite's navigation links and avatars,
//! rf-media's image tags, rf-blocks' bindings source `core/post-data` for `core/post-date`).
//!
//! Hooks installed at boot (same names, priorities and order as PHP's
//! `wp-includes/blocks/*.php`, which are included alphabetically):
//!
//! * `render_block_data` @10: `block_core_latest_posts_migrate_categories`, then
//!   `block_core_query_disable_enhanced_pagination`.
//! * `render_block_core/query` @`i32::MIN`: emulates the request-time
//!   `$block_type->style_handles` change of `render_block_core_query()` (see "Needed
//!   changes" in the report; rf-blocks' block types are immutable `Arc`s).
//! * `excerpt_length` @`i32::MAX` (`block_core_post_excerpt_excerpt_length`): returns 101 on
//!   admin requests only (PHP adds it when `is_admin()`), pass-through otherwise.
//! * `delete_post` / `transition_post_status` @10: the calendar's
//!   `wp_calendar_block_has_published_posts` maintenance (single site).
//!
//! # Ordering
//!
//! Call [`register`] after rf-blocks, rf-query, rf-rewrite and rf-media are registered and
//! **before** `rf_blocks::init` (it attaches render callbacks to the block-type registry):
//! in `rustfolio::boot::register_all` that is the wave-3 slot (`register_all_with`'s
//! `extra`). If other wave-3 block crates add `render_block_data` filters at priority 10,
//! register them in PHP's alphabetical file order relative to this crate (`gallery` <
//! `latest-posts` < `navigation` < `query`) to keep the filter order identical. PHP loads
//! `wp-includes/blocks/*.php` before `block-supports/*.php` (wp-settings.php), so hooks of
//! this crate precede block-support hooks with the same priority.

pub mod featured_image;
pub mod lists;
pub mod pagination;
pub mod post_blocks;
pub mod post_template;
pub mod query;
pub mod query_misc;
pub mod query_vars;
pub mod rss;
pub mod terms;
pub mod thumbnail;
pub mod util;

pub use query_vars::{build_query_vars_from_query_block, get_query_pagination_arrow};
pub use rss::{BlocklibQuerySlots, Feed, FeedItem, FeedParseError, slots_mut};

use rf_blocks::{Block, RenderCallback};
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

type RenderFn = fn(&Ctx, &Value, &str, &Block) -> String;

/// Every block of this crate and its render callback.
pub const RENDER_CALLBACKS: &[(&str, RenderFn)] = &[
    ("core/archives", lists::render_block_core_archives),
    ("core/avatar", featured_image::render_block_core_avatar),
    ("core/calendar", lists::render_block_core_calendar),
    ("core/categories", lists::render_block_core_categories),
    ("core/latest-posts", lists::render_block_core_latest_posts),
    ("core/post-author", post_blocks::render_block_core_post_author),
    ("core/post-author-biography", post_blocks::render_block_core_post_author_biography),
    ("core/post-author-name", post_blocks::render_block_core_post_author_name),
    ("core/post-content", post_blocks::render_block_core_post_content),
    ("core/post-date", post_blocks::render_block_core_post_date),
    ("core/post-excerpt", post_blocks::render_block_core_post_excerpt),
    ("core/post-featured-image", featured_image::render_block_core_post_featured_image),
    ("core/post-navigation-link", post_blocks::render_block_core_post_navigation_link),
    ("core/post-template", post_template::render_block_core_post_template),
    ("core/post-terms", post_blocks::render_block_core_post_terms),
    ("core/post-time-to-read", post_blocks::render_block_core_post_time_to_read),
    ("core/post-title", post_blocks::render_block_core_post_title),
    ("core/query", query::render_block_core_query),
    ("core/query-no-results", query_misc::render_block_core_query_no_results),
    ("core/query-pagination", pagination::render_block_core_query_pagination),
    ("core/query-pagination-next", pagination::render_block_core_query_pagination_next),
    ("core/query-pagination-numbers", pagination::render_block_core_query_pagination_numbers),
    ("core/query-pagination-previous", pagination::render_block_core_query_pagination_previous),
    ("core/query-title", query_misc::render_block_core_query_title),
    ("core/query-total", query_misc::render_block_core_query_total),
    ("core/read-more", post_blocks::render_block_core_read_more),
    ("core/rss", rss::render_block_core_rss),
    ("core/tag-cloud", lists::render_block_core_tag_cloud),
    ("core/term-count", terms::render_block_core_term_count),
    ("core/term-description", terms::render_block_core_term_description),
    ("core/term-name", terms::render_block_core_term_name),
    ("core/term-template", terms::render_block_core_term_template),
];

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Boot registration (see the crate docs for the ordering constraints).
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    b.registry::<BlocklibQuerySlots>();
    for (name, f) in RENDER_CALLBACKS {
        let cb: RenderCallback = Arc::new(*f);
        rf_blocks::attach_render_callback(b, name, cb);
    }
    rf_blocks::attach_variation_callback(b, "core/post-terms", Arc::new(post_blocks::block_core_post_terms_build_variations));

    // latest-posts.php: add_filter( 'render_block_data', 'block_core_latest_posts_migrate_categories' );
    b.hooks.add_filter("render_block_data", "block_core_latest_posts_migrate_categories", 10, |_, v, _| {
        lists::block_core_latest_posts_migrate_categories(v)
    });
    // query.php hooks.
    query::register(b);

    // post-excerpt.php: if ( is_admin() ) add_filter( 'excerpt_length', ..., PHP_INT_MAX );
    b.hooks.add_filter("excerpt_length", post_blocks::EXCERPT_LENGTH_ID, i32::MAX, |ctx, v, _| {
        if ctx.is_admin() { json!(post_blocks::block_core_post_excerpt_excerpt_length()) } else { v }
    });

    // calendar.php (single site).
    b.hooks.add_action("delete_post", "block_core_calendar_update_has_published_post_on_delete", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        lists::block_core_calendar_update_has_published_post_on_delete(ctx, id);
    });
    b.hooks.add_action(
        "transition_post_status",
        "block_core_calendar_update_has_published_post_on_transition_post_status",
        10,
        |ctx, args| {
            let new_status = args.first().map(rf_core::php::to_php_string).unwrap_or_default();
            let old_status = args.get(1).map(rf_core::php::to_php_string).unwrap_or_default();
            let post = args.get(2).cloned().unwrap_or(Value::Null);
            lists::block_core_calendar_update_has_published_post_on_transition_post_status(ctx, &new_status, &old_status, &post);
        },
    );
}
