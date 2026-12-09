//! # rf-feeds — feeds, sitemaps and the embed leftovers (wave 3)
//!
//! Port of:
//!
//! * **wp-includes/feed.php**: every template tag and helper ([`feed`]): `get_bloginfo_rss()`,
//!   `get_wp_title_rss()`, `get_the_title_rss()`, `get_the_content_feed()`,
//!   `the_excerpt_rss()`, `the_permalink_rss()`, `comments_link_feed()`, `comment_guid()`,
//!   `comment_link()`, `get_comment_author_rss()`, `comment_text_rss()`,
//!   `get_the_category_rss()`, `html_type_rss()`, `rss_enclosure()`, `atom_enclosure()`,
//!   `prep_atom_text_construct()`, `atom_site_icon()`, `rss2_site_icon()`, `get_self_link()`,
//!   `self_link()`, `get_feed_build_date()`, `feed_content_type()`, `get_default_feed()`,
//!   plus `the_generator()` / `get_the_generator()` (general-template.php) and the
//!   comment-template.php functions the comment feeds need with feed semantics
//!   (`get_comment_text()` "In reply to" prefix, `get_comment_time()`, ...).
//! * **The feed templates** ([`templates`]): feed-rss2.php, feed-rss2-comments.php,
//!   feed-atom.php, feed-atom-comments.php, feed-rdf.php, feed-rss.php, transcribed chunk by
//!   chunk from the PHP token stream (byte-identical output), and `do_feed()`,
//!   `do_feed_rdf()`, `do_feed_rss()`, `do_feed_rss2()`, `do_feed_atom()` with
//!   `load_template()` semantics (`rf_query::template::load_template`).
//! * **wp-includes/sitemaps.php + sitemaps/\*** ([`sitemaps`]): `WP_Sitemaps` (server),
//!   `WP_Sitemaps_Registry`, `WP_Sitemaps_Index`, `WP_Sitemaps_Renderer` (SimpleXML output
//!   emulated byte for byte), `WP_Sitemaps_Stylesheet` (the XSL + CSS), the `posts`,
//!   `taxonomies` and `users` providers, `wp_sitemaps_get_server()`,
//!   `wp_get_sitemap_providers()`, `wp_register_sitemap_provider()`,
//!   `wp_sitemaps_get_max_urls()`, `get_sitemap_url()` and every `wp_sitemaps_*` filter.
//! * **Embeds** ([`embed`]): the oEmbed proxy body (`WP_oEmbed_Controller::get_proxy_item()`)
//!   and `embed_head` → `wp_robots`.
//!
//! ## Already provided elsewhere (reused, not duplicated)
//!
//! | piece | owner |
//! |---|---|
//! | feed caching headers (`WP::send_headers()`: Content-Type, Last-Modified, ETag, 304) | rf-rewrite `wp::send_headers` |
//! | feed links (`get_feed_link()`, `get_post_comments_feed_link()`, category/tag/author/search feed links, `feed_links()` / `feed_links_extra()`) | rf-rewrite `links` / rf-query |
//! | the feed text filters (`the_title_rss`, `the_content_feed`, `comment_text_rss`, `bloginfo_rss`, `term_name_rss`, ...) | rf-formatting |
//! | sitemap rewrite rules / query vars, `redirect_canonical()` sitemap branch | rf-rewrite |
//! | robots.txt `Sitemap:` line (`WP_Sitemaps::add_robots`, `robots_txt` @0) | rf-login (through `LoginBridges` slots filled here) |
//! | `get_post_embed_html()`, `WP_oEmbed`, `WP_Embed`, theme-compat embed parts, `print_embed_*()` | rf-media |
//! | `oembed/1.0/embed` + `oembed/1.0/proxy` routes | rf-rest (proxy through the slot filled here) |
//! | `wp-embed` script, embed script/style printing | rf-assets |
//! | front controller: `is_feed() → do_feed()`, embed template loading | rf-frontend (wave 3) / [`templates::feed_response`] |
//!
//! ## Public API
//!
//! * [`register`] — hooks and slot fillers (below).
//! * [`feed`] — feed.php template tags (all `pub fn`, PHP names).
//! * [`templates`] — `feed_rss2()` ... `feed_rss()` (one function per template file),
//!   [`templates::render_core_template`] (file name → renderer, for template loaders),
//!   [`templates::do_feed`], `do_feed_*`, [`templates::feed_response`] (front controllers).
//! * [`sitemaps`] — server/registry/providers/renderer/stylesheet; custom providers
//!   implement [`sitemaps::providers::SitemapProvider`] and are added with
//!   [`sitemaps::wp_register_sitemap_provider`] (per request, e.g. from `wp_sitemaps_init`)
//!   or [`sitemaps::register_sitemap_provider_boot`] (boot time; added right after
//!   `wp_sitemaps_init`, also when sitemaps are disabled, like an `init` callback in PHP).
//!   [`sitemaps::get_sitemap_url`], [`sitemaps::wp_get_sitemap_providers`],
//!   [`sitemaps::wp_sitemaps_get_max_urls`], [`sitemaps::get_index_url`].
//! * [`embed`] — [`embed::oembed_proxy`], [`embed::register_embed_head`].
//! * XML helpers: [`feed::prep_atom_text_construct`] / [`feed::xml_well_formed`] (libxml2's
//!   well-formedness verdict) and [`sitemaps::renderer::xml_text_content`] /
//!   [`sitemaps::renderer::SimpleXml`] (SimpleXML `addChild()` + `asXML()`), both checked
//!   against PHP on 4,000 generated inputs.
//!
//! ## Wiring
//!
//! Hooks registered by [`register`] (default-filters.php):
//!
//! | hook | callback | priority |
//! |---|---|---|
//! | `rss2_head`, `commentsrss2_head`, `rss_head`, `rdf_header`, `atom_head`, `comments_atom_head`, `app_head` | `the_generator` | 10 |
//! | `atom_head` | `atom_site_icon` | 10 |
//! | `rss2_head` | `rss2_site_icon` | 10 |
//! | `do_feed_rdf` / `do_feed_rss` | `do_feed_rdf` / `do_feed_rss` | 10 |
//! | `do_feed_rss2` / `do_feed_atom` | `do_feed_rss2` / `do_feed_atom` (`$for_comments` = arg 0) | 10 |
//! | `init` | `wp_sitemaps_get_server` (which adds `template_redirect` → `WP_Sitemaps::render_sitemaps` @10 per request) | 10 |
//! | `embed_head` | `wp_robots` (moved before `rel_canonical`) | 10 |
//!
//! `opml_head` → `the_generator` is left to rf-login (same id, same output).
//!
//! Slots **filled** (only when still empty, so an integrator's choice wins):
//!
//! | slot | filled with |
//! |---|---|
//! | rf-rewrite `CanonicalBridges::get_sitemap_url` | [`sitemaps::get_sitemap_url`] |
//! | rf-login `LoginBridges::sitemaps_enabled` | [`sitemaps::robots_enabled`] (the server's `init` added the robots filter) |
//! | rf-login `LoginBridges::sitemaps_index_url` | [`sitemaps::get_index_url`] |
//! | rf-rest `RestBridges::oembed_proxy` | [`embed::oembed_proxy`] |
//!
//! Slots **consumed**: none of another wave-3 crate. rf-feeds does not depend on
//! rf-frontend; a front controller calls [`templates::do_feed`] (or fires `do_feed_{feed}`
//! itself; the callbacks registered here render the templates) and must keep the
//! `Content-Type` header the template set (respond with `Response::new(200)` + the captured
//! output, as [`templates::feed_response`] does, not `Response::html`).
//!
//! ### Ordering
//!
//! Call [`register`] **after** the wave-2 crates (rf-rewrite, rf-query, rf-media, rf-rest,
//! rf-login, rf-admin): it replaces rf-admin's `rss2_head` `the_generator` entry in place
//! and moves rf-rewrite's `embed_head` `rel_canonical` behind `wp_robots`. In the full
//! application that is the `extra` closure of `rustfolio::boot::register_all_with` (or the
//! wave-3 section of `register_all`); `glue::wire` runs later and does not touch the slots
//! filled here. Relative order with other wave-3 crates is free (duplicate ids at the same
//! priority replace in place).
//!
//! ## Not ported
//!
//! * `fetch_feed()` (feed.php) with SimplePie, `WP_Feed_Cache_Transient`,
//!   `WP_SimplePie_File` and `WP_SimplePie_Sanitize_KSES`: SimplePie is a large third-party
//!   library, and its transient cache stores SimplePie's serialized `$data` array, which a
//!   reimplementation would have to reproduce to share the database with PHP. Its two
//!   consumers already have WordPress-plain fallbacks behind slots of the same shape
//!   (`rf_widgets::slots::WidgetsSlots::fetch_feed`,
//!   `rf_blocklib_query::rss::BlocklibQuerySlots::fetch_feed`); rf-feeds fills neither.
//!
//! ## Needed changes in other crates
//!
//! * **rustfolio** (integrator): call `rf_feeds::register` in `boot::register_all` after the
//!   wave-2 crates; the front controller runs `do_feed()` for `is_feed()` (rf-frontend's
//!   `controller::do_feed` and [`templates::do_feed`] are the same port; either fires the
//!   `do_feed_*` actions registered here). glue.rs' "still open for wave 3: sitemaps and the
//!   oEmbed proxy" is covered by this crate's slot fillers.
//! * **rf-blocks** `do_blocks()` / `_restore_wpautop_hook()`: PHP removes `wpautop` and
//!   re-adds it at the *end* of priority 10, so after the first block content in a request
//!   `wpautop` runs after `shortcode_unautop` for every later `the_content` call (a feed with
//!   a block post before a classic post with a stand-alone `[caption]` gets
//!   `<p><figure …></p>` in PHP). rf-blocks only suppresses `wpautop` for one run and keeps
//!   its position.
//! * **rf-rest** `get_proxy_item`: PHP stores the transient only for real oEmbed provider
//!   results; local-URL data (`get_oembed_response_data_for_url()`) and embed-handler
//!   responses (with `scripts`) are returned uncached. RustFolio caches every `Ok` result of
//!   the slot (a second identical embed-handler request loses its `scripts`).
//! * **rf-admin** `is_admin_bar_showing()`: PHP returns false for `is_embed()`; rf-frontend
//!   works around it with `show_admin_bar( false )` (the tests' front controller does too).
//! * **rf-core** `php::intval()`: PHP 8 reads numeric strings with a fraction or exponent as
//!   floats (`(int) "1.5e3"` is 1500, rf-core gives 1); rf-feeds uses a local `(int)` cast
//!   for enclosure lengths.
//!
//! Resolved during the wave-3 verification: rf-auth's `nocache_headers_on()` now also drops
//! the pending `Last-Modified`; rf-core's exit response keeps a pending `Content-Type`
//! (redirect and `HEAD` feed exits); `oembed_create_xml` / `_oembed_create_xml` escape text
//! with `rf_formatting::libxml::simplexml_text`, which
//! [`sitemaps::renderer::xml_text_content`] now wraps.

pub mod embed;
pub mod feed;
pub mod sitemaps;
pub mod templates;

use rf_core::php::truthy;
use rf_core::{AppBuilder, Value};
use std::sync::Arc;

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Register rf-feeds' hooks and fill the empty slots (see the crate docs, "Wiring").
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    register_hooks(b);
    embed::register_embed_head(b);
    fill_slots(b);
}

fn register_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    for tag in [
        "rss2_head",
        "commentsrss2_head",
        "rss_head",
        "rdf_header",
        "atom_head",
        "comments_atom_head",
        "app_head",
    ] {
        h.add_action(tag, "the_generator", 10, |ctx, _| {
            feed::the_generator(ctx, "")
        });
    }
    h.add_action("atom_head", "atom_site_icon", 10, |ctx, _| {
        feed::atom_site_icon(ctx)
    });
    h.add_action("rss2_head", "rss2_site_icon", 10, |ctx, _| {
        feed::rss2_site_icon(ctx)
    });
    h.add_action("do_feed_rdf", "do_feed_rdf", 10, |ctx, _| {
        templates::do_feed_rdf(ctx)
    });
    h.add_action("do_feed_rss", "do_feed_rss", 10, |ctx, _| {
        templates::do_feed_rss(ctx)
    });
    fn for_comments(args: &[Value]) -> bool {
        args.first().is_some_and(truthy)
    }
    h.add_action("do_feed_rss2", "do_feed_rss2", 10, |ctx, a| {
        templates::do_feed_rss2(ctx, for_comments(a))
    });
    h.add_action("do_feed_atom", "do_feed_atom", 10, |ctx, a| {
        templates::do_feed_atom(ctx, for_comments(a))
    });
    h.add_action("init", "wp_sitemaps_get_server", 10, |ctx, _| {
        sitemaps::wp_sitemaps_get_server(ctx);
    });
}

fn fill_slots(b: &mut AppBuilder) {
    let c = b.registry::<rf_rewrite::canonical::CanonicalBridges>();
    if c.get_sitemap_url.is_none() {
        c.get_sitemap_url = Some(Arc::new(sitemaps::get_sitemap_url));
    }
    let l = b.registry::<rf_login::bridges::LoginBridges>();
    if l.sitemaps_enabled.is_none() {
        l.sitemaps_enabled = Some(Arc::new(sitemaps::robots_enabled));
    }
    if l.sitemaps_index_url.is_none() {
        l.sitemaps_index_url = Some(Arc::new(sitemaps::get_index_url));
    }
    let r = b.registry::<rf_rest::bridges::RestBridges>();
    if r.oembed_proxy.is_none() {
        r.oembed_proxy = Some(Arc::new(embed::oembed_proxy));
    }
}
