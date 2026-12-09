//! Pluggable slots for functionality owned by sibling crates (rf-query, rf-theme,
//! rf-media, rf-frontend, ...), which rf-rest must not depend on.
//!
//! The integrator fills [`RestBridges`] at boot:
//! ```ignore
//! let br = b.registry::<rf_rest::bridges::RestBridges>();
//! br.stylesheet = Some(Arc::new(|ctx| rf_theme::get_stylesheet(ctx)));
//! br.posts_query = Some(Arc::new(|ctx, args| rf_query::WP_Query::new(ctx, args)...));
//! ```
//! Every slot has a documented fallback that ports the needed PHP locally.

use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// The queried object of the main query (for `rest_get_queried_resource_route()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueriedObject {
    None,
    /// `is_singular()`.
    Post(u64),
    /// `is_category() || is_tag() || is_tax()`.
    Term(u64),
    /// `is_author()`.
    Author(u64),
}

/// The `$id_or_email` argument of the avatar functions.
#[derive(Clone, Debug)]
pub enum AvatarFor {
    User(u64),
    Email(String),
    Comment(Box<rf_models::Comment>),
}

impl AvatarFor {
    /// The value passed to the avatar filters.
    pub fn to_value(&self) -> Value {
        match self {
            AvatarFor::User(id) => json!(id),
            AvatarFor::Email(e) => json!(e),
            AvatarFor::Comment(c) => json!({
                "__class": "WP_Comment",
                "comment_ID": c.comment_id.to_string(),
                "comment_post_ID": c.comment_post_id.to_string(),
                "comment_author": c.comment_author,
                "comment_author_email": c.comment_author_email,
                "user_id": c.user_id.to_string(),
                "comment_type": c.comment_type,
            }),
        }
    }
}

/// Result of a posts query (`WP_Query` → `posts`, `found_posts`, `max_num_pages`).
#[derive(Debug, Clone, Default)]
pub struct PostsQueryResult {
    pub posts: Vec<Post>,
    pub found_posts: u64,
    pub max_num_pages: u64,
}

/// An uploaded/sideloaded file handed to the media slot.
#[derive(Debug, Clone, Default)]
pub struct MediaUpload {
    pub name: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// Media operations of `WP_REST_Attachments_Controller` (rf-media).
pub trait MediaHandler: Send + Sync {
    /// `upload_from_file()` / `upload_from_data()` + `wp_insert_attachment()` +
    /// `wp_generate_attachment_metadata()` (without the REST response): returns the new
    /// attachment ID. `request_params` are the request's params (title, caption, ...).
    fn insert_attachment(
        &self,
        ctx: &Ctx,
        file: &MediaUpload,
        request_params: &Map<String, Value>,
    ) -> RfResult<Result<u64, WpError>>;
    /// `wp_get_attachment_metadata()` → `media_details` for the response.
    fn media_details(&self, ctx: &Ctx, attachment_id: u64) -> Value;
    /// `edit_media_item()` (rotation/crop); returns the new attachment ID.
    fn edit_media_item(
        &self,
        ctx: &Ctx,
        attachment_id: u64,
        params: &Map<String, Value>,
    ) -> RfResult<Result<u64, WpError>>;
    /// `post_process_item()` (`action` = `create-image-subsizes`).
    fn post_process_item(
        &self,
        ctx: &Ctx,
        attachment_id: u64,
        action: &str,
    ) -> RfResult<Result<(), WpError>>;
    /// `create_item_from_url()`'s download + `media_handle_sideload( $file_array, $post_id )`
    /// (`download_url()`, `check_upload_size()`, the `wp_max_upload_size()` cap): returns
    /// the new attachment ID. The URL/filename/capability checks are done by rf-rest.
    fn sideload_from_url(
        &self,
        ctx: &Ctx,
        url: &str,
        filename: &str,
        post_id: u64,
    ) -> RfResult<Result<u64, WpError>> {
        let _ = (ctx, url, filename, post_id);
        Ok(Err(WpError::with_data(
            "rest_upload_unsupported",
            "Media uploads are not supported by this server configuration.",
            json!({"status": 501}),
        )))
    }
    /// `sideload_item()` (client-side media processing sub-size upload).
    fn sideload_item(
        &self,
        ctx: &Ctx,
        attachment_id: u64,
        file: &MediaUpload,
        image_size: &str,
    ) -> RfResult<Result<(), WpError>> {
        let _ = (ctx, attachment_id, file, image_size);
        Ok(Err(WpError::with_data(
            "rest_not_supported",
            "Not supported.",
            json!({"status": 501}),
        )))
    }
}

type F<A, R> = Arc<dyn Fn(&Ctx, A) -> R + Send + Sync>;

/// Boot registry of pluggable implementations. Unset slots use the local fallbacks.
#[derive(Default, Clone)]
pub struct RestBridges {
    /// `get_queried_object()` classification. Fallback: [`QueriedObject::None`].
    pub queried_object: Option<Arc<dyn Fn(&Ctx) -> QueriedObject + Send + Sync>>,
    /// `get_avatar_url( $id_or_email, array( 'size' => $size ) )` (link-template.php).
    /// Fallback: local port of `get_avatar_data()` (Gravatar).
    pub avatar_url: Option<Arc<dyn Fn(&Ctx, &AvatarFor, i64) -> String + Send + Sync>>,
    /// `get_avatar_url()` keeping PHP's `false` result (`None`), e.g. for pingbacks.
    /// Takes precedence over [`RestBridges::avatar_url`] in [`get_avatar_url_opt`].
    pub avatar_url_opt: Option<Arc<dyn Fn(&Ctx, &AvatarFor, i64) -> Option<String> + Send + Sync>>,
    /// `get_stylesheet()`. Fallback: `stylesheet` option through the `stylesheet` filter.
    pub stylesheet: Option<Arc<dyn Fn(&Ctx) -> String + Send + Sync>>,
    /// `get_theme_mod( 'custom_logo', 0 )`. Fallback: `theme_mods_{stylesheet}` option +
    /// `theme_mod_custom_logo` filter.
    pub custom_logo: Option<Arc<dyn Fn(&Ctx) -> i64 + Send + Sync>>,
    /// `get_site_icon_url( $size )`. Fallback: `wp_get_attachment_image_url()` approximated
    /// by the attachment URL + `get_site_icon_url` filter.
    pub site_icon_url: Option<F<i64, String>>,
    /// `wp_get_theme()->get_page_templates( $post, $post_type )` (rf-theme). Fallback:
    /// no templates (only the `theme_{post_type}_templates` filter).
    pub page_templates:
        Option<Arc<dyn Fn(&Ctx, Option<&Post>, &str) -> IndexMap<String, String> + Send + Sync>>,
    /// `new WP_Query( $args )` (rf-query) for the posts / search controllers. Fallback:
    /// the local SQL implementation in [`crate::controllers::posts_query`].
    pub posts_query: Option<Arc<dyn Fn(&Ctx, &Value) -> RfResult<PostsQueryResult> + Send + Sync>>,
    /// `setup_postdata( $post )` / `$GLOBALS['post'] = $post` before rendering content.
    pub setup_postdata: Option<Arc<dyn Fn(&Ctx, Option<&Post>) + Send + Sync>>,
    /// `get_sample_permalink( $post )` → `(permalink template, post name)` (wp-admin
    /// post.php). Fallback: local port for plain/pretty permalinks via `get_permalink`.
    pub sample_permalink: Option<Arc<dyn Fn(&Ctx, &Post) -> (String, String) + Send + Sync>>,
    /// Media handling (rf-media). Fallback: upload/edit endpoints return
    /// `rest_upload_unsupported` errors and `media_details` comes from
    /// `_wp_attachment_metadata`.
    pub media: Option<Arc<dyn MediaHandler>>,
    /// `get_oembed_response_data( $post, $width )` (embed.php, rf-media). Fallback: local
    /// port without the `html` member computed by the embed template.
    pub oembed_response_data: Option<Arc<dyn Fn(&Ctx, &Post, i64) -> Value + Send + Sync>>,
    /// `get_post_embed_html( $width, $height, $post )` (rf-media). Fallback: empty.
    pub post_embed_html: Option<Arc<dyn Fn(&Ctx, &Post, i64, i64) -> String + Send + Sync>>,
    /// The `oembed/1.0/proxy` request (`WP_oEmbed::get_html` / `wp_oembed_get`). Fallback:
    /// `oembed_invalid_url` error.
    pub oembed_proxy: Option<
        Arc<dyn Fn(&Ctx, &Map<String, Value>) -> RfResult<Result<Value, WpError>> + Send + Sync>,
    >,
    /// `url_to_postid( $url )` (rf-rewrite). Fallback: only `?p=` / `?page_id=` /
    /// `?attachment_id=` query URLs on the home host.
    pub url_to_postid: Option<Arc<dyn Fn(&Ctx, &str) -> u64 + Send + Sync>>,
    /// `get_author_posts_url( $author_id )` (rf-rewrite). Fallback: `?author=ID` for plain
    /// permalinks, `/author/{nicename}/` otherwise, through the `author_link` filter.
    pub author_posts_url: Option<Arc<dyn Fn(&Ctx, u64) -> String + Send + Sync>>,
    /// `get_term_link( $term )` before the `tag_link` / `category_link` / `term_link`
    /// filters (rf-rewrite). Fallback: plain `?cat=` / `?{query_var}=` links, or the
    /// taxonomy's `rewrite` slug when pretty permalinks are on.
    pub term_link: Option<Arc<dyn Fn(&Ctx, &rf_models::Term) -> String + Send + Sync>>,
    /// `get_preview_post_link( $post, $query_args )` before the `preview_post_link` filter
    /// (rf-rewrite / rf-query). Fallback: `get_permalink()` + the query args + `preview=true`
    /// for viewable post types.
    pub preview_post_link:
        Option<Arc<dyn Fn(&Ctx, &Post, &Map<String, Value>) -> String + Send + Sync>>,
    /// Parent controllers for the native revisions / autosaves controllers, keyed by the
    /// parent post type's `rest_controller_class` when that class is served by a bridge
    /// (e.g. `WP_REST_Menu_Items_Controller` for `nav_menu_item` autosaves). Fallback: a
    /// `WP_REST_Posts_Controller` of the post type.
    pub parent_controllers: IndexMap<
        String,
        Arc<
            dyn Fn(&Ctx, &str) -> std::rc::Rc<dyn crate::controllers::revisions::ParentController>
                + Send
                + Sync,
        >,
    >,
    /// Extra route registration for wave-3 controllers (themes, plugins, widgets, menus,
    /// templates, global styles, ...), called inside `create_initial_rest_routes()` at
    /// the position of the given PHP controller class name.
    pub controller_routes: IndexMap<String, Arc<dyn Fn(&Ctx, &str) + Send + Sync>>,
}

fn bridges(ctx: &Ctx) -> Option<&RestBridges> {
    ctx.reg::<RestBridges>()
}

/// The configured media handler, if any.
pub fn media(ctx: &Ctx) -> Option<Arc<dyn MediaHandler>> {
    bridges(ctx).and_then(|b| b.media.clone())
}

/// `get_queried_object()` classification.
pub fn queried_object(ctx: &Ctx) -> QueriedObject {
    match bridges(ctx).and_then(|b| b.queried_object.clone()) {
        Some(f) => f(ctx),
        None => QueriedObject::None,
    }
}

/// `get_stylesheet()`.
pub fn get_stylesheet(ctx: &Ctx) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.stylesheet.clone()) {
        return f(ctx);
    }
    let s = rf_core::options::get_option_str(ctx, "stylesheet");
    rf_core::hooks::apply_filters_str(ctx, "stylesheet", s, &[])
}

/// `get_theme_mod( $name, $default )` fallback (theme_mods_{stylesheet} option).
pub fn get_theme_mod(ctx: &Ctx, name: &str, default: Value) -> Value {
    let theme = rf_core::options::get_option_str(ctx, "stylesheet");
    let mods = rf_core::options::get_option(ctx, &format!("theme_mods_{theme}"));
    let v = mods
        .get(name)
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(default);
    apply_filters(ctx, &format!("theme_mod_{name}"), v, &[])
}

/// `get_theme_mod( 'custom_logo', 0 )`.
pub fn get_theme_mod_custom_logo(ctx: &Ctx) -> i64 {
    if let Some(f) = bridges(ctx).and_then(|b| b.custom_logo.clone()) {
        return f(ctx);
    }
    crate::util::int(&get_theme_mod(ctx, "custom_logo", json!(0)))
}

/// `get_site_icon_url( $size )`.
pub fn get_site_icon_url(ctx: &Ctx, size: i64) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.site_icon_url.clone()) {
        return f(ctx, size);
    }
    let id = crate::util::int(&rf_core::options::get_option_or(ctx, "site_icon", json!(0)));
    let mut url = String::new();
    if id > 0 {
        url = rf_models::attachments::wp_get_attachment_url(ctx, id as u64)
            .ok()
            .flatten()
            .unwrap_or_default();
    }
    rf_core::hooks::apply_filters_str(ctx, "get_site_icon_url", url, &[json!(size), json!(0)])
}

/// `wp_get_theme()->get_page_templates( $post, $post_type )`.
pub fn get_page_templates(
    ctx: &Ctx,
    post: Option<&Post>,
    post_type: &str,
) -> IndexMap<String, String> {
    if let Some(f) = bridges(ctx).and_then(|b| b.page_templates.clone()) {
        return f(ctx, post, post_type);
    }
    let v = apply_filters(
        ctx,
        &format!("theme_{post_type}_templates"),
        json!([]),
        &[
            json!({"__class": "WP_Theme"}),
            post.map(crate::util::post_hook_value)
                .unwrap_or(Value::Null),
            json!(post_type),
        ],
    );
    crate::util::to_map(&v)
        .into_iter()
        .map(|(k, v)| (k, to_php_string(&v)))
        .collect()
}

/// `current_theme_supports( $feature )` (delegates to rf-models' content bridge).
pub fn current_theme_supports(ctx: &Ctx, feature: &str) -> bool {
    rf_models::posts::insert::current_theme_supports(ctx, feature, &[])
}

/// `setup_postdata()` / global `$post` for content rendering.
pub fn setup_postdata(ctx: &Ctx, post: Option<&Post>) {
    if let Some(f) = bridges(ctx).and_then(|b| b.setup_postdata.clone()) {
        f(ctx, post);
    }
}

/// `wp_is_client_side_media_processing_enabled()` (media.php).
pub fn wp_is_client_side_media_processing_enabled(ctx: &Ctx) -> bool {
    let host = ctx
        .req
        .headers
        .get("host")
        .cloned()
        .unwrap_or_else(|| ctx.req.host.clone());
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    let enabled =
        rf_core::links::is_ssl(ctx) || host == "localhost" || host.ends_with(".localhost");
    rf_core::hooks::apply_filters_bool(ctx, "wp_client_side_media_processing_enabled", enabled, &[])
}

/// `wp_get_registered_image_subsizes()`.
pub fn wp_get_registered_image_subsizes(ctx: &Ctx) -> Value {
    Value::Object(
        rf_models::attachments::wp_get_registered_image_subsizes(ctx)
            .into_iter()
            .collect(),
    )
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn avatar_default_opt(ctx: &Ctx) -> Value {
    match rf_core::options::get_option(ctx, "avatar_default") {
        Value::Null | Value::Bool(false) => json!("mystery"),
        v => v,
    }
}

/// `get_avatar_url( $id_or_email, array( 'size' => $size ) )`.
pub fn get_avatar_url(ctx: &Ctx, id_or_email: &AvatarFor, size: i64) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.avatar_url.clone()) {
        return f(ctx, id_or_email, size);
    }
    let d = get_avatar_data(ctx, id_or_email, &json!({"size": size}));
    match d.get("url") {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// `get_avatar_url( $id_or_email, array( 'size' => $size ) )` where `None` is PHP `false`.
pub fn get_avatar_url_opt(ctx: &Ctx, id_or_email: &AvatarFor, size: i64) -> Option<String> {
    let b = bridges(ctx);
    if let Some(f) = b.and_then(|b| b.avatar_url_opt.clone()) {
        return f(ctx, id_or_email, size);
    }
    if let Some(f) = b.and_then(|b| b.avatar_url.clone()) {
        return Some(f(ctx, id_or_email, size));
    }
    let d = get_avatar_data(ctx, id_or_email, &json!({"size": size}));
    match d.get("url") {
        Some(Value::String(s)) if !s.is_empty() && s != "0" => Some(s.clone()),
        _ => None,
    }
}

/// `get_avatar_data( $id_or_email, $args )` (link-template.php), local port.
pub fn get_avatar_data(ctx: &Ctx, id_or_email: &AvatarFor, args: &Value) -> Value {
    let defaults = json!({
        "size": 96, "height": null, "width": null,
        "default": avatar_default_opt(ctx),
        "force_default": false,
        "rating": rf_core::options::get_option(ctx, "avatar_rating"),
        "scheme": null, "processed_args": null, "extra_attr": "",
    });
    let mut a = rf_core::util::wp_parse_args(args, &defaults);
    let num = |v: &Value| crate::util::is_numeric(v);
    let size = if num(&a["size"]) {
        let s = rf_core::php::absint(&a["size"]);
        if s == 0 { 96 } else { s }
    } else {
        96
    };
    a["size"] = json!(size);
    for k in ["height", "width"] {
        let v = if num(&a[k]) {
            let s = rf_core::php::absint(&a[k]);
            if s == 0 { size } else { s }
        } else {
            size
        };
        a[k] = json!(v);
    }
    if !truthy(&a["default"]) {
        a["default"] = avatar_default_opt(ctx);
    }
    match to_php_string(&a["default"]).as_str() {
        "mm" | "mystery" | "mysteryman" => a["default"] = json!("mm"),
        "gravatar_default" => a["default"] = Value::Bool(false),
        _ => {}
    }
    a["force_default"] = Value::Bool(truthy(&a["force_default"]));
    a["rating"] = json!(to_php_string(&a["rating"]).to_lowercase());
    a["found_avatar"] = Value::Bool(false);
    let idv = id_or_email.to_value();
    a = apply_filters(ctx, "pre_get_avatar_data", a, std::slice::from_ref(&idv));
    if a.get("url").is_some_and(|u| !u.is_null()) {
        return apply_filters(ctx, "get_avatar_data", a, &[idv]);
    }
    let mut email_hash = String::new();
    let mut user = None;
    let mut email = String::new();
    match id_or_email {
        AvatarFor::User(id) => user = rf_models::users::get_userdata(ctx, *id).ok().flatten(),
        AvatarFor::Email(s) => {
            if s.contains("@sha256.gravatar.com") || s.contains("@md5.gravatar.com") {
                email_hash = s.split('@').next().unwrap_or("").to_string();
            } else {
                email = s.clone();
            }
        }
        AvatarFor::Comment(c) => {
            let ctype = if c.comment_type.is_empty() {
                "comment".to_string()
            } else {
                c.comment_type.clone()
            };
            let types = apply_filters(ctx, "get_avatar_comment_types", json!(["comment"]), &[]);
            let allowed = crate::util::array_values(&types)
                .iter()
                .any(|t| to_php_string(t) == ctype);
            if !allowed {
                a["url"] = Value::Bool(false);
                return apply_filters(ctx, "get_avatar_data", a, &[idv]);
            }
            if c.user_id != 0 {
                user = rf_models::users::get_userdata(ctx, c.user_id)
                    .ok()
                    .flatten();
            }
            if user.is_none() && !c.comment_author_email.is_empty() {
                email = c.comment_author_email.clone();
            }
        }
    }
    if email_hash.is_empty() {
        if let Some(u) = &user {
            email = u.user_email.clone();
        }
        if !email.is_empty() {
            email_hash = sha256_hex(&email.trim().to_lowercase());
        }
    }
    if !email_hash.is_empty() {
        a["found_avatar"] = Value::Bool(true);
    }
    let mut url_args: Vec<(String, String)> = vec![("s".into(), to_php_string(&a["size"]))];
    if truthy(&a["default"]) {
        url_args.push(("d".into(), to_php_string(&a["default"])));
    }
    if truthy(&a["force_default"]) {
        url_args.push(("f".into(), "y".into()));
    }
    if truthy(&a["rating"]) {
        url_args.push(("r".into(), to_php_string(&a["rating"])));
    }
    if to_php_string(&a["default"]) == "initials" {
        let mut name = String::new();
        if let Some(u) = &user {
            let first = to_php_string(&rf_models::users::get_user_meta(
                ctx,
                u.id,
                "first_name",
                true,
            ));
            let last = to_php_string(&rf_models::users::get_user_meta(
                ctx,
                u.id,
                "last_name",
                true,
            ));
            if !u.display_name.is_empty() {
                name = u.display_name.clone();
            } else if !first.is_empty() && !last.is_empty() {
                name = crate::util::sprintf(
                    &crate::util::tr_x(
                        ctx,
                        "%1$s %2$s",
                        "Display name based on first name and last name",
                    ),
                    &[&first, &last],
                );
            } else {
                name = u.user_login.clone();
            }
        } else if let AvatarFor::Comment(c) = id_or_email {
            name = c.comment_author.clone();
        } else if let AvatarFor::Email(e) = id_or_email
            && let Some(p) = e.find('@')
        {
            name = e[..p].replace(['.', '_', '-'], " ");
        }
        if !name.is_empty() {
            let cjk = name.chars().any(|c| {
                matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x309F | 0x30A0..=0x30FF | 0xAC00..=0xD7AF | 0x1100..=0x11FF)
            });
            let initials: String = if !name.contains(' ') || cjk {
                name.chars().take(2).collect()
            } else {
                let first = name.chars().next().map(String::from).unwrap_or_default();
                let lastpos = name.rfind(' ').map(|p| p + 1).unwrap_or(0);
                let last = name[lastpos..]
                    .chars()
                    .next()
                    .map(String::from)
                    .unwrap_or_default();
                first + &last
            };
            url_args.push(("initials".into(), initials));
        }
    }
    let url = format!("https://secure.gravatar.com/avatar/{email_hash}");
    let enc: Vec<(String, String)> = url_args
        .into_iter()
        .map(|(k, v)| (k, rf_core::util::rawurlencode(&v)))
        .collect();
    let pairs: Vec<(&str, Option<&str>)> = enc
        .iter()
        .map(|(k, v)| (k.as_str(), Some(v.as_str())))
        .collect();
    let url = rf_core::util::add_query_arg(&pairs, &url);
    let url = apply_filters(ctx, "get_avatar_url", json!(url), &[idv.clone(), a.clone()]);
    a["url"] = url;
    apply_filters(ctx, "get_avatar_data", a, &[idv])
}

/// `get_the_title( $post )` (post-template.php), local port.
pub fn get_the_title(ctx: &Ctx, post: &Post) -> String {
    let mut title = post.post_title.clone();
    if !ctx.is_admin() {
        if !post.post_password.is_empty() {
            let fmt = rf_core::hooks::apply_filters_str(
                ctx,
                "protected_title_format",
                crate::util::tr(ctx, "Protected: %s"),
                &[crate::util::post_hook_value(post)],
            );
            title = crate::util::sprintf(&fmt, &[&title]);
        } else if post.post_status == "private" {
            let fmt = rf_core::hooks::apply_filters_str(
                ctx,
                "private_title_format",
                crate::util::tr(ctx, "Private: %s"),
                &[crate::util::post_hook_value(post)],
            );
            title = crate::util::sprintf(&fmt, &[&title]);
        }
    }
    rf_core::hooks::apply_filters_str(ctx, "the_title", title, &[json!(post.id)])
}

/// `get_sample_permalink( $post )` → `(permalink, post_name)`.
pub fn get_sample_permalink(ctx: &Ctx, post: &Post) -> (String, String) {
    if let Some(f) = bridges(ctx).and_then(|b| b.sample_permalink.clone()) {
        return f(ctx, post);
    }
    crate::controllers::posts::sample_permalink_fallback(ctx, post)
}

/// `url_to_postid( $url )`.
pub fn url_to_postid(ctx: &Ctx, url: &str) -> u64 {
    if let Some(f) = bridges(ctx).and_then(|b| b.url_to_postid.clone()) {
        return f(ctx, url);
    }
    let url = rf_core::hooks::apply_filters_str(ctx, "url_to_postid", url.to_string(), &[]);
    let host_of = |u: &str| -> String {
        let rest = u.split_once("://").map(|(_, r)| r).unwrap_or("");
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
        let host = host.split(':').next().unwrap_or("");
        host.strip_prefix("www.").unwrap_or(host).to_string()
    };
    let url_host = host_of(&url);
    let home_host = host_of(&rf_core::links::home_url(ctx, ""));
    if !url_host.is_empty() && url_host != home_host {
        return 0;
    }
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r"[?&](p|page_id|attachment_id)=(\d+)").unwrap()
    });
    if let Some(c) = RE.captures(&url) {
        let id: u64 = c[2].parse().unwrap_or(0);
        if id > 0 {
            return id;
        }
    }
    0
}

/// `get_author_posts_url( $author_id )`.
pub fn get_author_posts_url(ctx: &Ctx, author_id: u64) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.author_posts_url.clone()) {
        return f(ctx, author_id);
    }
    let nicename = rf_models::users::get_userdata(ctx, author_id)
        .ok()
        .flatten()
        .map(|u| u.user_nicename)
        .unwrap_or_default();
    let structure = rf_core::options::get_option_str(ctx, "permalink_structure");
    let link = if structure.is_empty() {
        format!("{}?author={author_id}", rf_core::links::home_url(ctx, "/"))
    } else {
        let front = structure.split('%').next().unwrap_or("/").to_string();
        let front = if front.is_empty() {
            "/".to_string()
        } else {
            front
        };
        rf_core::links::home_url(
            ctx,
            &crate::util::user_trailingslashit(ctx, &format!("{front}author/{nicename}")),
        )
    };
    rf_core::hooks::apply_filters_str(
        ctx,
        "author_link",
        link,
        &[json!(author_id), json!(nicename)],
    )
}

/// `get_term_link( $term )` (taxonomy.php) with its `tag_link` / `category_link` /
/// `term_link` filters.
pub fn get_term_link(ctx: &Ctx, term: &rf_models::Term) -> String {
    let raw = match bridges(ctx).and_then(|b| b.term_link.clone()) {
        Some(f) => f(ctx, term),
        None => term_link_fallback(ctx, term),
    };
    let mut l = raw;
    if term.taxonomy == "post_tag" {
        l = rf_core::hooks::apply_filters_str(ctx, "tag_link", l, &[json!(term.term_id)]);
    } else if term.taxonomy == "category" {
        l = rf_core::hooks::apply_filters_str(ctx, "category_link", l, &[json!(term.term_id)]);
    }
    rf_core::hooks::apply_filters_str(
        ctx,
        "term_link",
        l,
        &[rf_models::terms::term_to_value(term), json!(term.taxonomy)],
    )
}

fn term_link_fallback(ctx: &Ctx, term: &rf_models::Term) -> String {
    let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy) else {
        return String::new();
    };
    let structure = rf_core::options::get_option_str(ctx, "permalink_structure");
    let rewrite = t.rewrite.clone();
    let slug_of = |v: &Value, k: &str| {
        v.get(k)
            .map(rf_core::php::to_php_string)
            .unwrap_or_default()
    };
    if !structure.is_empty() && rewrite.is_object() {
        let front = structure.split('%').next().unwrap_or("/").to_string();
        let index = structure.starts_with("/index.php");
        let root = if index { "index.php/" } else { "" };
        let with_front = rewrite
            .get("with_front")
            .map(rf_core::php::truthy)
            .unwrap_or(true);
        let base = slug_of(&rewrite, "slug");
        let mut slug = term.slug.clone();
        if rewrite
            .get("hierarchical")
            .map(rf_core::php::truthy)
            .unwrap_or(false)
        {
            let mut parts: Vec<String> = Vec::new();
            for anc in
                rf_models::terms::get_ancestors(ctx, term.term_id, &term.taxonomy, "taxonomy")
                    .unwrap_or_default()
            {
                if let Ok(Some(a)) = rf_models::terms::get_term(ctx, anc, &term.taxonomy) {
                    parts.insert(0, a.slug);
                }
            }
            parts.push(term.slug.clone());
            slug = parts.join("/");
        }
        let prefix = if with_front {
            front
        } else {
            format!("/{root}")
        };
        let path = format!("{prefix}{base}/{slug}");
        return rf_core::links::home_url(ctx, &crate::util::user_trailingslashit(ctx, &path));
    }
    let link = if term.taxonomy == "category" {
        format!("?cat={}", term.term_id)
    } else if rf_core::php::truthy(&t.query_var) {
        format!(
            "?{}={}",
            rf_core::php::to_php_string(&t.query_var),
            term.slug
        )
    } else {
        format!("?taxonomy={}&term={}", term.taxonomy, term.slug)
    };
    rf_core::links::home_url(ctx, &link)
}

/// `get_preview_post_link( $post, $query_args )` (link-template.php).
pub fn get_preview_post_link(
    ctx: &Ctx,
    post: &Post,
    query_args: &Map<String, Value>,
) -> RfResult<String> {
    let preview = match bridges(ctx).and_then(|b| b.preview_post_link.clone()) {
        Some(f) => f(ctx, post, query_args),
        None => {
            let mut preview = String::new();
            if rf_models::post_types::is_post_type_viewable(ctx, &post.post_type) {
                preview = rf_core::links::set_url_scheme(
                    ctx,
                    &rf_models::posts::get_permalink(ctx, post)?,
                    None,
                );
                let mut args = query_args.clone();
                args.insert("preview".into(), Value::String("true".into()));
                preview = crate::util::add_query_args(&args, &preview);
            }
            preview
        }
    };
    Ok(rf_core::hooks::apply_filters_str(
        ctx,
        "preview_post_link",
        preview,
        &[crate::util::post_hook_value(post)],
    ))
}
