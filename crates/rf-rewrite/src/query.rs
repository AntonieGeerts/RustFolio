//! Pluggable slots connecting this crate to its wave-2 siblings.
//!
//! The link-template, canonical and `WP` code needs the main query (`$wp_query`: the
//! conditional tags, `get_query_var()`, the queried object, `max_num_pages` ...) and the
//! global `$post`. Those belong to rf-query, which this crate may not depend on, so they
//! are reached through:
//!
//! * the [`QueryView`] trait (implemented by rf-query's `WP_Query`, and by the simple
//!   [`SimpleQuery`] struct used in tests and as a fallback);
//! * the [`RewriteBridges`] boot registry, whose closures return the current main query
//!   and global post (and other sibling-owned helpers);
//! * per-request overrides: [`set_main_query`] / [`set_current_post`] (e.g. the front
//!   controller or a test can install a query view for the current request).
//!
//! Lookup order: per-request override → bridge → fallback (an empty `SimpleQuery`; the
//! global post falls back to the main query's `post`).

use rf_core::{Ctx, Map, Value};
use rf_models::{Comment, Post, Term, User};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// `$wp_query->get_queried_object()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum QueriedObject {
    #[default]
    None,
    Post(Post),
    Term(Term),
    User(User),
    /// A post type archive (`WP_Post_Type` name).
    PostType(String),
}

/// The read (and the few write) operations the rewrite/link/canonical code performs on the
/// main `WP_Query`. Every method mirrors the PHP function or property of the same name.
pub trait QueryView {
    fn is_404(&self) -> bool;
    fn is_admin(&self) -> bool {
        false
    }
    fn is_singular(&self) -> bool;
    fn is_single(&self) -> bool;
    fn is_page(&self) -> bool;
    fn is_attachment(&self) -> bool;
    fn is_home(&self) -> bool;
    fn is_front_page(&self) -> bool;
    /// `$wp_query->is_posts_page`.
    fn is_posts_page(&self) -> bool;
    fn is_archive(&self) -> bool;
    fn is_category(&self) -> bool;
    fn is_tag(&self) -> bool;
    fn is_tax(&self) -> bool;
    fn is_author(&self) -> bool;
    fn is_date(&self) -> bool;
    fn is_year(&self) -> bool;
    fn is_month(&self) -> bool;
    fn is_day(&self) -> bool;
    fn is_search(&self) -> bool;
    fn is_feed(&self) -> bool;
    fn is_comment_feed(&self) -> bool;
    fn is_paged(&self) -> bool;
    fn is_trackback(&self) -> bool;
    fn is_preview(&self) -> bool;
    fn is_robots(&self) -> bool;
    fn is_favicon(&self) -> bool;
    fn is_sitemap(&self) -> bool;
    fn is_embed(&self) -> bool;
    fn is_post_type_archive(&self) -> bool;
    /// `get_query_var( $var )` (`""` when unset, like the default `$default_value`).
    fn get(&self, var: &str) -> Value;
    /// `$wp_query->query` (the original query args).
    fn query(&self) -> Map<String, Value>;
    fn queried_object(&self) -> QueriedObject;
    fn queried_object_id(&self) -> u64;
    /// `$wp_query->post`.
    fn post(&self) -> Option<Post>;
    /// `$wp_query->post_count`.
    fn post_count(&self) -> u64;
    /// `$wp_query->max_num_pages`.
    fn max_num_pages(&self) -> u64;
    /// `$wp_query->max_num_comment_pages`.
    fn max_num_comment_pages(&self) -> u64;
    /// `$wp_query->comments` (for `get_comment_pages_count()`).
    fn comments(&self) -> Vec<Comment>;
    /// Number of terms in `$wp_query->tax_query->queried_terms` (summed over taxonomies).
    fn queried_terms_count(&self) -> usize;
    /// `$wp_query->set_404()`.
    fn set_404(&self);
    /// `$wp_query->is_preview = $v`.
    fn set_preview(&self, v: bool);
}

/// A plain-data [`QueryView`]: every flag and value is a field. Used by tests, by the
/// fallback when no main query is plugged in, and handy for callers that already know the
/// query state.
#[derive(Debug, Clone, Default)]
pub struct SimpleQuery {
    pub is_404: Cell<bool>,
    pub is_admin: bool,
    pub is_singular: bool,
    pub is_single: bool,
    pub is_page: bool,
    pub is_attachment: bool,
    pub is_home: bool,
    pub is_front_page: bool,
    pub is_posts_page: bool,
    pub is_archive: bool,
    pub is_category: bool,
    pub is_tag: bool,
    pub is_tax: bool,
    pub is_author: bool,
    pub is_date: bool,
    pub is_year: bool,
    pub is_month: bool,
    pub is_day: bool,
    pub is_search: bool,
    pub is_feed: bool,
    pub is_comment_feed: bool,
    pub is_paged: bool,
    pub is_trackback: bool,
    pub is_preview: Cell<bool>,
    pub is_robots: bool,
    pub is_favicon: bool,
    pub is_sitemap: bool,
    pub is_embed: bool,
    pub is_post_type_archive: bool,
    /// `$wp_query->query_vars`.
    pub query_vars: Map<String, Value>,
    /// `$wp_query->query`.
    pub query: Map<String, Value>,
    pub queried_object: QueriedObject,
    pub queried_object_id: u64,
    pub post: Option<Post>,
    pub post_count: u64,
    pub max_num_pages: u64,
    pub max_num_comment_pages: u64,
    pub comments: Vec<Comment>,
    pub queried_terms_count: usize,
}

impl QueryView for SimpleQuery {
    fn is_404(&self) -> bool {
        self.is_404.get()
    }
    fn is_admin(&self) -> bool {
        self.is_admin
    }
    fn is_singular(&self) -> bool {
        self.is_singular
    }
    fn is_single(&self) -> bool {
        self.is_single
    }
    fn is_page(&self) -> bool {
        self.is_page
    }
    fn is_attachment(&self) -> bool {
        self.is_attachment
    }
    fn is_home(&self) -> bool {
        self.is_home
    }
    fn is_front_page(&self) -> bool {
        self.is_front_page
    }
    fn is_posts_page(&self) -> bool {
        self.is_posts_page
    }
    fn is_archive(&self) -> bool {
        self.is_archive
    }
    fn is_category(&self) -> bool {
        self.is_category
    }
    fn is_tag(&self) -> bool {
        self.is_tag
    }
    fn is_tax(&self) -> bool {
        self.is_tax
    }
    fn is_author(&self) -> bool {
        self.is_author
    }
    fn is_date(&self) -> bool {
        self.is_date
    }
    fn is_year(&self) -> bool {
        self.is_year
    }
    fn is_month(&self) -> bool {
        self.is_month
    }
    fn is_day(&self) -> bool {
        self.is_day
    }
    fn is_search(&self) -> bool {
        self.is_search
    }
    fn is_feed(&self) -> bool {
        self.is_feed
    }
    fn is_comment_feed(&self) -> bool {
        self.is_comment_feed
    }
    fn is_paged(&self) -> bool {
        self.is_paged
    }
    fn is_trackback(&self) -> bool {
        self.is_trackback
    }
    fn is_preview(&self) -> bool {
        self.is_preview.get()
    }
    fn is_robots(&self) -> bool {
        self.is_robots
    }
    fn is_favicon(&self) -> bool {
        self.is_favicon
    }
    fn is_sitemap(&self) -> bool {
        self.is_sitemap
    }
    fn is_embed(&self) -> bool {
        self.is_embed
    }
    fn is_post_type_archive(&self) -> bool {
        self.is_post_type_archive
    }
    fn get(&self, var: &str) -> Value {
        self.query_vars.get(var).cloned().unwrap_or(Value::String(String::new()))
    }
    fn query(&self) -> Map<String, Value> {
        self.query.clone()
    }
    fn queried_object(&self) -> QueriedObject {
        self.queried_object.clone()
    }
    fn queried_object_id(&self) -> u64 {
        self.queried_object_id
    }
    fn post(&self) -> Option<Post> {
        self.post.clone()
    }
    fn post_count(&self) -> u64 {
        self.post_count
    }
    fn max_num_pages(&self) -> u64 {
        self.max_num_pages
    }
    fn max_num_comment_pages(&self) -> u64 {
        self.max_num_comment_pages
    }
    fn comments(&self) -> Vec<Comment> {
        self.comments.clone()
    }
    fn queried_terms_count(&self) -> usize {
        self.queried_terms_count
    }
    fn set_404(&self) {
        self.is_404.set(true);
    }
    fn set_preview(&self, v: bool) {
        self.is_preview.set(v);
    }
}

/// Returns the current main query (`$wp_query`) for a request.
pub type MainQueryFn = Arc<dyn Fn(&Ctx) -> Option<Rc<dyn QueryView>> + Send + Sync>;
/// Returns the global `$post`.
pub type CurrentPostFn = Arc<dyn Fn(&Ctx) -> Option<Post> + Send + Sync>;
/// Returns the global `$comment`.
pub type CurrentCommentFn = Arc<dyn Fn(&Ctx) -> Option<Comment> + Send + Sync>;
/// `url_to_postid()`'s `new WP_Query( $query )`: query vars → the post ID when the query
/// found posts and is singular.
pub type SingularQueryFn = Arc<dyn Fn(&Ctx, &Map<String, Value>) -> Option<u64> + Send + Sync>;
/// `wp_get_loading_optimization_attributes( $tag_name, $attr, $context )`.
pub type LoadingAttrsFn = Arc<dyn Fn(&Ctx, &str, &Value, &str) -> Map<String, Value> + Send + Sync>;
/// `get_the_title( $post )` (post-template.php, rf-query).
pub type TitleFn = Arc<dyn Fn(&Ctx, &Post) -> String + Send + Sync>;

/// Boot registry of sibling-provided helpers (all optional, see module docs).
#[derive(Default, Clone)]
pub struct RewriteBridges {
    /// rf-query: the main `WP_Query`.
    pub main_query: Option<MainQueryFn>,
    /// rf-query: the global `$post` (the Loop's current post).
    pub current_post: Option<CurrentPostFn>,
    /// rf-query / comment-template: the global `$comment`.
    pub current_comment: Option<CurrentCommentFn>,
    /// rf-query: a real `WP_Query` for `url_to_postid()`. Fallback: [`crate::singular`].
    pub singular_query: Option<SingularQueryFn>,
    /// rf-media: `wp_get_loading_optimization_attributes()`. Fallback: `decoding=async`
    /// plus `loading=lazy` (what WordPress returns for avatars outside the main content).
    pub loading_optimization_attributes: Option<LoadingAttrsFn>,
    /// rf-query: `get_the_title()`. Fallback: a local port (protected/private prefixes and
    /// the `the_title` filter).
    pub get_the_title: Option<TitleFn>,
}

fn bridges(ctx: &Ctx) -> Option<&RewriteBridges> {
    ctx.reg::<RewriteBridges>()
}

#[derive(Default)]
struct QueryOverride {
    main: Option<Rc<dyn QueryView>>,
    post: Option<Option<Post>>,
    comment: Option<Option<Comment>>,
}

/// Install the main query for the current request (overrides the bridge).
pub fn set_main_query(ctx: &Ctx, q: Rc<dyn QueryView>) {
    ctx.st::<QueryOverride>().borrow_mut().main = Some(q);
}

/// Set the global `$post` for the current request (overrides the bridge). `None` = unset.
pub fn set_current_post(ctx: &Ctx, post: Option<Post>) {
    ctx.st::<QueryOverride>().borrow_mut().post = Some(post);
}

/// Set the global `$comment` for the current request (overrides the bridge).
pub fn set_current_comment(ctx: &Ctx, comment: Option<Comment>) {
    ctx.st::<QueryOverride>().borrow_mut().comment = Some(comment);
}

/// The main query (`$wp_query`): request override → [`RewriteBridges::main_query`] → an
/// empty [`SimpleQuery`].
pub fn main_query(ctx: &Ctx) -> Rc<dyn QueryView> {
    if let Some(q) = ctx.st::<QueryOverride>().borrow().main.clone() {
        return q;
    }
    if let Some(f) = bridges(ctx).and_then(|b| b.main_query.clone())
        && let Some(q) = f(ctx) {
            return q;
        }
    let fallback = ctx.st::<FallbackQuery>();
    let q = fallback.borrow().0.clone();
    match q {
        Some(q) => q,
        None => {
            let q: Rc<dyn QueryView> = Rc::new(SimpleQuery::default());
            fallback.borrow_mut().0 = Some(q.clone());
            q
        }
    }
}

#[derive(Default)]
struct FallbackQuery(Option<Rc<dyn QueryView>>);

/// The global `$post` (`get_post()` with no argument).
pub fn current_post(ctx: &Ctx) -> Option<Post> {
    if let Some(p) = ctx.st::<QueryOverride>().borrow().post.clone() {
        return p;
    }
    if let Some(f) = bridges(ctx).and_then(|b| b.current_post.clone()) {
        return f(ctx);
    }
    main_query(ctx).post()
}

/// The global `$comment` (`get_comment()` with no argument).
pub fn current_comment(ctx: &Ctx) -> Option<Comment> {
    if let Some(c) = ctx.st::<QueryOverride>().borrow().comment.clone() {
        return c;
    }
    bridges(ctx).and_then(|b| b.current_comment.clone()).and_then(|f| f(ctx))
}

/// `get_query_var( $var )` on the main query.
pub fn get_query_var(ctx: &Ctx, var: &str) -> Value {
    main_query(ctx).get(var)
}

/// `get_query_var( $var )` as a string.
pub fn get_query_var_str(ctx: &Ctx, var: &str) -> String {
    rf_core::php::to_php_string(&get_query_var(ctx, var))
}

/// `(int) get_query_var( $var )`.
pub fn get_query_var_int(ctx: &Ctx, var: &str) -> i64 {
    rf_core::php::value_intval(&get_query_var(ctx, var))
}

/// `get_queried_object_id()`.
pub fn get_queried_object_id(ctx: &Ctx) -> u64 {
    main_query(ctx).queried_object_id()
}

/// `get_the_ID()` (0 when there is no global post).
pub fn get_the_id(ctx: &Ctx) -> u64 {
    current_post(ctx).map(|p| p.id).unwrap_or(0)
}

/// `wp_get_loading_optimization_attributes()` through the bridge. The fallback ports the
/// function for elements outside the main query loop and outside header contexts (the
/// avatar case): `decoding`, explicit `loading` / `fetchpriority` handling, the
/// size-based `fetchpriority=high` hint and `loading=lazy` otherwise, with the
/// `pre_wp_get_loading_optimization_attributes`, `wp_lazy_loading_enabled`,
/// `wp_min_priority_img_pixels` and `wp_get_loading_optimization_attributes` filters.
pub fn loading_optimization_attributes(ctx: &Ctx, tag: &str, attr: &Value, context: &str) -> Map<String, Value> {
    if let Some(f) = bridges(ctx).and_then(|b| b.loading_optimization_attributes.clone()) {
        return f(ctx, tag, attr, context);
    }
    use rf_core::hooks::apply_filters;
    let fargs = [Value::String(tag.into()), attr.clone(), Value::String(context.into())];
    let pre = apply_filters(ctx, "pre_wp_get_loading_optimization_attributes", Value::Bool(false), &fargs);
    if let Value::Object(m) = pre {
        return m;
    }
    let done = |m: Map<String, Value>| -> Map<String, Value> {
        match apply_filters(ctx, "wp_get_loading_optimization_attributes", Value::Object(m), &fargs) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    };
    let mut out = Map::new();
    if context == "template" || (tag != "img" && tag != "iframe") {
        return done(out);
    }
    let a = |k: &str| attr.get(k).filter(|v| !v.is_null()).cloned();
    if tag == "img" {
        out.insert("decoding".into(), a("decoding").unwrap_or(Value::String("async".into())));
    }
    let (Some(w), Some(h)) = (a("width"), a("height")) else { return done(out) };
    let mut in_viewport: Option<bool> = a("loading").map(|l| l != "lazy");
    let fp = a("fetchpriority").map(|v| rf_core::php::to_php_string(&v));
    let low = fp.as_deref() == Some("low");
    match fp.as_deref() {
        Some("high") => {
            if in_viewport == Some(false) {
                out.insert("fetchpriority".into(), Value::String("high".into()));
            } else {
                in_viewport = Some(true);
            }
        }
        Some("low") => {
            in_viewport = Some(false);
            out.insert("fetchpriority".into(), Value::String("low".into()));
        }
        Some("auto") => {
            out.insert("fetchpriority".into(), Value::String("auto".into()));
        }
        _ => {}
    }
    if in_viewport == Some(true) {
        if tag == "img" {
            if fp.as_deref() == Some("high") {
                out.insert("fetchpriority".into(), Value::String("high".into()));
            } else if fp.is_none() {
                let min = rf_core::hooks::apply_filters_i64(ctx, "wp_min_priority_img_pixels", 50000, &[]);
                let px = rf_core::php::value_intval(&w) * rf_core::php::value_intval(&h);
                let flag = ctx.st::<HighPriorityFlag>();
                if !flag.borrow().0 && min <= px {
                    out.insert("fetchpriority".into(), Value::String("high".into()));
                    flag.borrow_mut().0 = true;
                }
            }
        }
    } else if !low {
        let enabled = rf_core::hooks::apply_filters_bool(
            ctx,
            "wp_lazy_loading_enabled",
            true,
            &[Value::String(tag.into()), Value::String(context.into())],
        );
        if enabled {
            out.insert("loading".into(), Value::String("lazy".into()));
        }
    }
    done(out)
}

/// `wp_high_priority_element_flag()` (true once a high-priority element was emitted).
#[derive(Default)]
struct HighPriorityFlag(bool);

/// `get_the_title( $post )` through the bridge, or the local port.
pub fn get_the_title(ctx: &Ctx, post: &Post) -> String {
    if let Some(f) = bridges(ctx).and_then(|b| b.get_the_title.clone()) {
        return f(ctx, post);
    }
    crate::links::get_the_title_local(ctx, post)
}

/// `url_to_postid()`'s singular query through the bridge, or [`crate::singular`].
pub fn singular_query(ctx: &Ctx, vars: &Map<String, Value>) -> Option<u64> {
    if let Some(f) = bridges(ctx).and_then(|b| b.singular_query.clone()) {
        return f(ctx, vars);
    }
    crate::singular::resolve_singular(ctx, vars).ok().flatten()
}
