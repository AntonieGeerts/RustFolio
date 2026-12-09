//! Pluggable slots for facts owned by sibling (wave-2) crates, and the per-request state
//! that replaces the PHP `static` variables / globals used by the media code.
//!
//! The integrator fills [`MediaBridges`] at boot:
//!
//! ```ignore
//! let br = b.registry::<rf_media::MediaBridges>();
//! br.current_post_id = Some(Arc::new(|ctx| rf_query::get_post_id(ctx)));      // global $post
//! br.is_feed = Some(Arc::new(|ctx| rf_query::is_feed(ctx)));
//! br.loop_state = Some(Arc::new(|ctx| rf_media::LoopState { .. }));         // in_the_loop() ...
//! br.content_width = Some(Arc::new(|ctx| rf_theme::content_width(ctx)));    // $content_width
//! br.current_theme_supports = Some(Arc::new(|ctx, f, args| rf_theme::current_theme_supports(ctx, f, args)));
//! br.get_edit_post_link = Some(Arc::new(|ctx, id, context| rf_rewrite::get_edit_post_link(ctx, id, context)));
//! ```
//!
//! Every slot has a fallback (documented on the field) so the crate works stand-alone.

use rf_core::{Ctx, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// What `wp_get_loading_optimization_attributes()` needs from the main query.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoopState {
    /// `in_the_loop() && is_main_query()`.
    pub in_the_loop_main_query: bool,
    /// `$wp_query->before_loop && $wp_query->is_main_query()`.
    pub before_main_loop: bool,
}

type CtxFn<T> = Arc<dyn Fn(&Ctx) -> T + Send + Sync>;

/// Slots for data owned by rf-query / rf-theme / rf-rewrite / rf-admin.
#[derive(Default, Clone)]
pub struct MediaBridges {
    /// `get_post()` with no argument (the global `$post`) → its ID. Fallback: the value set
    /// with [`set_current_post`] for this request, else none.
    pub current_post_id: Option<CtxFn<Option<u64>>>,
    /// `is_feed()`. Fallback: false.
    pub is_feed: Option<CtxFn<bool>>,
    /// `is_embed()`. Fallback: false.
    pub is_embed: Option<CtxFn<bool>>,
    /// Main query / loop facts. Fallback: both false.
    pub loop_state: Option<CtxFn<LoopState>>,
    /// `$content_width`. Fallback: the value set with [`set_content_width`], else 0.
    pub content_width: Option<CtxFn<i64>>,
    /// `current_theme_supports( $feature, ...$args )`. Fallback: rf-models'
    /// `current_theme_supports` (its `ContentBridges`), which knows only `post-thumbnails`.
    pub current_theme_supports: Option<Arc<dyn Fn(&Ctx, &str, &[Value]) -> bool + Send + Sync>>,
    /// `get_edit_post_link( $post, $context )`. Fallback: a port that builds
    /// `post.php?post=%d&action=edit` from the post type's `_edit_link` and applies the
    /// `get_edit_post_link` filter.
    pub get_edit_post_link: Option<Arc<dyn Fn(&Ctx, u64, &str) -> Option<String> + Send + Sync>>,
    /// `get_edit_user_link( $user_id )`. Fallback: `user-edit.php?user_id=` / `profile.php`.
    pub get_edit_user_link: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `get_the_title( $post )`. Fallback: `post_title` through the `the_title` filter.
    pub get_the_title: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `get_media_states( $post )` (wp-admin/includes/template.php). Fallback: the port in
    /// [`crate::js`] (header/background/site icon/logo states from theme mods).
    pub get_media_states: Option<Arc<dyn Fn(&Ctx, u64) -> Vec<String> + Send + Sync>>,
    /// `wp_print_media_templates()` output (media-template.php). Fallback: the port in
    /// [`crate::templates`].
    pub print_media_templates: Option<CtxFn<String>>,
    /// `is_singular()`. Fallback: false.
    pub is_singular: Option<CtxFn<bool>>,
    /// `is_attachment()`. Fallback: false.
    pub is_attachment: Option<CtxFn<bool>>,
    /// `url_to_postid( $url )` (rf-rewrite). Fallback: plain-permalink query vars (`p`,
    /// `page_id`, `attachment_id`) of URLs under `home_url()`.
    pub url_to_postid: Option<Arc<dyn Fn(&Ctx, &str) -> u64 + Send + Sync>>,
    /// `get_author_posts_url( $author_id )` (rf-rewrite). Fallback: `home_url( '?author=ID' )`
    /// through the `author_link` filter.
    pub get_author_posts_url: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `user_trailingslashit( $url, $type )` (rf-rewrite). Fallback: based on whether the
    /// `permalink_structure` option ends with `/`, then the `user_trailingslashit` filter.
    pub user_trailingslashit: Option<Arc<dyn Fn(&Ctx, &str, &str) -> String + Send + Sync>>,
    /// `is_404()` (rf-query). Fallback: false.
    pub is_404: Option<CtxFn<bool>>,
    /// `get_the_excerpt( $post )` (post-template.php, rf-query). Fallback: `post_excerpt`
    /// through the `get_the_excerpt` filter (password-protected posts → the
    /// "There is no excerpt because this is a protected post." message).
    pub get_the_excerpt: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `get_permalink( $post )` as used by template tags (`the_permalink()`), rf-rewrite.
    /// Fallback: rf-models' `get_permalink`.
    pub get_permalink: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `get_language_attributes()` (general-template.php, rf-theme). Fallback:
    /// `lang="<get_bloginfo('language')>"` (+ `dir="rtl"` for RTL locales) through the
    /// `language_attributes` filter.
    pub get_language_attributes: Option<CtxFn<String>>,
    /// `wp_get_document_title()` (rf-theme). Fallback: `<post title> &#8211; <blogname>`
    /// for a post, `<blogname>` otherwise, through `document_title_parts` /
    /// `document_title_separator` / `document_title`.
    pub wp_get_document_title: Option<CtxFn<String>>,
    /// `join( ' ', get_body_class() )` (rf-theme). Fallback: `"single postid-<ID>"`-style
    /// classes for the current post (see [`crate::embed_template::get_body_class_fallback`]).
    pub body_class: Option<CtxFn<Vec<String>>>,
    /// `get_post_class( $class, $post )` (rf-query). Fallback: the post-type / status /
    /// format classes of post-template.php without taxonomy terms.
    pub post_class: Option<Arc<dyn Fn(&Ctx, &[String], u64) -> Vec<String> + Send + Sync>>,
}

fn bridges(ctx: &Ctx) -> MediaBridges {
    ctx.reg::<MediaBridges>().cloned().unwrap_or_default()
}

/// Per-request replacements of PHP statics / globals used by media.php.
#[derive(Default)]
pub struct MediaState {
    /// `get_post()` fallback when no bridge is installed.
    pub current_post: Option<u64>,
    /// `$content_width` fallback when no bridge is installed.
    pub content_width: Option<i64>,
    /// `gallery_shortcode()`'s `static $instance`.
    pub gallery_instance: u64,
    /// `wp_playlist_shortcode()`'s `static $instance` / `static $is_loaded`.
    pub playlist_instance: u64,
    pub playlist_loaded: bool,
    /// `wp_audio_shortcode()` / `wp_video_shortcode()` instances.
    pub audio_instance: u64,
    pub video_instance: u64,
    /// `wp_increase_content_media_count()`'s static counter.
    pub content_media_count: i64,
    /// `wp_high_priority_element_flag()`'s static flag (`None` = initial `true`).
    pub high_priority_element: Option<bool>,
    /// `wp_omit_loading_attr_threshold()`'s static.
    pub omit_threshold: Option<i64>,
    /// `wp_unique_prefixed_id()`'s counters.
    pub prefixed_ids: HashMap<String, u64>,
    /// `_wp_image_editor_choose()` cache (the `wp_image_editor_choose` cache entry).
    pub editor_choice: HashMap<String, Option<String>>,
}

/// Run `f` with the media request state.
pub fn with_state<T>(ctx: &Ctx, f: impl FnOnce(&mut MediaState) -> T) -> T {
    let st = ctx.st::<MediaState>();
    let mut st = st.borrow_mut();
    f(&mut st)
}

/// Set the global `$post` used by media functions when no [`MediaBridges::current_post_id`]
/// is installed (e.g. in tests or CLI tasks).
pub fn set_current_post(ctx: &Ctx, post_id: Option<u64>) {
    with_state(ctx, |s| s.current_post = post_id);
}

/// Set `$content_width` when no [`MediaBridges::content_width`] is installed.
pub fn set_content_width(ctx: &Ctx, width: Option<i64>) {
    with_state(ctx, |s| s.content_width = width);
}

/// `get_post()` (global `$post`) → ID.
pub fn current_post_id(ctx: &Ctx) -> Option<u64> {
    match bridges(ctx).current_post_id {
        Some(f) => f(ctx),
        None => with_state(ctx, |s| s.current_post),
    }
}

/// `is_feed()`.
pub fn is_feed(ctx: &Ctx) -> bool {
    bridges(ctx).is_feed.is_some_and(|f| f(ctx))
}

/// `is_embed()`.
pub fn is_embed(ctx: &Ctx) -> bool {
    bridges(ctx).is_embed.is_some_and(|f| f(ctx))
}

/// Main query / loop facts.
pub fn loop_state(ctx: &Ctx) -> LoopState {
    bridges(ctx).loop_state.map(|f| f(ctx)).unwrap_or_default()
}

/// `$content_width` (0 when unset).
pub fn content_width(ctx: &Ctx) -> i64 {
    match bridges(ctx).content_width {
        Some(f) => f(ctx),
        None => with_state(ctx, |s| s.content_width).unwrap_or(0),
    }
}

/// `current_theme_supports( $feature, ...$args )`.
pub fn current_theme_supports(ctx: &Ctx, feature: &str, args: &[Value]) -> bool {
    match bridges(ctx).current_theme_supports {
        Some(f) => f(ctx, feature, args),
        None => rf_models::posts::current_theme_supports(ctx, feature, args),
    }
}

/// `get_edit_post_link( $post, $context )`.
pub fn get_edit_post_link(ctx: &Ctx, post_id: u64, context: &str) -> Option<String> {
    if let Some(f) = bridges(ctx).get_edit_post_link {
        return f(ctx, post_id, context);
    }
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten()?;
    let action = if post.post_type == "revision" { "" } else { "&amp;action=edit" };
    let action = if context == "display" { action.to_string() } else { action.replace("&amp;", "&") };
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type)?;
    let edit_link = pto.edit_link.clone();
    if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post.id)]) {
        return None;
    }
    let link = if edit_link.is_empty() {
        String::new()
    } else {
        rf_core::links::admin_url(ctx, &format!("{}{action}", edit_link.replace("%d", &post.id.to_string())))
    };
    let out = rf_core::hooks::apply_filters(ctx, "get_edit_post_link", json!(link), &[json!(post.id), json!(context)]);
    if out.is_null() || out == Value::Bool(false) {
        return None;
    }
    Some(rf_core::php::to_php_string(&out))
}

/// `get_edit_user_link( $user_id )`.
pub fn get_edit_user_link(ctx: &Ctx, user_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_edit_user_link {
        return f(ctx, user_id);
    }
    if !rf_models::capabilities::current_user_can(ctx, "edit_user", &[json!(user_id)]) {
        return String::new();
    }
    let link = if ctx.current_user_id() == user_id {
        rf_core::links::admin_url(ctx, "profile.php")
    } else {
        rf_core::util::add_query_arg(&[("user_id", Some(&user_id.to_string()))], &rf_core::links::admin_url(ctx, "user-edit.php"))
    };
    rf_core::hooks::apply_filters_str(ctx, "get_edit_user_link", link, &[json!(user_id)])
}

/// `get_the_title( $post )`.
pub fn get_the_title(ctx: &Ctx, post_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_the_title {
        return f(ctx, post_id);
    }
    let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id) else {
        return rf_core::hooks::apply_filters_str(ctx, "the_title", "", &[json!(post_id)]);
    };
    let mut title = post.post_title.clone();
    if !ctx.is_admin() {
        if !post.post_password.is_empty() {
            let fmt = rf_l10n::__(ctx, "Protected: %s", "default");
            let fmt = rf_core::hooks::apply_filters_str(ctx, "protected_title_format", fmt, &[post.to_value()]);
            title = fmt.replacen("%s", &title, 1);
        } else if post.post_status == "private" {
            let fmt = rf_l10n::__(ctx, "Private: %s", "default");
            let fmt = rf_core::hooks::apply_filters_str(ctx, "private_title_format", fmt, &[post.to_value()]);
            title = fmt.replacen("%s", &title, 1);
        }
    }
    rf_core::hooks::apply_filters_str(ctx, "the_title", title, &[json!(post.id)])
}

/// `get_media_states( $post )` via the bridge, else the local port.
pub fn get_media_states(ctx: &Ctx, post_id: u64) -> Vec<String> {
    match bridges(ctx).get_media_states {
        Some(f) => f(ctx, post_id),
        None => crate::js::get_media_states(ctx, post_id),
    }
}

/// `wp_print_media_templates()` output via the bridge, else the local port.
pub fn print_media_templates(ctx: &Ctx) -> String {
    match bridges(ctx).print_media_templates {
        Some(f) => f(ctx),
        None => crate::templates::wp_print_media_templates(ctx),
    }
}

/// `is_singular()` via the bridge (fallback false).
pub fn is_singular(ctx: &Ctx) -> bool {
    bridges(ctx).is_singular.is_some_and(|f| f(ctx))
}

/// `is_attachment()` via the bridge (fallback false).
pub fn is_attachment(ctx: &Ctx) -> bool {
    bridges(ctx).is_attachment.is_some_and(|f| f(ctx))
}

/// `url_to_postid( $url )` via the bridge, else a plain-permalink fallback.
pub fn url_to_postid(ctx: &Ctx, url: &str) -> u64 {
    if let Some(f) = bridges(ctx).url_to_postid {
        return f(ctx, url);
    }
    let home = rf_core::links::home_url(ctx, "");
    let host_of = |u: &str| rf_formatting::url::parse_url(u).and_then(|p| p.host);
    if host_of(url) != host_of(&home) {
        return 0;
    }
    let q = url.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or("")).unwrap_or("");
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if matches!(k, "p" | "page_id" | "attachment_id") {
            let id = rf_core::php::intval(v);
            if id > 0 {
                return id as u64;
            }
        }
    }
    0
}

/// `get_author_posts_url( $author_id )` via the bridge, else the plain form.
pub fn get_author_posts_url(ctx: &Ctx, author_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_author_posts_url {
        return f(ctx, author_id);
    }
    let link = rf_core::links::home_url(ctx, &format!("?author={author_id}"));
    let nicename = rf_models::users::get_userdata(ctx, author_id).ok().flatten().map(|u| u.user_nicename).unwrap_or_default();
    rf_core::hooks::apply_filters_str(ctx, "author_link", link, &[json!(author_id), json!(nicename)])
}

/// `user_trailingslashit( $url, $type_of_url )` via the bridge, else the fallback.
pub fn user_trailingslashit(ctx: &Ctx, url: &str, type_of_url: &str) -> String {
    if let Some(f) = bridges(ctx).user_trailingslashit {
        return f(ctx, url, type_of_url);
    }
    let ps = rf_core::options::get_option_str(ctx, "permalink_structure");
    let s = if ps.ends_with('/') { rf_core::util::trailingslashit(url) } else { rf_core::util::untrailingslashit(url) };
    rf_core::hooks::apply_filters_str(ctx, "user_trailingslashit", s, &[json!(type_of_url)])
}

/// `is_404()` via the bridge (fallback false).
pub fn is_404(ctx: &Ctx) -> bool {
    bridges(ctx).is_404.is_some_and(|f| f(ctx))
}

/// `get_permalink( $post )` via the bridge, else rf-models.
pub fn get_permalink(ctx: &Ctx, post_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_permalink {
        return f(ctx, post_id);
    }
    match rf_models::posts::get_post(ctx, post_id) {
        Ok(Some(p)) => rf_models::posts::get_permalink(ctx, &p).unwrap_or_default(),
        _ => String::new(),
    }
}

/// `get_the_excerpt( $post )` via the bridge, else the fallback documented on the slot.
pub fn get_the_excerpt(ctx: &Ctx, post_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_the_excerpt {
        return f(ctx, post_id);
    }
    let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id) else { return String::new() };
    if rf_models::posts::post_password_required(ctx, post.id).unwrap_or(false) {
        return rf_l10n::__(ctx, "There is no excerpt because this is a protected post.", "default");
    }
    rf_core::hooks::apply_filters_str(ctx, "get_the_excerpt", post.post_excerpt.clone(), &[post.to_value()])
}

/// `get_language_attributes()` via the bridge, else rf-core's shared implementation.
pub fn get_language_attributes(ctx: &Ctx) -> String {
    if let Some(f) = bridges(ctx).get_language_attributes {
        return f(ctx);
    }
    rf_core::bloginfo::get_language_attributes(ctx, "html")
}

/// `wp_get_document_title()` via the bridge, else the fallback.
pub fn wp_get_document_title(ctx: &Ctx) -> String {
    if let Some(f) = bridges(ctx).wp_get_document_title {
        return f(ctx);
    }
    let pre = rf_core::hooks::apply_filters_str(ctx, "pre_get_document_title", String::new(), &[]);
    if !pre.is_empty() {
        return pre;
    }
    let blogname = rf_core::options::get_option_str(ctx, "blogname");
    let mut parts = serde_json::Map::new();
    match current_post_id(ctx) {
        Some(id) if !is_404(ctx) => {
            parts.insert("title".into(), json!(get_the_title(ctx, id)));
            parts.insert("site".into(), json!(blogname));
        }
        _ => {
            parts.insert("title".into(), json!(blogname));
        }
    }
    let sep = rf_core::hooks::apply_filters_str(ctx, "document_title_separator", "-".to_string(), &[]);
    let parts = rf_core::hooks::apply_filters(ctx, "document_title_parts", Value::Object(parts), &[]);
    let list: Vec<String> = match &parts {
        Value::Object(m) => m.values().map(rf_core::php::to_php_string).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    };
    let title = list.join(&format!(" {sep} "));
    let title = rf_formatting::texturize::wptexturize(ctx, &title);
    let title = rf_formatting::texturize::convert_chars(&title);
    let title = rf_formatting::escape::esc_html(ctx, &title);
    let title = crate::embed_template::capital_p_dangit(ctx, &title);
    rf_core::hooks::apply_filters_str(ctx, "document_title", title, &[])
}

/// `get_body_class()` via the bridge, else [`crate::embed_template::get_body_class_fallback`].
pub fn body_class(ctx: &Ctx) -> Vec<String> {
    match bridges(ctx).body_class {
        Some(f) => f(ctx),
        None => crate::embed_template::get_body_class_fallback(ctx),
    }
}

/// `get_post_class( $class, $post )` via the bridge, else
/// [`crate::embed_template::get_post_class_fallback`].
pub fn post_class(ctx: &Ctx, class: &[String], post_id: u64) -> Vec<String> {
    match bridges(ctx).post_class {
        Some(f) => f(ctx, class, post_id),
        None => crate::embed_template::get_post_class_fallback(ctx, class, post_id),
    }
}

/// `wp_unique_prefixed_id( $prefix )` — the shared per-request counters of rf-core.
pub fn wp_unique_prefixed_id(ctx: &Ctx, prefix: &str) -> String {
    rf_core::util::wp_unique_prefixed_id(ctx, prefix)
}
