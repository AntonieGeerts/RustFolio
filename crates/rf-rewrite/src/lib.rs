//! rf-rewrite — WordPress' URL layer: `WP_Rewrite` (class-wp-rewrite.php), the rewrite API
//! (rewrite.php), the `WP` request parser (class-wp.php), link-template.php,
//! canonical.php, `get_term_link()`, `get_author_posts_url()` and `paginate_links()`.
//!
//! # Public API
//!
//! * [`rewrite`] — [`rewrite::WpRewrite`]: `new(ctx)`, `using_permalinks()`,
//!   `using_index_permalinks()`, `using_mod_rewrite_permalinks()`, `preg_index(n)`,
//!   `page_uri_index(ctx)`, `page_rewrite_rules(ctx)`, `get_{date,year,month,day,category,
//!   tag,extra,author,search,page,feed,comment_feed}_permastruct()`, `add_rewrite_tag()`,
//!   `remove_rewrite_tag()`, `generate_rewrite_rules(ctx, structure, ep_mask, paged, feed,
//!   forcomments, walk_dirs, endpoints) -> Rules`, `generate_rewrite_rule()`,
//!   `rewrite_rules(ctx) -> Rules` (all `*_rewrite_rules` filters), `mod_rewrite_rules(ctx)`,
//!   `iis7_url_rewrite_rules(ctx, add_parent_tags)`, `add_rule()`, `add_external_rule()`,
//!   `add_endpoint()`, `add_permastruct()`, `remove_permastruct()`, `init(ctx)`.
//! * [`api`] — rewrite.php: `add_rewrite_rule(ctx, regex, query, after)`,
//!   `add_rewrite_tag`, `remove_rewrite_tag`, `add_rewrite_endpoint`, `add_permastruct`,
//!   `remove_permastruct`, `add_feed`, `flush_rewrite_rules(ctx, hard)`,
//!   `wp_rewrite_rules(ctx) -> Rules` (`$wp_rewrite->wp_rewrite_rules()`, cached in the
//!   `rewrite_rules` option), `set_permalink_structure`, `set_category_base`,
//!   `set_tag_base`, `wp_resolve_numeric_slug_conflicts(ctx, qv)`, `url_to_postid(ctx, url)`,
//!   `_wp_filter_taxonomy_base`, post type / taxonomy rewrite registration, the REST and
//!   sitemap rewrites.
//! * [`state`] — the per-request `$wp_rewrite` / `$wp` globals ([`state::wp_rewrite`],
//!   [`state::with_wp_rewrite`], [`state::update_wp_rewrite`], [`state::wp`],
//!   [`state::with_wp`], [`state::reset`]) and the boot registrations replayed on `init`
//!   ([`state::add_rewrite_rule_boot`], [`state::add_rewrite_tag_boot`],
//!   [`state::add_rewrite_endpoint_boot`], [`state::add_permastruct_boot`],
//!   [`state::add_query_var_boot`], [`state::add_feed_boot`], [`state::add_rewrite_init`]).
//! * [`wp`] — class-wp.php: [`wp::Wp`], [`wp::parse_request`] (`do_parse_request`,
//!   `query_vars`, `request`, `parse_request`), [`wp::send_headers`] (`wp_headers`,
//!   `send_headers`), [`wp::build_query_string`], [`wp::register_globals`],
//!   [`wp::handle_404`], [`wp::main`] (the front controller: request → query vars → main
//!   query callback → 404 handling → headers → `wp` action), [`wp::ServerVars`] /
//!   [`wp::set_server_vars`], `add_query_var` / `remove_query_var` / `set_query_var`,
//!   `get_default_feed`, `feed_content_type`.
//! * [`query`] — the query-state view used by templates links and canonical redirects:
//!   trait [`query::QueryView`], [`query::SimpleQuery`], [`query::RewriteBridges`] (slots),
//!   [`query::set_main_query`], [`query::main_query`], `current_post`, `current_comment`,
//!   `get_query_var`, `get_queried_object_id`, `get_the_ID`.
//! * [`links`] — link-template.php: `get_permalink(ctx, PostArg, leavename) -> Option<String>`,
//!   `get_post_permalink`, `get_page_link`, `_get_page_link`, `get_attachment_link`,
//!   `get_year_link` / `get_month_link` / `get_day_link`, `get_feed_link`,
//!   `get_post_comments_feed_link`, `get_author_feed_link`, `get_term_feed_link`,
//!   `get_category_feed_link`, `get_tag_feed_link`, `get_term_link`, `get_category_link`,
//!   `get_tag_link`, `get_author_posts_url`, `get_search_link`, `get_search_feed_link`,
//!   `get_search_comments_feed_link`, `get_post_type_archive_link`,
//!   `get_post_type_archive_feed_link`, `get_preview_post_link`, `get_edit_post_link`,
//!   `edit_post_link`, `get_delete_post_link`, `get_edit_term_link`, `edit_term_link`,
//!   `get_edit_tag_link`, `edit_tag_link`, `get_edit_comment_link`, `edit_comment_link`,
//!   `get_edit_bookmark_link`, `edit_bookmark_link`, `get_edit_user_link`,
//!   `user_trailingslashit`, `permalink_anchor`, `the_permalink`,
//!   `wp_force_plain_post_permalink`, `self_admin_url`, `user_admin_url`,
//!   `network_admin_url`, `get_dashboard_url`, `get_edit_profile_url`,
//!   `wp_get_canonical_url`, `rel_canonical`, `wp_get_shortlink`, `wp_shortlink_wp_head`,
//!   `wp_shortlink_header`, `the_shortlink`, `get_privacy_policy_url`,
//!   `get_the_privacy_policy_link`, `get_search_query`.
//! * [`nav`] — adjacent posts (`get_adjacent_post`, `get_previous_post`, `get_next_post`,
//!   `get_adjacent_post_rel_link`, `adjacent_posts_rel_link`, `get_boundary_post`,
//!   `get_adjacent_post_link` ...), `get_pagenum_link`, posts / comments pagination links,
//!   `get_the_post_navigation`, `get_the_posts_navigation`, `get_the_posts_pagination`,
//!   `get_the_comments_navigation`, `get_the_comments_pagination`,
//!   `paginate_comments_links`, `_navigation_markup`, `paginate_links`.
//! * [`avatar`] — `get_avatar_url`, `get_avatar_data`, `is_avatar_comment_type`,
//!   `get_avatar` (pluggable) with [`avatar::AvatarSubject`].
//! * [`canonical`] — `redirect_canonical(ctx, requested_url, do_redirect)`,
//!   `redirect_canonical_with(ctx, &dyn QueryView, &get, ...)`,
//!   `redirect_guess_404_permalink`, `_remove_qs_args_if_not_in_url`,
//!   `strip_fragment_from_url`, `wp_redirect_admin_locations`, `get_sitemap_url`,
//!   `wp_registration_url`.
//! * [`constants`] — `EP_*` endpoint masks. [`preg`] — PCRE-compatible matching of rewrite
//!   rules.
//!
//! Functions whose PHP versions echo return the echoed string.
//!
//! Fidelity notes (all verified against WordPress 7.1.5):
//! * rewrite rules are matched with PCRE semantics, including `$` matching before a final
//!   newline (`/2024/%0A` resolves like PHP) — see [`preg`];
//! * `get_boundary_post()` resolves its `tax_query` like `WP_Tax_Query` (absint'ed term
//!   IDs — "excluded" terms end up *included*, as in WordPress —, children of hierarchical
//!   terms);
//! * `get_avatar_data()` initials reproduce WordPress' byte-offset `mb_substr()` quirk;
//! * tests: `tests/rules.rs` (full rule arrays, `.htaccess` / `web.config` text),
//!   `parse_request.rs` (≈210 URLs × 9 setups incl. subdirectory installs),
//!   `requests.rs` (canonical redirects, 404 handling, headers, navigation),
//!   `links.rs`, `custom_types.rs` (custom post types / taxonomies / endpoints /
//!   permastructs), `comments_nav.rs`, `frontcontroller.rs` (`WP::main()`, 304,
//!   `wp_redirect_admin_locations()`).
//!
//! # Integrator wiring
//!
//! Call [`register`] once at boot (after `rf_models::register`). It
//! * installs the core rewrite registrations replayed on every request's `init`
//!   (REST API routes + `rest_route` query var, the sitemap tags and rules), so the
//!   generated rules equal WordPress' out of the box;
//! * sets `rf_models::posts::insert::ContentBridges::get_permalink` to this crate's
//!   `get_permalink()` (pretty permalinks for GUIDs and everything in rf-models);
//! * adds the default-filters.php hooks: `option_category_base` / `option_tag_base` →
//!   `_wp_filter_taxonomy_base`; `request` → `_post_format_request`; `term_link` →
//!   `_post_format_link`; `wp_head` → `rel_canonical` and `wp_shortlink_wp_head`;
//!   `embed_head` → `rel_canonical`; `template_redirect` → `redirect_canonical` (10),
//!   `wp_shortlink_header` (11), `wp_redirect_admin_locations` (1000). (No static
//!   `wp_loaded` hook: `flush_rewrite_rules()` called before `wp_loaded` defers itself
//!   by adding that action dynamically, like WordPress.)
//!
//! Slots for siblings (all optional, boot registries):
//! * [`query::RewriteBridges`] — `main_query` (rf-query's main `WP_Query` as a
//!   [`query::QueryView`]), `current_post`, `current_comment`, `singular_query` (a real
//!   `WP_Query` for `url_to_postid()`), `loading_optimization_attributes` (rf-media),
//!   `get_the_title`.
//! * [`canonical::CanonicalBridges`] — `get_sitemap_url` (sitemaps owner).
//!
//! The front controller: per request, call [`wp::main`] with a closure that runs the
//! main `WP_Query` on the parsed query vars and installs it with
//! [`query::set_main_query`]; then fire `template_redirect`.
#![allow(clippy::if_same_then_else)]

pub mod api;
pub mod avatar;
pub mod canonical;
pub mod constants;
pub mod links;
pub mod nav;
pub mod preg;
pub mod query;
pub mod rewrite;
pub mod singular;
pub mod state;
pub mod util;
pub mod wp;

pub use constants::*;
pub use rewrite::WpRewrite;
pub use util::Rules;

use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

fn content_bridge_permalink(ctx: &Ctx, post: &rf_models::Post) -> String {
    links::get_permalink_of(ctx, post, false).unwrap_or_default()
}

/// Boot registration (see the module docs for what is installed).
pub fn register(b: &mut AppBuilder) {
    {
        let boot = b.registry::<state::RewriteBoot>();
        boot.core_ops.push(Arc::new(api::rest_api_register_rewrites));
        boot.core_ops.push(Arc::new(api::sitemaps_register_rewrites));
    }
    b.registry::<rf_models::posts::insert::ContentBridges>().get_permalink = Some(content_bridge_permalink);

    for opt in ["option_category_base", "option_tag_base"] {
        b.hooks.add_filter(opt, "_wp_filter_taxonomy_base", 10, |_ctx: &Ctx, v: Value, _a: &[Value]| {
            Value::String(api::_wp_filter_taxonomy_base(&rf_core::php::to_php_string(&v)))
        });
    }
    b.hooks.add_filter("request", "_post_format_request", 10, |ctx: &Ctx, v: Value, _a: &[Value]| {
        api::_post_format_request(ctx, v)
    });
    b.hooks.add_filter("term_link", "_post_format_link", 10, |ctx: &Ctx, v: Value, a: &[Value]| {
        let slug = a.first().and_then(|t| t.get("slug")).map(rf_core::php::to_php_string).unwrap_or_default();
        let tax = a.get(1).map(rf_core::php::to_php_string).unwrap_or_default();
        Value::String(api::_post_format_link(ctx, &rf_core::php::to_php_string(&v), &slug, &tax))
    });
    b.hooks.add_action("wp_head", "rel_canonical", 10, |ctx: &Ctx, _a: &[Value]| {
        ctx.echo(&links::rel_canonical(ctx));
    });
    b.hooks.add_action("wp_head", "wp_shortlink_wp_head", 10, |ctx: &Ctx, _a: &[Value]| {
        ctx.echo(&links::wp_shortlink_wp_head(ctx));
    });
    b.hooks.add_action("embed_head", "rel_canonical", 10, |ctx: &Ctx, _a: &[Value]| {
        ctx.echo(&links::rel_canonical(ctx));
    });
    b.hooks.add_action("template_redirect", "redirect_canonical", 10, |ctx: &Ctx, _a: &[Value]| {
        // A redirect marks the request as exiting (ctx.exit); the caller checks it.
        match canonical::redirect_canonical(ctx, None, true) {
            // `wp_redirect(); exit;`: keep the finalized redirect as the exit response.
            Err(rf_core::RfError::Halt(r)) => ctx.exit(Some(*r)),
            Err(e) if !ctx.exiting() => tracing::warn!(error = %e, "redirect_canonical failed"),
            _ => {}
        }
    });
    b.hooks.add_action("template_redirect", "wp_shortlink_header", 11, |ctx: &Ctx, _a: &[Value]| {
        links::wp_shortlink_header(ctx);
    });
    b.hooks.add_action("template_redirect", "wp_redirect_admin_locations", 1000, |ctx: &Ctx, _a: &[Value]| {
        match canonical::wp_redirect_admin_locations(ctx) {
            Err(rf_core::RfError::Halt(r)) => ctx.exit(Some(*r)),
            Err(e) if !ctx.exiting() => tracing::warn!(error = %e, "wp_redirect_admin_locations failed"),
            _ => {}
        }
    });
}
