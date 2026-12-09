//! Pluggable slots for things sibling (wave-2) crates provide.
//!
//! The integrator fills [`LoginBridges`] at boot (`b.registry::<LoginBridges>()`); every
//! slot has a WordPress-compatible fallback used when it is empty:
//!
//! | slot | WordPress function | fallback |
//! |---|---|---|
//! | `is_embed` | `is_embed()` | `false` |
//! | `is_search` | `is_search()` | `false` |
//! | `is_customize_preview` | `is_customize_preview()` | `false` |
//! | `using_permalinks` | `$wp_rewrite->using_permalinks()` | `permalink_structure` option non-empty |
//! | `comments_pagination_base` | `$wp_rewrite->comments_pagination_base` | `comment-page` |
//! | `get_the_title` | `get_the_title( $post_id )` | local port (protected/private prefixes + `the_title`) |
//! | `wp_customize_url` | `wp_customize_url()` | `admin_url( 'customize.php' )` |
//! | `sitemaps_enabled` | `wp_sitemaps_get_server()` initialised | `wp_sitemaps_enabled` filter over `blog_public` |
//! | `sitemaps_index_url` | `WP_Sitemaps_Index::get_index_url()` | `/wp-sitemap.xml` or `/?sitemap=index` |
//! | `main_query_post_id` | `( is_single() \|\| is_page() ) ? $posts[0]->ID : null` (wp-trackback.php) | `None` |
//! | `http_post` | `wp_remote_post( $url, $args )` for `spawn_cron()` | detached thread with `ureq` |
//! | `comment_link` | `get_comment_link()` override | [`crate::comments_post::get_comment_link`] port |

use rf_core::Ctx;
use std::sync::Arc;

/// `Fn(&Ctx) -> bool`.
pub type CtxBoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;
/// `Fn(&Ctx) -> String`.
pub type CtxStrFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;
/// `Fn(&Ctx, post_id) -> String`.
pub type PostStrFn = Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>;
/// `Fn(&Ctx) -> Option<u64>`.
pub type CtxIdFn = Arc<dyn Fn(&Ctx) -> Option<u64> + Send + Sync>;
/// Non-blocking HTTP POST used by `spawn_cron()`: `(ctx, url, timeout_secs, sslverify) -> ok`.
pub type HttpPostFn = Arc<dyn Fn(&Ctx, &str, f64, bool) -> bool + Send + Sync>;
/// `get_comment_link( $comment )` override: `(ctx, comment_id) -> url`.
pub type CommentLinkFn = Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>;

/// Boot registry of optional providers (see the module docs).
#[derive(Default, Clone)]
pub struct LoginBridges {
    pub is_embed: Option<CtxBoolFn>,
    pub is_search: Option<CtxBoolFn>,
    pub is_customize_preview: Option<CtxBoolFn>,
    pub using_permalinks: Option<CtxBoolFn>,
    pub comments_pagination_base: Option<CtxStrFn>,
    pub get_the_title: Option<PostStrFn>,
    pub wp_customize_url: Option<CtxStrFn>,
    pub sitemaps_enabled: Option<CtxBoolFn>,
    pub sitemaps_index_url: Option<CtxStrFn>,
    pub main_query_post_id: Option<CtxIdFn>,
    pub http_post: Option<HttpPostFn>,
    pub comment_link: Option<CommentLinkFn>,
}

/// Read the bridges (empty defaults when none were registered).
pub fn bridges(ctx: &Ctx) -> LoginBridges {
    ctx.reg::<LoginBridges>().cloned().unwrap_or_default()
}

/// `is_embed()`.
pub fn is_embed(ctx: &Ctx) -> bool {
    bridges(ctx).is_embed.is_some_and(|f| f(ctx))
}

/// `is_search()`.
pub fn is_search(ctx: &Ctx) -> bool {
    bridges(ctx).is_search.is_some_and(|f| f(ctx))
}

/// `is_customize_preview()`.
pub fn is_customize_preview(ctx: &Ctx) -> bool {
    bridges(ctx).is_customize_preview.is_some_and(|f| f(ctx))
}

/// `$wp_rewrite->using_permalinks()`.
pub fn using_permalinks(ctx: &Ctx) -> bool {
    match bridges(ctx).using_permalinks {
        Some(f) => f(ctx),
        None => !rf_core::options::get_option_str(ctx, "permalink_structure").is_empty(),
    }
}

/// `$wp_rewrite->use_trailing_slashes`.
pub fn use_trailing_slashes(ctx: &Ctx) -> bool {
    rf_core::options::get_option_str(ctx, "permalink_structure").ends_with('/')
}

/// `user_trailingslashit( $url, $type_of_url )` (filter `user_trailingslashit`).
pub fn user_trailingslashit(ctx: &Ctx, url: &str, type_of_url: &str) -> String {
    let s = if use_trailing_slashes(ctx) {
        rf_core::util::trailingslashit(url)
    } else {
        rf_core::util::untrailingslashit(url)
    };
    rf_core::hooks::apply_filters_str(ctx, "user_trailingslashit", s, &[rf_core::json!(type_of_url)])
}

/// `$wp_rewrite->comments_pagination_base`.
pub fn comments_pagination_base(ctx: &Ctx) -> String {
    match bridges(ctx).comments_pagination_base {
        Some(f) => f(ctx),
        None => "comment-page".into(),
    }
}

/// `wp_customize_url()`.
pub fn wp_customize_url(ctx: &Ctx) -> String {
    match bridges(ctx).wp_customize_url {
        Some(f) => f(ctx),
        None => rf_core::links::admin_url(ctx, "customize.php"),
    }
}
