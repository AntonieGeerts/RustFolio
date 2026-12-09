//! Wave-2 wiring: the pluggable slots of rf-query, rf-rewrite, rf-theme, rf-supports,
//! rf-rest, rf-media, rf-login, rf-admin and rf-xmlrpc, filled with each other's
//! implementations (see the table in [`crate::glue`]).
//!
//! Ownership decisions (one implementation per WordPress function in the running app):
//! * links (`get_permalink`, `get_term_link`, `get_author_posts_url`, archive / feed /
//!   pagination links, `url_to_postid`, `user_trailingslashit`, edit / preview links,
//!   shortlinks, `flush_rewrite_rules`): **rf-rewrite** (rf-query's `LinkProvider` is an
//!   adapter over rf-rewrite's unfiltered `*_raw` functions, so every filter runs once);
//! * the main query, the Loop and the global `$post`: **rf-query**;
//! * theme supports, theme mods, page templates, the active theme: **rf-theme**;
//! * avatars (`get_avatar`, `get_avatar_data`, `get_avatar_url`): **rf-rewrite**;
//! * images, embeds, uploads, `$content_width`, loading-optimization state: **rf-media**;
//! * `get_comment_link()`: **rf-models** (comment-template.php).

use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Install every wave-2 slot (called by [`crate::glue::wire`]).
pub fn wire(b: &mut AppBuilder) {
    wire_links(b);
    wire_query(b);
    wire_theme(b);
    wire_media(b);
    wire_rest(b);
    wire_login(b);
    wire_admin(b);
    wire_xmlrpc(b);
    wire_rf_hooks(b);
    wire_wave1_leftovers(b);
}

// ---------------------------------------------------------------------------------------
// Links: rf-rewrite behind rf-query's LinkProvider and every crate's permalink slot.

/// rf-query's [`rf_query::links::LinkProvider`] backed by rf-rewrite (`$wp_rewrite`).
/// Providers return unfiltered links (rf-query applies the filters), hence the `*_raw`
/// functions of rf-rewrite.
pub struct RewriteLinks;

impl rf_query::links::LinkProvider for RewriteLinks {
    fn permalink(&self, ctx: &Ctx, post: &rf_models::Post, leavename: bool) -> String {
        rf_rewrite::links::get_permalink_of(ctx, post, leavename).unwrap_or_default()
    }
    fn term_link(&self, ctx: &Ctx, term: &rf_models::Term) -> String {
        rf_rewrite::links::term_link_raw(ctx, term)
    }
    fn author_posts_url(&self, ctx: &Ctx, author_id: u64, author_nicename: &str) -> String {
        rf_rewrite::links::author_posts_url_raw(ctx, author_id as i64, author_nicename)
    }
    fn year_link(&self, ctx: &Ctx, year: i64) -> String {
        rf_rewrite::links::year_link_raw(ctx, &year.to_string())
    }
    fn month_link(&self, ctx: &Ctx, year: i64, month: i64) -> String {
        rf_rewrite::links::month_link_raw(ctx, &year.to_string(), &month.to_string())
    }
    fn day_link(&self, ctx: &Ctx, year: i64, month: i64, day: i64) -> String {
        rf_rewrite::links::day_link_raw(ctx, &year.to_string(), &month.to_string(), &day.to_string())
    }
    fn post_type_archive_link(&self, ctx: &Ctx, post_type: &str) -> String {
        match rf_models::post_types::get_post_type_object(ctx, post_type) {
            Some(pto) => rf_rewrite::links::post_type_archive_link_raw(ctx, pto),
            None => rf_core::links::home_url(ctx, &format!("?post_type={post_type}")),
        }
    }
    fn pagenum_link(&self, ctx: &Ctx, pagenum: i64) -> String {
        rf_rewrite::nav::pagenum_link_raw(ctx, pagenum)
    }
    fn term_feed_link(&self, ctx: &Ctx, term: &rf_models::Term, feed: &str) -> String {
        rf_rewrite::links::term_feed_link_raw(ctx, term, feed)
    }
    fn author_feed_link(&self, ctx: &Ctx, author_id: u64, feed: &str) -> String {
        rf_rewrite::links::author_feed_link_raw(ctx, author_id as i64, feed)
    }
    fn user_trailingslashit(&self, ctx: &Ctx, url: &str, _kind: &str) -> String {
        rf_rewrite::links::user_trailingslashit_raw(ctx, url)
    }
    fn use_trailing_slashes(&self, ctx: &Ctx) -> bool {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.use_trailing_slashes)
    }
    fn using_index_permalinks(&self, ctx: &Ctx) -> bool {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.using_index_permalinks())
    }
    fn pagination_base(&self, ctx: &Ctx) -> String {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.pagination_base.clone())
    }
    fn using_permalinks(&self, ctx: &Ctx) -> bool {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.using_permalinks())
    }
    fn search_permastruct(&self, ctx: &Ctx) -> String {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.get_search_permastruct()).unwrap_or_default()
    }
    fn feed_permastruct(&self, ctx: &Ctx) -> String {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.get_feed_permastruct()).unwrap_or_default()
    }
    fn comment_feed_permastruct(&self, ctx: &Ctx) -> String {
        rf_rewrite::state::with_wp_rewrite(ctx, |r| r.get_comment_feed_permastruct()).unwrap_or_default()
    }
    fn page_link_raw(&self, ctx: &Ctx, post: &rf_models::Post) -> String {
        rf_rewrite::links::_get_page_link(ctx, rf_rewrite::links::PostArg::Post(post), false, false)
    }
}

/// `get_permalink( $post )` (rf-rewrite), `""` for `false`.
pub fn get_permalink(ctx: &Ctx, post: &rf_models::Post) -> String {
    rf_rewrite::links::get_permalink_of(ctx, post, false).unwrap_or_default()
}

/// `get_permalink( $post_id )` (rf-rewrite), `""` for `false`.
pub fn get_permalink_id(ctx: &Ctx, post_id: u64) -> String {
    rf_rewrite::links::get_permalink(ctx, rf_rewrite::links::PostArg::Id(post_id), false).unwrap_or_default()
}

/// `get_term_link( $term )` (rf-rewrite), `""` for a `WP_Error`.
pub fn get_term_link(ctx: &Ctx, term: &rf_models::Term) -> String {
    rf_rewrite::links::get_term_link(ctx, rf_rewrite::links::TermArg::Term(term), &term.taxonomy).unwrap_or_default()
}

/// `url_to_postid( $url )` (rf-rewrite).
pub fn url_to_postid(ctx: &Ctx, url: &str) -> u64 {
    rf_rewrite::api::url_to_postid(ctx, url).unwrap_or_else(|e| {
        tracing::warn!("url_to_postid({url}): {e}");
        0
    })
}

fn wire_links(b: &mut AppBuilder) {
    rf_query::links::set_link_provider(b, Arc::new(RewriteLinks));
    let cb = b.registry::<rf_models::posts::insert::ContentBridges>();
    cb.permalink = Some(Arc::new(get_permalink));
    // rf-core's shared `get_bloginfo()` (used by rf-query, rf-login, rf-xmlrpc, rf-auth ...):
    // permalink-aware feed links (rf-rewrite), the request locale and text direction
    // (rf-l10n: `wp_lang` on wp-login.php, user locales in the admin), and the formatting
    // functions of the `bloginfo` default filters (rf-formatting).
    let bp = b.registry::<rf_core::bloginfo::BloginfoProviders>();
    bp.get_feed_link = Some(Arc::new(rf_rewrite::links::get_feed_link));
    bp.determine_locale = Some(Arc::new(rf_l10n::determine_locale));
    bp.is_rtl = Some(Arc::new(rf_l10n::is_rtl));
    bp.strip_tags = Some(Arc::new(rf_formatting::phpfn::strip_tags));
    bp.convert_chars = Some(Arc::new(rf_formatting::texturize::convert_chars));
    // default-filters.php order on `template_redirect`@11: `rest_output_link_header` (rf-rest)
    // before `wp_shortlink_header` (rf-rewrite, registered earlier): re-add the latter so the
    // `Link` headers come out in WordPress' order.
    if b.hooks.remove_filter("template_redirect", "wp_shortlink_header", Some(11)) {
        b.hooks.add_action("template_redirect", "wp_shortlink_header", 11, |ctx, _| {
            rf_rewrite::links::wp_shortlink_header(ctx);
        });
    }
}

// ---------------------------------------------------------------------------------------
// The main query (rf-query) for rf-rewrite, rf-models, rf-blocks, rf-media, rf-login ...

/// rf-rewrite's view of rf-query's main `WP_Query`: a snapshot of the flags and values
/// (the trait has no `Ctx`), with `set_404()` / `set_preview()` written through to the live
/// query.
pub struct MainQueryView {
    snap: rf_rewrite::query::SimpleQuery,
    query: Rc<rf_query::WpQuery>,
    /// `set_404()` was called through this view (the front controller then fires `set_404`).
    pub marked_404: Cell<bool>,
}

impl MainQueryView {
    /// Snapshot rf-query's `$wp_query`.
    pub fn of_main(ctx: &Ctx) -> MainQueryView {
        MainQueryView::of(ctx, rf_query::main_query(ctx))
    }

    /// Snapshot `q`.
    pub fn of(ctx: &Ctx, q: Rc<rf_query::WpQuery>) -> MainQueryView {
        use rf_rewrite::query::QueriedObject as RQ;
        let f = q.flags();
        let (query_vars, query, posts_page, embed, post, post_count, max_pages, max_cpages, comments, terms) = {
            let d = q.data();
            let terms = d
                .tax_query
                .as_ref()
                .map(|t| t.queried_terms.values().map(|qt| qt.terms.as_ref().map_or(0, Vec::len)).sum())
                .unwrap_or(0);
            (
                d.query_vars.clone(),
                d.query.clone().unwrap_or_default(),
                d.flags.is_posts_page,
                d.is_embed,
                d.post.clone(),
                d.post_count.max(0) as u64,
                d.max_num_pages.max(0) as u64,
                d.max_num_comment_pages.max(0) as u64,
                d.comments.clone(),
                terms,
            )
        };
        let queried = match q.get_queried_object(ctx) {
            Some(rf_query::QueriedObject::Post(p)) => RQ::Post(p),
            Some(rf_query::QueriedObject::Term(t)) => RQ::Term(t),
            Some(rf_query::QueriedObject::User(u)) => RQ::User(u),
            Some(rf_query::QueriedObject::PostType(n)) => RQ::PostType(n),
            None => RQ::None,
        };
        let snap = rf_rewrite::query::SimpleQuery {
            is_404: Cell::new(f.is_404),
            is_admin: f.is_admin,
            is_singular: f.is_singular,
            is_single: f.is_single,
            is_page: f.is_page,
            is_attachment: f.is_attachment,
            is_home: f.is_home,
            is_front_page: q.is_front_page(ctx),
            is_posts_page: posts_page,
            is_archive: f.is_archive,
            is_category: f.is_category,
            is_tag: f.is_tag,
            is_tax: f.is_tax,
            is_author: f.is_author,
            is_date: f.is_date,
            is_year: f.is_year,
            is_month: f.is_month,
            is_day: f.is_day,
            is_search: f.is_search,
            is_feed: f.is_feed,
            is_comment_feed: f.is_comment_feed,
            is_paged: f.is_paged,
            is_trackback: f.is_trackback,
            is_preview: Cell::new(f.is_preview),
            is_robots: f.is_robots,
            is_favicon: f.is_favicon,
            is_sitemap: f.is_sitemap,
            is_embed: embed,
            is_post_type_archive: f.is_post_type_archive,
            query_vars,
            query,
            queried_object_id: q.get_queried_object_id(ctx).max(0) as u64,
            queried_object: queried,
            post,
            post_count,
            max_num_pages: max_pages,
            max_num_comment_pages: max_cpages,
            comments,
            queried_terms_count: terms,
        };
        MainQueryView { snap, query: q, marked_404: Cell::new(false) }
    }
}

impl rf_rewrite::query::QueryView for MainQueryView {
    fn is_404(&self) -> bool {
        self.snap.is_404.get()
    }
    fn is_admin(&self) -> bool {
        self.snap.is_admin
    }
    fn is_singular(&self) -> bool {
        self.snap.is_singular
    }
    fn is_single(&self) -> bool {
        self.snap.is_single
    }
    fn is_page(&self) -> bool {
        self.snap.is_page
    }
    fn is_attachment(&self) -> bool {
        self.snap.is_attachment
    }
    fn is_home(&self) -> bool {
        self.snap.is_home
    }
    fn is_front_page(&self) -> bool {
        self.snap.is_front_page
    }
    fn is_posts_page(&self) -> bool {
        self.snap.is_posts_page
    }
    fn is_archive(&self) -> bool {
        self.snap.is_archive
    }
    fn is_category(&self) -> bool {
        self.snap.is_category
    }
    fn is_tag(&self) -> bool {
        self.snap.is_tag
    }
    fn is_tax(&self) -> bool {
        self.snap.is_tax
    }
    fn is_author(&self) -> bool {
        self.snap.is_author
    }
    fn is_date(&self) -> bool {
        self.snap.is_date
    }
    fn is_year(&self) -> bool {
        self.snap.is_year
    }
    fn is_month(&self) -> bool {
        self.snap.is_month
    }
    fn is_day(&self) -> bool {
        self.snap.is_day
    }
    fn is_search(&self) -> bool {
        self.snap.is_search
    }
    fn is_feed(&self) -> bool {
        self.snap.is_feed
    }
    fn is_comment_feed(&self) -> bool {
        self.snap.is_comment_feed
    }
    fn is_paged(&self) -> bool {
        self.snap.is_paged
    }
    fn is_trackback(&self) -> bool {
        self.snap.is_trackback
    }
    fn is_preview(&self) -> bool {
        self.snap.is_preview.get()
    }
    fn is_robots(&self) -> bool {
        self.snap.is_robots
    }
    fn is_favicon(&self) -> bool {
        self.snap.is_favicon
    }
    fn is_sitemap(&self) -> bool {
        self.snap.is_sitemap
    }
    fn is_embed(&self) -> bool {
        self.snap.is_embed
    }
    fn is_post_type_archive(&self) -> bool {
        self.snap.is_post_type_archive
    }
    fn get(&self, var: &str) -> Value {
        self.snap.query_vars.get(var).cloned().unwrap_or_else(|| json!(""))
    }
    fn query(&self) -> Map<String, Value> {
        self.snap.query.clone()
    }
    fn queried_object(&self) -> rf_rewrite::query::QueriedObject {
        self.snap.queried_object.clone()
    }
    fn queried_object_id(&self) -> u64 {
        self.snap.queried_object_id
    }
    fn post(&self) -> Option<rf_models::Post> {
        self.snap.post.clone()
    }
    fn post_count(&self) -> u64 {
        self.snap.post_count
    }
    fn max_num_pages(&self) -> u64 {
        self.snap.max_num_pages
    }
    fn max_num_comment_pages(&self) -> u64 {
        self.snap.max_num_comment_pages
    }
    fn comments(&self) -> Vec<rf_models::Comment> {
        self.snap.comments.clone()
    }
    fn queried_terms_count(&self) -> usize {
        self.snap.queried_terms_count
    }
    fn set_404(&self) {
        self.snap.is_404.set(true);
        self.marked_404.set(true);
        // `WP_Query::set_404()` without the `set_404` action (no `Ctx` here; the front
        // controller fires it through `WpQuery::set_404` when it sees `marked_404`).
        let mut d = self.query.data_mut();
        let is_feed = d.flags.is_feed;
        d.flags = rf_query::QueryFlags { is_404: true, is_feed, ..Default::default() };
    }
    fn set_preview(&self, v: bool) {
        self.snap.is_preview.set(v);
        self.query.data_mut().flags.is_preview = v;
    }
}

/// `new WP_Query( $query )` for `url_to_postid()`: the post ID when posts were found and the
/// query is singular.
fn singular_query(ctx: &Ctx, vars: &Map<String, Value>) -> Option<u64> {
    let q = rf_query::WpQuery::new(ctx, &Value::Object(vars.clone()));
    let d = q.data();
    if d.posts.is_empty() || !d.flags.is_singular {
        return None;
    }
    d.post.as_ref().map(|p| p.id)
}

fn wire_query(b: &mut AppBuilder) {
    {
        let rb = b.registry::<rf_rewrite::query::RewriteBridges>();
        rb.main_query = Some(Arc::new(|ctx| Some(Rc::new(MainQueryView::of_main(ctx)) as Rc<dyn rf_rewrite::query::QueryView>)));
        rb.current_post = Some(Arc::new(rf_query::global_post));
        rb.current_comment = Some(Arc::new(rf_query::global_comment));
        rb.singular_query = Some(Arc::new(singular_query));
        rb.loading_optimization_attributes = Some(Arc::new(|ctx, tag, attr, context| {
            match rf_media::img::wp_get_loading_optimization_attributes(ctx, tag, attr, context) {
                Value::Object(m) => m,
                _ => Map::new(),
            }
        }));
        rb.get_the_title = Some(Arc::new(|ctx, post| rf_query::post_template::get_the_title(ctx, Some(post))));
    }
    {
        let cb = b.registry::<rf_models::posts::insert::ContentBridges>();
        cb.get_posts = Some(Arc::new(|ctx, args| Ok(rf_query::query::get_posts(ctx, args))));
        cb.global_post = Some(Arc::new(rf_query::global_post));
    }
    {
        let hp = b.registry::<rf_blocks::BlockHookPoints>();
        hp.current_post = Some(Arc::new(|ctx| {
            rf_query::global_post(ctx).map(|p| p.to_value()).unwrap_or(Value::Null)
        }));
        // `$post = $global_post;` (a plain assignment, no setup_postdata()).
        hp.set_current_post = Some(Arc::new(|ctx, post| {
            rf_query::set_global_post(ctx, rf_models::posts::post_from_value(&post));
        }));
    }
}

// ---------------------------------------------------------------------------------------
// Theme (rf-theme) for rf-query, rf-models, rf-rest, rf-admin, rf-xmlrpc; the main query,
// media and links for rf-theme.

/// rf-query's [`rf_query::bridge::ThemeBridge`] over rf-theme, rf-media, rf-rewrite (avatars,
/// edit links), rf-admin (admin bar) and rf-assets.
pub struct ThemeBridge;

impl rf_query::bridge::ThemeBridge for ThemeBridge {
    fn current_theme_supports(&self, ctx: &Ctx, feature: &str) -> bool {
        rf_theme::supports::current_theme_supports(ctx, feature, &[])
    }
    fn get_theme_support(&self, ctx: &Ctx, feature: &str) -> Value {
        rf_theme::supports::get_theme_support(ctx, feature)
    }
    fn get_template(&self, ctx: &Ctx) -> String {
        rf_theme::dirs::get_template(ctx)
    }
    fn get_stylesheet(&self, ctx: &Ctx) -> String {
        rf_theme::dirs::get_stylesheet(ctx)
    }
    fn is_child_theme(&self, ctx: &Ctx) -> bool {
        rf_theme::dirs::is_child_theme(ctx)
    }
    fn wp_is_block_theme(&self, ctx: &Ctx) -> bool {
        rf_theme::wp_is_block_theme(ctx)
    }
    fn get_theme_mod(&self, ctx: &Ctx, name: &str, default: Value) -> Value {
        rf_theme::mods::get_theme_mod(ctx, name, default)
    }
    fn is_admin_bar_showing(&self, ctx: &Ctx) -> bool {
        // is_embed() is checked before the admin-bar crate's checks (admin-bar.php).
        if !ctx.env().xmlrpc_request && !ctx.env().doing_ajax && rf_query::conditionals::is_embed(ctx) {
            return false;
        }
        rf_admin::admin_bar::is_admin_bar_showing(ctx)
    }
    fn has_custom_logo(&self, ctx: &Ctx) -> bool {
        rf_theme::mods::has_custom_logo(ctx)
    }
    fn get_background_image(&self, ctx: &Ctx) -> String {
        to_php_string(&rf_theme::mods::get_background_image(ctx))
    }
    fn get_background_color(&self, ctx: &Ctx) -> String {
        to_php_string(&rf_theme::mods::get_background_color(ctx))
    }
    fn wp_get_attachment_image(&self, ctx: &Ctx, id: u64, size: &str, icon: bool, attr: &Value) -> String {
        let size = rf_models::attachments::ImageSize::Named(size.to_string());
        rf_media::img::wp_get_attachment_image(ctx, id, &size, icon, attr).unwrap_or_else(|e| {
            tracing::warn!("wp_get_attachment_image({id}): {e}");
            String::new()
        })
    }
    fn wp_video_shortcode(&self, ctx: &Ctx, atts: &Value) -> String {
        let a = rf_formatting::shortcodes::ShortcodeAttrs::from_value(atts);
        rf_media::shortcodes::wp_video_shortcode(ctx, &a, "").ok().flatten().unwrap_or_default()
    }
    fn wp_audio_shortcode(&self, ctx: &Ctx, atts: &Value) -> String {
        let a = rf_formatting::shortcodes::ShortcodeAttrs::from_value(atts);
        rf_media::shortcodes::wp_audio_shortcode(ctx, &a, "").ok().flatten().unwrap_or_default()
    }
    fn get_avatar(&self, ctx: &Ctx, user_id: u64, size: i64) -> String {
        rf_rewrite::avatar::get_avatar(ctx, &rf_rewrite::avatar::AvatarSubject::Id(user_id), size, "", "", &Value::Null)
            .unwrap_or_default()
    }
    fn get_edit_post_link(&self, ctx: &Ctx, post_id: u64) -> Option<String> {
        rf_rewrite::links::get_edit_post_link(ctx, rf_rewrite::links::PostArg::Id(post_id), "display")
    }
    fn enqueue_registered_style(&self, ctx: &Ctx, handle: &str) {
        if rf_assets::styles::wp_style_is(ctx, handle, "registered") {
            rf_assets::styles::wp_enqueue_style(ctx, handle, "", &[], Value::Bool(false), "all");
        }
    }
}

/// `wp_get_theme()->get_page_templates( $post, $post_type )` (template file => name).
pub fn page_templates(ctx: &Ctx, post: Option<&rf_models::Post>, post_type: &str) -> indexmap::IndexMap<String, String> {
    rf_theme::wp_get_theme(ctx, "", "").get_page_templates(ctx, post, post_type)
}

/// rf-theme's main-query facts from rf-query.
fn query_facts(ctx: &Ctx) -> rf_theme::slots::QueryFacts {
    let q = rf_query::main_query(ctx);
    let (is_home, is_paged, is_singular, post_count, have_posts, in_the_loop, before_loop) = {
        let d = q.data();
        (
            d.flags.is_home,
            d.flags.is_paged,
            d.flags.is_singular,
            d.post_count.max(0) as u64,
            d.current_post + 1 < d.post_count,
            d.in_the_loop,
            d.before_loop,
        )
    };
    rf_theme::slots::QueryFacts {
        is_front_page: q.is_front_page(ctx),
        is_home,
        is_paged,
        is_singular,
        queried_object_id: q.get_queried_object_id(ctx).max(0) as u64,
        post_count,
        have_posts,
        in_the_loop,
        is_main_query: q.is_main_query(ctx),
        before_loop,
    }
}

fn map_of(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn wire_theme(b: &mut AppBuilder) {
    rf_query::bridge::set_theme_bridge(b, Arc::new(ThemeBridge));
    {
        let cb = b.registry::<rf_models::posts::insert::ContentBridges>();
        cb.theme_supports = Some(Arc::new(rf_theme::supports::current_theme_supports));
        cb.page_templates = Some(Arc::new(|ctx, post| page_templates(ctx, Some(post), "").into_keys().collect()));
        cb.content_width = Some(Arc::new(rf_media::bridges::content_width));
    }
    let s = rf_theme::slots::slots_mut(b);
    s.query_facts = Some(Arc::new(query_facts));
    s.singular_loop = Some(Arc::new(|ctx, f| {
        while rf_query::conditionals::have_posts(ctx) {
            rf_query::conditionals::the_post(ctx);
            f();
        }
    }));
    s.filter_content_tags = Some(Arc::new(|ctx, html, context| rf_media::img::wp_filter_content_tags(ctx, html, Some(context))));
    s.embed_run_shortcode = Some(Arc::new(rf_media::embed::run_shortcode));
    s.embed_autoembed = Some(Arc::new(rf_media::embed::autoembed));
    s.attachment_image = Some(Arc::new(|ctx, id, size, icon, attr| {
        let size = rf_models::attachments::ImageSize::Named(size.to_string());
        rf_media::img::wp_get_attachment_image(ctx, id, &size, icon, &Value::Object(attr.clone())).unwrap_or_else(|e| {
            tracing::warn!("wp_get_attachment_image({id}): {e}");
            String::new()
        })
    }));
    s.image_srcset = Some(Arc::new(|ctx, [w, h], src, meta, id| {
        rf_media::img::wp_calculate_image_srcset(ctx, (w as i64, h as i64), src, meta, id)
    }));
    s.image_sizes = Some(Arc::new(|ctx, [w, h], src, meta, id| {
        let size = rf_models::attachments::ImageSize::Dims(w as i64, h as i64);
        rf_media::img::wp_calculate_image_sizes(ctx, &size, Some(src), Some(meta), id)
    }));
    s.loading_attributes = Some(Arc::new(|ctx, tag, attr, context| {
        map_of(rf_media::img::wp_get_loading_optimization_attributes(ctx, tag, &Value::Object(attr.clone()), context))
    }));
    s.document_title = Some(Arc::new(rf_query::general_template::wp_get_document_title));
    s.edit_post_link = Some(Arc::new(|ctx, id, context| {
        rf_rewrite::links::get_edit_post_link(ctx, rf_rewrite::links::PostArg::Id(id), context).unwrap_or_default()
    }));
    s.flush_rewrite_rules = Some(Arc::new(|ctx| rf_rewrite::api::flush_rewrite_rules(ctx, true)));
    s.bloginfo_name = Some(Arc::new(|ctx| rf_core::bloginfo::get_bloginfo(ctx, "name", "display")));
    s.language_attributes = Some(Arc::new(rf_login::util::get_language_attributes));
    s.body_class = Some(Arc::new(|ctx| {
        let classes = rf_query::post_template::get_body_class(ctx, &json!(""));
        format!("class=\"{}\"", rf_formatting::esc_attr(ctx, &classes.join(" ")))
    }));
}

// ---------------------------------------------------------------------------------------
// Media (rf-media): the Loop, links and theme facts it needs.

fn wire_media(b: &mut AppBuilder) {
    {
        let m = b.registry::<rf_media::bridges::MediaBridges>();
        m.current_post_id = Some(Arc::new(|ctx| rf_query::global_post(ctx).map(|p| p.id)));
        m.is_feed = Some(Arc::new(|ctx| rf_query::conditionals::is_feed(ctx, &json!(""))));
        m.is_embed = Some(Arc::new(rf_query::conditionals::is_embed));
        m.loop_state = Some(Arc::new(|ctx| {
            let q = rf_query::main_query(ctx);
            let is_main = q.is_main_query(ctx);
            let d = q.data();
            rf_media::bridges::LoopState {
                in_the_loop_main_query: d.in_the_loop && is_main,
                before_main_loop: d.before_loop && is_main,
            }
        }));
        // `content_width` stays unset: rf-media keeps `$content_width` (MediaState) itself.
        m.current_theme_supports = Some(Arc::new(rf_theme::supports::current_theme_supports));
        m.get_edit_post_link = Some(Arc::new(|ctx, id, context| {
            rf_rewrite::links::get_edit_post_link(ctx, rf_rewrite::links::PostArg::Id(id), context)
        }));
        m.get_edit_user_link = Some(Arc::new(rf_rewrite::links::get_edit_user_link));
        m.get_the_title = Some(Arc::new(|ctx, id| {
            let post = rf_models::posts::get_post(ctx, id).ok().flatten();
            rf_query::post_template::get_the_title(ctx, post.as_ref())
        }));
        m.is_singular = Some(Arc::new(|ctx| rf_query::conditionals::is_singular(ctx, &json!(""))));
        m.is_attachment = Some(Arc::new(|ctx| rf_query::conditionals::is_attachment(ctx, &json!(""))));
        m.url_to_postid = Some(Arc::new(url_to_postid));
        m.get_author_posts_url = Some(Arc::new(|ctx, id| rf_rewrite::links::get_author_posts_url(ctx, id as i64, "")));
        m.user_trailingslashit = Some(Arc::new(rf_rewrite::links::user_trailingslashit));
        m.is_404 = Some(Arc::new(rf_query::conditionals::is_404));
        m.get_the_excerpt = Some(Arc::new(|ctx, id| {
            let post = rf_models::posts::get_post(ctx, id).ok().flatten();
            rf_query::post_template::get_the_excerpt(ctx, post.as_ref())
        }));
        m.get_permalink = Some(Arc::new(get_permalink_id));
        m.get_language_attributes = Some(Arc::new(rf_login::util::get_language_attributes));
        m.wp_get_document_title = Some(Arc::new(rf_query::general_template::wp_get_document_title));
        m.body_class = Some(Arc::new(|ctx| rf_query::post_template::get_body_class(ctx, &json!(""))));
        m.post_class = Some(Arc::new(|ctx, classes, id| {
            let post = rf_models::posts::get_post(ctx, id).ok().flatten();
            rf_query::post_template::get_post_class(ctx, &json!(classes), post.as_ref())
        }));
    }
    {
        let a = b.registry::<rf_media::async_upload::AsyncUploadBridges>();
        a.admin_bootstrap = Some(Arc::new(rf_admin::bootstrap::admin_bootstrap));
    }
}

// ---------------------------------------------------------------------------------------
// REST API (rf-rest).

/// `WP_REST_Attachments_Controller` media operations over rf-media.
pub struct RestMedia;

/// The `title` / `caption` / `description` request params (`string` or `{ raw }`).
fn rest_text_param(params: &Map<String, Value>, key: &str) -> Option<String> {
    match params.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Object(m) => m.get("raw").filter(|v| truthy(v)).map(to_php_string),
        _ => None,
    }
}

impl rf_rest::bridges::MediaHandler for RestMedia {
    fn insert_attachment(
        &self,
        ctx: &Ctx,
        file: &rf_rest::bridges::MediaUpload,
        params: &Map<String, Value>,
    ) -> RfResult<Result<u64, rf_core::WpError>> {
        use rf_core::WpError;
        // Matches logic in media_handle_upload(): backdate to the parent post's date.
        let parent = params.get("post").map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
        let mut time = None;
        if parent > 0
            && let Some(p) = rf_models::posts::get_post(ctx, parent)?
            && p.post_type != "page"
            && rf_core::php::intval(p.post_date.get(..4).unwrap_or("0")) > 0
        {
            time = Some(p.post_date.clone());
        }
        let tmp = std::env::temp_dir().join(format!("rf-rest-upload-{}", rf_core::util::wp_unique_id(ctx, "")));
        if let Err(e) = std::fs::write(&tmp, &file.data) {
            return Ok(Err(WpError::with_data("rest_upload_unknown_error", e.to_string(), json!({"status": 500}))));
        }
        let mut upload = rf_media::upload::FileUpload {
            name: file.name.clone(),
            type_: file.content_type.clone(),
            tmp_name: tmp.to_string_lossy().into_owned(),
            error: json!(0),
            size: file.data.len() as i64,
            is_uploaded: true,
        };
        let res = rf_media::upload::wp_handle_upload(ctx, &mut upload, &rf_media::upload::UploadOverrides::no_form_test(), time.as_deref());
        let _ = std::fs::remove_file(&tmp);
        if let Some(e) = res.get("error") {
            return Ok(Err(WpError::with_data("rest_upload_unknown_error", to_php_string(e), json!({"status": 500}))));
        }
        let url = res.get("url").map(to_php_string).unwrap_or_default();
        let ty = res.get("type").map(to_php_string).unwrap_or_default();
        let path = res.get("file").map(to_php_string).unwrap_or_default();

        let mut title = rest_text_param(params, "title").unwrap_or_default();
        let mut caption = rest_text_param(params, "caption").unwrap_or_default();
        let mut alt = String::new();
        if let Some(meta) = rf_media::exif::wp_read_image_metadata(ctx, &path) {
            let g = |k: &str| meta.get(k).map(to_php_string).unwrap_or_default();
            let (t, c, a) = (g("title"), g("caption"), g("alt"));
            if title.is_empty()
                && !t.trim().is_empty()
                && !rf_core::php::is_numeric(&rf_formatting::sanitize::sanitize_title(ctx, &t, "", "save"))
            {
                title = t;
            }
            if caption.is_empty() && !c.trim().is_empty() {
                caption = c;
            }
            if !a.trim().is_empty() {
                alt = a;
            }
        }
        // prepare_item_for_database().
        let mut attachment = Map::new();
        attachment.insert("post_type".into(), json!("attachment"));
        if !title.is_empty() {
            attachment.insert("post_title".into(), json!(title));
        }
        if !caption.is_empty() {
            attachment.insert("post_excerpt".into(), json!(caption));
        }
        if let Some(d) = rest_text_param(params, "description") {
            attachment.insert("post_content".into(), json!(d));
        }
        if parent > 0 {
            attachment.insert("post_parent".into(), json!(parent));
        }
        for (param, field) in [("status", "post_status"), ("author", "post_author"), ("comment_status", "comment_status"), ("ping_status", "ping_status"), ("slug", "post_name")] {
            if let Some(v) = params.get(param) {
                attachment.insert(field.into(), v.clone());
            }
        }
        attachment.insert("post_mime_type".into(), json!(ty));
        attachment.insert("guid".into(), json!(url));
        if title.is_empty() {
            // The original filename without its extension, else the stored file's name.
            let from_name = match file.name.rfind('.') {
                Some(i) => file.name[..i].to_string(),
                None => String::new(),
            };
            let t = if !from_name.is_empty() && from_name != "0" {
                from_name
            } else {
                let base = rf_media::php::wp_basename(&path, "");
                match base.rfind('.') {
                    Some(i) if i + 1 < base.len() => base[..i].to_string(),
                    _ => base,
                }
            };
            attachment.insert("post_title".into(), json!(t));
        }
        let id = match rf_models::attachments::wp_insert_attachment(ctx, &Value::Object(attachment), Some(&path), 0, false)? {
            Ok(id) => id,
            Err(mut e) => {
                let status = if e.get_error_code() == "db_update_error" { 500 } else { 400 };
                e.add_data(json!({"status": status}), None);
                return Ok(Err(e));
            }
        };
        if !alt.trim().is_empty() {
            let alt = rf_formatting::sanitize::sanitize_text_field(ctx, &alt);
            rf_models::meta::update_post_meta(ctx, id, "_wp_attachment_image_alt", json!(alt), &Value::Null)?;
        }
        // create_item(): `generate_sub_sizes` / `convert_format` = false, then the metadata.
        let no_sub_sizes = params.get("generate_sub_sizes") == Some(&Value::Bool(false));
        let no_convert = params.get("convert_format") == Some(&Value::Bool(false));
        const ID: &str = "rf_rest_media_create_item";
        let tweaks: &[(&str, Value)] = &[
            ("intermediate_image_sizes_advanced", json!([])),
            ("fallback_intermediate_image_sizes", json!([])),
            ("wp_image_maybe_exif_rotate", json!(false)),
            ("big_image_size_threshold", json!(false)),
        ];
        if no_sub_sizes {
            for (tag, v) in tweaks {
                let v = v.clone();
                rf_core::hooks::add_filter(ctx, tag, ID, 100, move |_, _, _| v.clone());
            }
        }
        if no_convert {
            rf_core::hooks::add_filter(ctx, "image_editor_output_format", ID, 100, |_, _, _| json!([]));
        }
        let meta = rf_media::admin_image::wp_generate_attachment_metadata(ctx, id, &path);
        if no_sub_sizes {
            for (tag, _) in tweaks {
                rf_core::hooks::remove_filter(ctx, tag, ID, Some(100));
            }
        }
        if no_convert {
            rf_core::hooks::remove_filter(ctx, "image_editor_output_format", ID, Some(100));
        }
        rf_models::attachments::wp_update_attachment_metadata(ctx, id, Value::Object(meta?))?;
        Ok(Ok(id))
    }

    fn media_details(&self, ctx: &Ctx, attachment_id: u64) -> Value {
        let post = rf_models::posts::get_post(ctx, attachment_id).ok().flatten().unwrap_or_default();
        rf_rest::controllers::attachments::default_media_details(ctx, &post).unwrap_or_else(|e| {
            tracing::warn!("media_details({attachment_id}): {e}");
            json!({})
        })
    }

    fn edit_media_item(
        &self,
        ctx: &Ctx,
        _attachment_id: u64,
        _params: &Map<String, Value>,
    ) -> RfResult<Result<u64, rf_core::WpError>> {
        // The REST image editor (rotate / crop into a new attachment) is not ported yet.
        Ok(Err(rf_core::WpError::with_data(
            "rest_image_not_edited",
            rf_l10n::__(ctx, "Unable to edit this image.", "default"),
            json!({"status": 501}),
        )))
    }

    fn post_process_item(&self, ctx: &Ctx, attachment_id: u64, action: &str) -> RfResult<Result<(), rf_core::WpError>> {
        match action {
            "create-image-subsizes" => {
                // The result is ignored like WordPress does.
                if let Ok(Err(e)) = rf_media::admin_image::wp_update_image_subsizes(ctx, attachment_id) {
                    tracing::debug!("wp_update_image_subsizes({attachment_id}): {}", e.get_error_message());
                }
                Ok(Ok(()))
            }
            "finalize" => Ok(Err(rf_core::WpError::with_data(
                "rest_not_supported",
                "Not supported.",
                json!({"status": 501}),
            ))),
            _ => Ok(Ok(())),
        }
    }
}

fn wire_rest(b: &mut AppBuilder) {
    use rf_rest::bridges::{AvatarFor, QueriedObject};
    let r = b.registry::<rf_rest::bridges::RestBridges>();
    r.queried_object = Some(Arc::new(|ctx| {
        let q = rf_query::main_query(ctx);
        let f = q.flags();
        let id = q.get_queried_object_id(ctx).max(0) as u64;
        if f.is_singular {
            QueriedObject::Post(id)
        } else if f.is_category || f.is_tag || f.is_tax {
            QueriedObject::Term(id)
        } else if f.is_author {
            QueriedObject::Author(id)
        } else {
            QueriedObject::None
        }
    }));
    fn rest_avatar_url(ctx: &Ctx, who: &AvatarFor, size: i64) -> Option<String> {
        let subject = match who {
            AvatarFor::User(id) => rf_rewrite::avatar::AvatarSubject::Id(*id),
            AvatarFor::Email(e) => rf_rewrite::avatar::AvatarSubject::Email(e.clone()),
            AvatarFor::Comment(c) => rf_rewrite::avatar::AvatarSubject::Comment((**c).clone()),
        };
        rf_rewrite::avatar::get_avatar_url(ctx, &subject, &json!({"size": size}))
    }
    r.avatar_url = Some(Arc::new(|ctx, who, size| rest_avatar_url(ctx, who, size).unwrap_or_default()));
    r.avatar_url_opt = Some(Arc::new(rest_avatar_url));
    r.stylesheet = Some(Arc::new(rf_theme::dirs::get_stylesheet));
    r.custom_logo = Some(Arc::new(|ctx| rf_core::php::value_intval(&rf_theme::mods::get_theme_mod(ctx, "custom_logo", json!(0)))));
    r.site_icon_url = Some(Arc::new(|ctx, size| rf_media::embed_template::get_site_icon_url(ctx, size, "")));
    r.page_templates = Some(Arc::new(page_templates));
    r.posts_query = Some(Arc::new(|ctx, args| {
        let q = rf_query::WpQuery::new(ctx, args);
        let d = q.data();
        Ok(rf_rest::bridges::PostsQueryResult {
            posts: d.posts.clone(),
            found_posts: d.found_posts.max(0) as u64,
            max_num_pages: d.max_num_pages.max(0) as u64,
        })
    }));
    r.setup_postdata = Some(Arc::new(|ctx, post| {
        rf_query::set_global_post(ctx, post.cloned());
        if let Some(p) = post {
            rf_query::conditionals::setup_postdata(ctx, p);
        }
    }));
    r.media = Some(Arc::new(RestMedia));
    r.oembed_response_data = Some(Arc::new(|ctx, post, width| {
        rf_media::embed::get_oembed_response_data(ctx, post.id, width).unwrap_or(Value::Bool(false))
    }));
    r.post_embed_html = Some(Arc::new(|ctx, post, width, height| {
        rf_media::embed::get_post_embed_html(ctx, width, height, post.id).unwrap_or_default()
    }));
    r.url_to_postid = Some(Arc::new(url_to_postid));
    r.author_posts_url = Some(Arc::new(|ctx, id| rf_rewrite::links::get_author_posts_url(ctx, id as i64, "")));
    r.term_link = Some(Arc::new(rf_rewrite::links::term_link_raw));
    r.preview_post_link = Some(Arc::new(|ctx, post, args| {
        let owned: Vec<(String, String)> = args.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect();
        let pairs: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        rf_rewrite::links::preview_post_link_raw(ctx, post, &pairs, "")
    }));
}

// ---------------------------------------------------------------------------------------
// Login screens, comment posting, trackbacks, cron spawning (rf-login).

fn wire_login(b: &mut AppBuilder) {
    let l = b.registry::<rf_login::bridges::LoginBridges>();
    l.is_embed = Some(Arc::new(rf_query::conditionals::is_embed));
    l.is_search = Some(Arc::new(rf_query::conditionals::is_search));
    l.using_permalinks = Some(Arc::new(|ctx| rf_rewrite::state::with_wp_rewrite(ctx, |r| r.using_permalinks())));
    l.comments_pagination_base = Some(Arc::new(|ctx| rf_rewrite::state::with_wp_rewrite(ctx, |r| r.comments_pagination_base.clone())));
    l.get_the_title = Some(Arc::new(|ctx, id| {
        let post = rf_models::posts::get_post(ctx, id).ok().flatten();
        rf_query::post_template::get_the_title(ctx, post.as_ref())
    }));
    l.wp_customize_url = Some(Arc::new(|ctx| rf_theme::mods::wp_customize_url(ctx, "")));
    l.main_query_post_id = Some(Arc::new(|ctx| {
        let q = rf_query::main_query(ctx);
        let d = q.data();
        d.post.as_ref().map(|p| p.id)
    }));
    l.http_post = Some(Arc::new(|ctx, url, timeout, sslverify| {
        let args = rf_core::http_api::HttpArgs {
            method: "POST".into(),
            timeout: Some(timeout),
            blocking: false,
            sslverify,
            ..Default::default()
        };
        rf_core::http_api::wp_remote_post(ctx, url, args).is_ok()
    }));
    l.comment_link = Some(Arc::new(comment_link));
}

/// `get_comment_link( $comment_id )` (rf-models' comment-template.php port).
pub fn comment_link(ctx: &Ctx, id: u64) -> String {
    match rf_models::comments::get_comment(ctx, id) {
        Ok(Some(c)) => rf_models::comments::template::get_comment_link(ctx, &c, &json!({})).unwrap_or_default(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------------------
// Admin screens (rf-admin).

fn admin_avatar_subject(who: &rf_admin::avatar::AvatarFor) -> rf_rewrite::avatar::AvatarSubject {
    use rf_admin::avatar::AvatarFor;
    match who {
        AvatarFor::User(id) => rf_rewrite::avatar::AvatarSubject::Id(*id),
        AvatarFor::Email(e) => rf_rewrite::avatar::AvatarSubject::Email(e.clone()),
        AvatarFor::Comment(c) => rf_rewrite::avatar::AvatarSubject::Comment((**c).clone()),
    }
}

fn wire_admin(b: &mut AppBuilder) {
    let a = b.registry::<rf_admin::slots::AdminSlots>();
    a.loading_optimization_attributes = Some(Arc::new(rf_media::img::wp_get_loading_optimization_attributes));
    a.queried_object = Some(Arc::new(|ctx| match rf_query::the_main_query(ctx).get_queried_object(ctx) {
        Some(rf_query::QueriedObject::Post(p)) => json!({"kind": "post", "id": p.id}),
        Some(rf_query::QueriedObject::Term(t)) => json!({"kind": "term", "id": t.term_id, "taxonomy": t.taxonomy}),
        Some(rf_query::QueriedObject::User(u)) => json!({"kind": "user", "id": u.id}),
        Some(rf_query::QueriedObject::PostType(n)) => json!({"kind": "post_type", "name": n}),
        None => Value::Null,
    }));
    a.current_template_id = Some(Arc::new(|ctx| rf_theme::template_loader::current_template(ctx).id.unwrap_or_default()));
    a.shortlink = Some(Arc::new(|ctx| rf_rewrite::links::wp_get_shortlink(ctx, 0, "query", true)));
    a.term_link = Some(Arc::new(|ctx, id, tax| {
        rf_rewrite::links::get_term_link(ctx, rf_rewrite::links::TermArg::Id(id), tax).unwrap_or_default()
    }));
    a.author_posts_url = Some(Arc::new(|ctx, id| rf_rewrite::links::get_author_posts_url(ctx, id as i64, "")));
    a.post_type_archive_link = Some(Arc::new(|ctx, pt| rf_rewrite::links::get_post_type_archive_link(ctx, pt).unwrap_or_default()));
    a.preview_post_link = Some(Arc::new(|ctx, id| {
        rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Id(id), &[], "").unwrap_or_default()
    }));
    a.flush_rewrite_rules = Some(Arc::new(rf_rewrite::api::flush_rewrite_rules));
    a.comment_link = Some(Arc::new(comment_link));
    a.customize_url = Some(Arc::new(|ctx| rf_theme::mods::wp_customize_url(ctx, "")));
    a.theme_name = Some(Arc::new(|ctx| to_php_string(&rf_theme::wp_get_theme(ctx, "", "").display(ctx, "Name", true, true))));
    a.enqueue_media = Some(Arc::new(|ctx, post| {
        if let Err(e) = rf_media::js::wp_enqueue_media(ctx, post) {
            tracing::warn!("wp_enqueue_media: {e}");
        }
    }));
    a.profile_email_override = Some(Arc::new(|ctx| ctx.st::<rf_login::user::ProfileEmailState>().borrow().email_override.clone()));
    a.avatar_data = Some(Arc::new(|ctx, who, args| rf_rewrite::avatar::get_avatar_data(ctx, &admin_avatar_subject(who), args)));
    a.avatar = Some(Arc::new(|ctx, who, size, default, alt, args| {
        rf_rewrite::avatar::get_avatar(ctx, &admin_avatar_subject(who), size, default, alt, args)
    }));
    // One implementation of the dropdown template tags for the front end and the admin.
    a.dropdown_categories = Some(Arc::new(rf_query::category_template::wp_dropdown_categories));
    a.dropdown_pages = Some(Arc::new(rf_query::post_template::wp_dropdown_pages));
    // admin-ajax.php `get-tagcloud` needs rf-query's wp_generate_tag_cloud().
    rf_admin::ajax::ajax_handlers_mut(b)
        .handlers
        .entry("get-tagcloud".into())
        .or_insert_with(|| Arc::new(wp_ajax_get_tagcloud));
    // `query-attachments` (rf-query WP_Query + rf-media wp_prepare_attachment_for_js()) and
    // `oembed-cache` (rf-media WP_Embed).
    let handlers = &mut rf_admin::ajax::ajax_handlers_mut(b).handlers;
    handlers.entry("query-attachments".into()).or_insert_with(|| Arc::new(wp_ajax_query_attachments));
    handlers.entry("oembed-cache".into()).or_insert_with(|| Arc::new(wp_ajax_oembed_cache));
}

// ---------------------------------------------------------------------------------------
// XML-RPC (rf-xmlrpc).

fn wire_xmlrpc(b: &mut AppBuilder) {
    let x = b.registry::<rf_xmlrpc::bridges::XmlrpcBridges>();
    x.url_to_postid = Some(Arc::new(url_to_postid));
    x.get_comment_link = Some(Arc::new(|ctx, c| {
        rf_models::comments::template::get_comment_link(ctx, c, &json!({})).unwrap_or_default()
    }));
    x.get_the_title = Some(Arc::new(|ctx, id| {
        let post = rf_models::posts::get_post(ctx, id).ok().flatten();
        rf_query::post_template::get_the_title(ctx, post.as_ref())
    }));
    x.get_term_link = Some(Arc::new(get_term_link));
    x.get_term_feed_link = Some(Arc::new(|ctx, term, feed| {
        rf_rewrite::links::get_term_feed_link(ctx, rf_rewrite::links::TermArg::Term(term), &term.taxonomy, feed).unwrap_or_default()
    }));
    x.get_feed_link = Some(Arc::new(rf_rewrite::links::get_feed_link));
    // get_page_templates(): array_flip( wp_get_theme()->get_page_templates( null, 'page' ) ).
    x.get_page_templates = Some(Arc::new(|ctx| page_templates(ctx, None, "page").into_iter().map(|(file, name)| (name, file)).collect()));
    x.get_theme_support = Some(Arc::new(rf_theme::supports::get_theme_support));
    x.wp_upload_bits = Some(Arc::new(|ctx, name, bits| {
        let v = rf_media::upload::wp_upload_bits(ctx, name, bits, None);
        let s = |k: &str| v.get(k).map(to_php_string).unwrap_or_default();
        rf_xmlrpc::compat::UploadResult {
            file: s("file"),
            url: s("url"),
            r#type: s("type"),
            error: v.get("error").filter(|e| truthy(e)).map(to_php_string),
        }
    }));
    x.wp_generate_attachment_metadata = Some(Arc::new(|ctx, id, file| {
        match rf_media::admin_image::wp_generate_attachment_metadata(ctx, id, file) {
            Ok(m) => Value::Object(m),
            Err(e) => {
                tracing::warn!("wp_generate_attachment_metadata({id}): {e}");
                json!({})
            }
        }
    }));
}

// ---------------------------------------------------------------------------------------
// Invented `rf_*` hooks of wave-1 crates answered by wave-2 crates.

fn wire_rf_hooks(b: &mut AppBuilder) {
    // check_comment(): url_to_postid() of a pingback's source (rf-models).
    b.hooks.add_filter("rf_url_to_postid", "rustfolio", 10, |ctx, _, args| {
        let url = args.first().map(to_php_string).unwrap_or_default();
        json!(url_to_postid(ctx, &url))
    });
    // get_comment_pages_count() / get_page_of_comment(): get_query_var( 'comments_per_page' ).
    b.hooks.add_filter("rf_comments_per_page_query_var", "rustfolio", 10, |ctx, _, _| {
        rf_query::conditionals::get_query_var(ctx, "comments_per_page", json!(""))
    });
}

// ---------------------------------------------------------------------------------------
// Wave-1 slots that only wave-2 crates (or sibling wave-1 crates) can answer.

fn wire_wave1_leftovers(b: &mut AppBuilder) {
    // comment-template.php (rf-models): esc_url / wp_is_internal_link / wp_trim_words
    // (rf-formatting), the main query's comment state (rf-query) and the comment pagination
    // permastruct (rf-rewrite). Without these get_comment_link() always built plain
    // `cpage=N` links and get_comment_pages_count() ignored the main query.
    {
        let c = b.registry::<rf_models::comments::template::CommentTemplateBridges>();
        c.esc_url = Some(Arc::new(rf_formatting::escape::esc_url_protocols));
        c.wp_is_internal_link = Some(Arc::new(rf_formatting::url::wp_is_internal_link));
        c.wp_trim_words = Some(Arc::new(|ctx, text, n, more| rf_formatting::text::wp_trim_words(ctx, text, n, Some(more))));
        c.get_query_var = Some(Arc::new(|ctx, var| rf_query::conditionals::get_query_var(ctx, var, json!(""))));
        c.max_num_comment_pages = Some(Arc::new(|ctx| rf_query::main_query(ctx).data().max_num_comment_pages));
        c.query_comments = Some(Arc::new(|ctx| rf_query::main_query(ctx).data().comments.clone()));
        c.using_permalinks = Some(Arc::new(|ctx| rf_rewrite::state::with_wp_rewrite(ctx, |r| r.using_permalinks())));
        c.comments_pagination_base =
            Some(Arc::new(|ctx| rf_rewrite::state::with_wp_rewrite(ctx, |r| r.comments_pagination_base.clone())));
        c.user_trailingslashit = Some(Arc::new(rf_rewrite::links::user_trailingslashit));
        // `$in_comment_loop` is set by wp_list_comments() (comment-template.php, wave 3);
        // until then nothing is ever inside the comment loop (the fallback: false).
    }
    // get_bloginfo( 'stylesheet_url' | 'stylesheet_directory' | 'template_url' ...) through
    // rf-theme (theme root registrations, `theme_root_uri` filters of the active theme).
    {
        let bp = b.registry::<rf_core::bloginfo::BloginfoProviders>();
        bp.get_stylesheet_uri = Some(Arc::new(rf_theme::dirs::get_stylesheet_uri));
        bp.get_stylesheet_directory_uri = Some(Arc::new(rf_theme::dirs::get_stylesheet_directory_uri));
        bp.get_template_directory_uri = Some(Arc::new(rf_theme::dirs::get_template_directory_uri));
    }
    // WP_Block::replace_html() over the real HTML API (rf-html) instead of rf-blocks'
    // minimal tag scanner.
    b.registry::<rf_blocks::BlockHookPoints>().bindings_replace_html = Some(Arc::new(bindings_replace_html));
    // retrieve_password() / wp_new_user_notification() emails in the user's locale (rf-auth).
    {
        let l = b.registry::<rf_auth::reset::LocaleSwitcher>();
        l.switch_to_user_locale = Some(Arc::new(rf_l10n::switch_to_user_locale));
        l.restore_previous_locale = Some(Arc::new(|ctx| {
            rf_l10n::restore_previous_locale(ctx);
        }));
    }
}

/// `WP_Block::replace_html( $block_content, $attribute_name, $source_value,
/// $inner_block_offsets )` (class-wp-block.php) for the bound attribute's `schema`, with
/// `get_block_bindings_processor()`'s `replace_rich_text()`.
pub fn bindings_replace_html(ctx: &Ctx, block_content: &str, schema: &Value, source_value: &Value, inner_block_offsets: &[usize]) -> String {
    use rf_html::{HtmlProcessor, TagProcessor, TagQuery};
    let by_name = |name: &str| TagQuery { tag_name: Some(name.to_string()), ..Default::default() };
    let selector = schema.get("selector").map(to_php_string).unwrap_or_default();
    match schema.get("source").and_then(Value::as_str).unwrap_or("") {
        "html" | "rich-text" => {
            let Some(mut reader) = HtmlProcessor::create_fragment(block_content) else {
                return block_content.to_string();
            };
            reader.next_tag(());
            reader.set_bookmark("iterate-selectors");
            for sel in selector.split(',') {
                let current = reader.get_tag().unwrap_or_default();
                if current.eq_ignore_ascii_case(sel) || reader.next_tag(by_name(sel)) {
                    reader.release_bookmark("iterate-selectors");
                    let rich_text = rf_formatting::kses::wp_kses_post(ctx, &to_php_string(source_value));
                    return replace_rich_text(&mut reader, block_content, &rich_text, inner_block_offsets)
                        .unwrap_or_else(|| reader.get_updated_html());
                }
                reader.seek("iterate-selectors");
            }
            reader.release_bookmark("iterate-selectors");
            block_content.to_string()
        }
        "attribute" => {
            let mut amended = TagProcessor::new(block_content);
            if !amended.next_tag(by_name(&selector)) {
                return block_content.to_string();
            }
            let attribute = schema.get("attribute").map(to_php_string).unwrap_or_default();
            match source_value {
                Value::Bool(v) => amended.set_attribute_ctx(ctx, &attribute, *v),
                v => amended.set_attribute_ctx(ctx, &attribute, to_php_string(v)),
            };
            amended.get_updated_html()
        }
        _ => block_content.to_string(),
    }
}

/// `replace_rich_text( $rich_text, $inner_block_offsets )` of the block-bindings HTML
/// Processor: replaces the content between the current tag opener and its matching closer
/// (up to the first inner block's output). `None` = PHP `false` (nothing replaced).
fn replace_rich_text(reader: &mut rf_html::HtmlProcessor, html: &str, rich_text: &str, inner_block_offsets: &[usize]) -> Option<String> {
    if reader.is_tag_closer() || reader.expects_closer(None) != Some(true) {
        return None;
    }
    let depth = reader.get_current_depth();
    let tag_name = reader.get_tag();
    reader.set_bookmark("_wp_block_bindings");
    let opener = reader.get_bookmark_span("_wp_block_bindings")?;
    let start = opener.start + opener.length;
    while reader.next_token() && reader.get_current_depth() >= depth {}
    if !reader.is_tag_closer() || tag_name != reader.get_tag() {
        return None;
    }
    reader.set_bookmark("_wp_block_bindings");
    let closer = reader.get_bookmark_span("_wp_block_bindings")?;
    let mut end = closer.start;
    if let Some(o) = inner_block_offsets.iter().find(|o| **o >= start && **o < end) {
        end = *o;
    }
    let (Some(before), Some(after)) = (html.get(..start), html.get(end..)) else { return None };
    Some(format!("{before}{rich_text}{after}"))
}

/// `wp_ajax_get_tagcloud()` (ajax-actions.php): the 45 most used terms of `tax` as a
/// `wp_generate_tag_cloud()` list with `#` links (the "Choose from the most used tags" box).
pub fn wp_ajax_get_tagcloud(ctx: &Ctx) -> RfResult<()> {
    use rf_auth::die::{DieArgs, wp_die};
    let die = |v: rf_auth::die::DieMessage| Err(wp_die(ctx, v, "", DieArgs::default()));
    if ctx.req.post.get("tax").is_none() {
        return die(0i64.into());
    }
    let taxonomy = rf_formatting::sanitize::sanitize_key(ctx, ctx.req.form("tax").unwrap_or(""));
    let Some(tax_obj) = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy) else { return die(0i64.into()) };
    let cap = tax_obj.cap.get("assign_terms").cloned().unwrap_or_default();
    if !rf_models::capabilities::current_user_can(ctx, &cap, &[]) {
        return die((-1i64).into());
    }
    let args = json!({"taxonomy": taxonomy, "number": 45, "orderby": "count", "order": "DESC"});
    let tags = match rf_models::terms::query::get_terms(ctx, &args)? {
        Ok(rf_models::terms::query::TermsResult::Terms(t)) => t,
        Ok(_) => Vec::new(),
        Err(e) => return die(e.get_error_message().into()),
    };
    if tags.is_empty() {
        return die(tax_obj.labels.get("not_found").cloned().unwrap_or_default().into());
    }
    let items: Vec<rf_query::category_template::TagCloudItem> =
        tags.into_iter().map(|term| rf_query::category_template::TagCloudItem { term, link: "#".into() }).collect();
    let out = rf_query::category_template::wp_generate_tag_cloud(ctx, &items, &json!({"filter": 0, "format": "list"}));
    let out = to_php_string(&out);
    if out.is_empty() {
        return die(0i64.into());
    }
    ctx.echo(&out);
    die("".into())
}

/// `wp_ajax_query_attachments()` (ajax-actions.php): the media modal's attachment query.
pub fn wp_ajax_query_attachments(ctx: &Ctx) -> RfResult<()> {
    if !rf_models::capabilities::current_user_can(ctx, "upload_files", &[]) {
        return Err(rf_admin::ajax::wp_send_json_error(ctx, None, None));
    }
    // `(array) $_REQUEST['query']`.
    let raw = match ctx.req.param_value("query") {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Some(Value::Null) | None => Map::new(),
        Some(v) => Map::from_iter([("0".to_string(), v.clone())]),
    };
    let mut keys: Vec<String> = [
        "s", "order", "orderby", "posts_per_page", "paged", "post_mime_type", "post_parent", "author", "post__in",
        "post__not_in", "year", "monthnum",
    ]
    .iter()
    .map(|k| k.to_string())
    .collect();
    for t in rf_admin::menu::get_taxonomies_for_attachments(ctx) {
        if truthy(&t.query_var) {
            let qv = to_php_string(&t.query_var);
            if raw.get(&qv).is_some_and(|v| !v.is_null()) {
                keys.push(qv);
            }
        }
    }
    let mut query: Map<String, Value> = raw.iter().filter(|(k, _)| keys.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    query.insert("post_type".into(), json!("attachment"));
    let media_trash = ctx.constant("MEDIA_TRASH").is_some_and(|v| truthy(&v));
    let mut status = if media_trash && raw.get("post_status").and_then(Value::as_str) == Some("trash") {
        "trash".to_string()
    } else {
        "inherit".to_string()
    };
    let read_private = rf_models::post_types::get_post_type_object(ctx, "attachment")
        .and_then(|pt| pt.cap.get("read_private_posts").cloned())
        .unwrap_or_default();
    if rf_models::capabilities::current_user_can(ctx, &read_private, &[]) {
        status.push_str(",private");
    }
    query.insert("post_status".into(), json!(status));
    if query.get("s").is_some_and(|v| !v.is_null()) {
        rf_core::hooks::add_filter(ctx, "wp_allow_query_attachment_by_filename", "__return_true", 10, |_, _, _| json!(true));
    }
    let query = rf_core::hooks::apply_filters(ctx, "ajax_query_attachments_args", Value::Object(query), &[]);
    let q = rf_query::query::WpQuery::new(ctx, &query);
    let (posts, mut total) = {
        let d = q.data();
        (d.posts.clone(), d.found_posts)
    };
    let mut out = Map::new();
    let mut list = true;
    for (i, p) in posts.iter().enumerate() {
        match rf_media::js::wp_prepare_attachment_for_js(ctx, p.id)? {
            Some(v) => {
                out.insert(i.to_string(), v);
            }
            None => list = false,
        }
    }
    let posts_json = if list { Value::Array(out.into_iter().map(|(_, v)| v).collect()) } else { Value::Object(out) };
    if total < 1 {
        // Out-of-bounds: run the query again without `paged` for the total count.
        let mut count_args = match &query {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        count_args.remove("paged");
        let cq = rf_query::query::WpQuery::empty();
        let _ = cq.query(ctx, &Value::Object(count_args))?;
        total = cq.data().found_posts;
    }
    let per_page = rf_core::php::value_intval(&q.get("posts_per_page", json!("")));
    let max_pages = if per_page != 0 { (total as f64 / per_page as f64).ceil() as i64 } else { 0 };
    ctx.header("X-WP-Total", &total.to_string());
    ctx.header("X-WP-TotalPages", &max_pages.to_string());
    Err(rf_admin::ajax::wp_send_json_success(ctx, Some(posts_json), None))
}

/// `wp_ajax_oembed_cache()`: `$wp_embed->cache_oembed( $_GET['post'] ); wp_die( 0 );`.
pub fn wp_ajax_oembed_cache(ctx: &Ctx) -> RfResult<()> {
    use rf_auth::die::{DieArgs, wp_die};
    // `get_post( $_GET['post'] )`: missing/null falls back to the (absent) global post.
    let id = ctx.req.get.get("post").map(rf_core::php::value_intval).unwrap_or(0);
    if id > 0 {
        rf_media::embed::cache_oembed(ctx, id as u64);
    }
    Err(wp_die(ctx, 0i64, "", DieArgs::default()))
}
