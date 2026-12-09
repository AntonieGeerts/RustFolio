//! Pluggable slots: functionality that lives in wave-2 sibling crates (rf-query, rf-rewrite,
//! rf-theme, rf-media, …) which rf-admin must not depend on.
//!
//! The integrator fills [`AdminSlots`] at boot (`b.registry::<AdminSlots>()`). Every slot has
//! a documented fallback that is used while the slot is empty.

use rf_core::{Ctx, Value};
use std::sync::Arc;

/// `fn(ctx, tag_name, attr, context) -> {loading?, decoding?, fetchpriority?}`.
pub type LoadingAttrsFn = Arc<dyn Fn(&Ctx, &str, &Value, &str) -> Value + Send + Sync>;
/// `fn(ctx) -> queried object` as `{"kind": "post"|"term"|"user", "id": n, "taxonomy"?: s,
/// "post_type"?: s}` or `Null`.
pub type QueriedObjectFn = Arc<dyn Fn(&Ctx) -> Value + Send + Sync>;
/// `fn(ctx, id) -> url` (empty string = none).
pub type IdUrlFn = Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>;
/// `fn(ctx, term_id, taxonomy) -> url` (empty string = none).
pub type TermUrlFn = Arc<dyn Fn(&Ctx, u64, &str) -> String + Send + Sync>;
/// `fn(ctx, name) -> url` (empty string = none).
pub type NameUrlFn = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;
/// `fn(ctx, hard)`.
pub type FlushFn = Arc<dyn Fn(&Ctx, bool) + Send + Sync>;
/// `fn(ctx)`.
pub type CtxFn = Arc<dyn Fn(&Ctx) + Send + Sync>;
/// `fn(ctx) -> String`.
pub type CtxStrFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;

/// [`AdminSlots::enqueue_media`].
pub type EnqueueMediaFn = Arc<dyn Fn(&Ctx, Option<u64>) + Send + Sync>;
/// [`AdminSlots::comment_edit_screen`].
pub type CommentEditScreenFn = Arc<dyn Fn(&Ctx, &str) -> rf_core::RfResult<rf_core::Response> + Send + Sync>;
/// [`AdminSlots::dropdown_categories`] / [`AdminSlots::dropdown_pages`]: `(ctx, args) -> html`.
pub type DropdownFn = Arc<dyn Fn(&Ctx, &Value) -> String + Send + Sync>;
/// [`AdminSlots::profile_email_override`].
pub type ProfileEmailOverrideFn = Arc<dyn Fn(&Ctx) -> Option<String> + Send + Sync>;

/// Slots the integrator fills with implementations from wave-2 crates.
#[derive(Default, Clone)]
pub struct AdminSlots {
    /// `wp_get_loading_optimization_attributes()` (rf-media). Fallback: the admin semantics
    /// (`decoding="async"`, `loading="lazy"` when `wp_lazy_loading_enabled`), which is exact
    /// for every admin screen and for front-end images outside the main loop/header.
    pub loading_optimization_attributes: Option<LoadingAttrsFn>,
    /// `$wp_the_query->get_queried_object()` (rf-query), used by the front-end
    /// `wp_admin_bar_edit_menu()`. Fallback: no queried object (no "Edit" node).
    pub queried_object: Option<QueriedObjectFn>,
    /// `$_wp_current_template_id` (rf-theme), used by `wp_admin_bar_edit_site_menu()`.
    /// Fallback: empty (the `postId` arg is omitted like PHP's `null`).
    pub current_template_id: Option<CtxStrFn>,
    /// `wp_get_shortlink( 0, 'query' )` (rf-rewrite/rf-query). Fallback: no shortlink.
    pub shortlink: Option<CtxStrFn>,
    /// `get_term_link( $term )` (rf-rewrite). Fallback: `?taxonomy=…&term=slug` / `?cat=`/`?tag=`.
    pub term_link: Option<TermUrlFn>,
    /// `get_author_posts_url( $id )` (rf-rewrite). Fallback: `home_url('?author=ID')`.
    pub author_posts_url: Option<IdUrlFn>,
    /// `get_post_type_archive_link( $post_type )` (rf-rewrite). Fallback: plain-permalink rule.
    pub post_type_archive_link: Option<NameUrlFn>,
    /// `get_preview_post_link( $post )` (rf-rewrite). Fallback: `get_permalink` + `preview=true`.
    pub preview_post_link: Option<IdUrlFn>,
    /// `flush_rewrite_rules( $hard )` (rf-rewrite), used by options-permalink.php and the
    /// permalink-structure update. Fallback: `delete_option('rewrite_rules')` (WP regenerates
    /// lazily on the next request — same end state).
    pub flush_rewrite_rules: Option<FlushFn>,
    /// `get_comment_link( $comment )` (rf-login / rf-rewrite), used by the comment Ajax
    /// responses and the comments list table. Fallback: `get_permalink( post ) . '#comment-ID'`.
    pub comment_link: Option<IdUrlFn>,
    /// `wp_customize_url()` (rf-theme). Fallback: `admin_url('customize.php')`.
    pub customize_url: Option<CtxStrFn>,
    /// `wp_get_theme()->display( 'Name' )` (rf-theme), used by the dashboard's At a Glance
    /// box. Fallback: the active stylesheet's `style.css` `Theme Name` header.
    pub theme_name: Option<CtxStrFn>,
    /// `has_action( 'customize_register' )` equivalent for block themes (rf-theme).
    /// Fallback: the hook table.
    pub has_customize_register: Option<Arc<dyn Fn(&Ctx) -> bool + Send + Sync>>,
    /// `wp_enqueue_media( $args )` (rf-media): enqueues the media modal scripts/styles and
    /// hooks `wp_print_media_templates` on `admin_footer`. Used by options-general.php (Site
    /// Icon) and the profile screen. Fallback: nothing is enqueued (the media modal does not
    /// open).
    pub enqueue_media: Option<EnqueueMediaFn>,
    /// `wp-admin/comment.php?action=editcomment` (the edit form, `edit-form-comment.php`,
    /// which needs the post-editor meta boxes) and `action=editedcomment` (`edit_comment()`),
    /// owned by the editor crate. Receives the action. Fallback: `wp_die( 'Unknown action.' )`.
    pub comment_edit_screen: Option<CommentEditScreenFn>,
    /// The pending new e-mail that `send_confirmation_on_profile_email()` (rf-login, hooked on
    /// `personal_options_update`) wants `edit_user()` to keep instead of `$_POST['email']`
    /// (PHP does this by overwriting `$_POST['email']`). The integrator fills it from
    /// `rf_login::user::ProfileEmailState::email_override`. Fallback: none.
    pub profile_email_override: Option<ProfileEmailOverrideFn>,
    /// Rendering of `wp-admin/edit.php`, `post.php`, `post-new.php`, `upload.php`, … screens
    /// owned by other crates: the router uses `Routes` directly, so nothing is needed here.
    /// `wp_dashboard_setup` additions from other crates are plain hooks.
    #[doc(hidden)]
    pub _reserved: Option<CtxFn>,
    /// `get_avatar_data( $id_or_email, $args )` (link-template.php; the integrator installs
    /// the single implementation the whole app uses). Fallback: the local port in
    /// [`crate::avatar`].
    pub avatar_data: Option<AvatarDataFn>,
    /// `get_avatar( $id_or_email, $size, $default, $alt, $args )` (pluggable.php; `None` =
    /// `false`). Fallback: the local port in [`crate::avatar`].
    pub avatar: Option<AvatarFn>,
    /// `wp_dropdown_categories( $args )` (category-template.php, rf-query; echoes when
    /// `echo` is truthy and returns the markup). Fallback: the local port in
    /// [`crate::dropdowns`].
    pub dropdown_categories: Option<DropdownFn>,
    /// `wp_dropdown_pages( $args )` (post-template.php, rf-query; echoes when `echo` is
    /// truthy and returns the markup). Fallback: the local port in [`crate::dropdowns`].
    pub dropdown_pages: Option<DropdownFn>,
}

/// `get_avatar_data( $id_or_email, $args )`.
pub type AvatarDataFn = Arc<dyn Fn(&Ctx, &crate::avatar::AvatarFor, &Value) -> Value + Send + Sync>;
/// `get_avatar( $id_or_email, $size, $default_value, $alt, $args )`.
pub type AvatarFn = Arc<dyn Fn(&Ctx, &crate::avatar::AvatarFor, i64, &str, &str, &Value) -> Option<String> + Send + Sync>;

/// The installed slots (empty when the registry was never filled).
pub fn slots(ctx: &Ctx) -> AdminSlots {
    ctx.reg::<AdminSlots>().cloned().unwrap_or_default()
}
