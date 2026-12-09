//! Per-request query globals: `$wp_query`, `$wp_the_query`, `$post`, the loop globals set by
//! `setup_postdata()` (`$id`, `$authordata`, `$currentday`, `$currentmonth`, `$page`,
//! `$pages`, `$multipage`, `$more`, `$numpages`), `$previousday` / `$previousweekday`, the
//! variables `WP::register_globals()` extracts from the main query, and the stack of
//! queries whose hooks are currently running (the Rust stand-in for `&$this` hook args).

use crate::query::WpQuery;
use rf_core::{Ctx, Map, Value};
use rf_models::{Comment, Post, User};
use std::rc::Rc;

/// The globals WordPress keeps for the query layer, as per-request state
/// (`ctx.st::<QueryGlobals>()`). Prefer the accessor functions of this module.
#[derive(Default)]
pub struct QueryGlobals {
    /// `$wp_the_query` (the main query object).
    pub wp_the_query: Option<Rc<WpQuery>>,
    /// `$wp_query` (the current query; `query_posts()` replaces it).
    pub wp_query: Option<Rc<WpQuery>>,
    /// `$post`.
    pub post: Option<Post>,
    /// `$id`.
    pub id: Option<u64>,
    /// `$authordata` (`None` = unset/false).
    pub authordata: Option<User>,
    /// `$currentday` (`d.m.y`).
    pub currentday: Option<String>,
    /// `$currentmonth` (`m`).
    pub currentmonth: Option<String>,
    /// `$page` as set by `setup_postdata()` (`None` before the loop).
    pub page: Option<i64>,
    /// `$pages`.
    pub pages: Vec<String>,
    /// `$multipage`.
    pub multipage: bool,
    /// `$more`.
    pub more: bool,
    /// `$numpages`.
    pub numpages: i64,
    /// `$previousday` (`the_date()`).
    pub previousday: Option<String>,
    /// `$previousweekday` (`the_weekday_date()`).
    pub previousweekday: Option<String>,
    /// Variables extracted from the main query by `WP::register_globals()` (`$m`, `$paged`,
    /// `$year`, `$monthnum`, `$s`, `$preview`, ...).
    pub registered: Map<String, Value>,
    /// `$comment` as set by `WP_Query::the_comment()`.
    pub comment: Option<Comment>,
    /// Queries whose hooks are running (innermost last).
    pub(crate) hook_stack: Vec<Rc<WpQuery>>,
}

fn st(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<QueryGlobals>> {
    ctx.st::<QueryGlobals>()
}

/// `$wp_query` — the current query. Created on first use (with `$wp_the_query` pointing at
/// the same object), like `wp-settings.php` does.
pub fn main_query(ctx: &Ctx) -> Rc<WpQuery> {
    let s = st(ctx);
    if let Some(q) = s.borrow().wp_query.clone() {
        return q;
    }
    let q = WpQuery::empty();
    let mut g = s.borrow_mut();
    if g.wp_the_query.is_none() {
        g.wp_the_query = Some(q.clone());
    }
    g.wp_query = Some(q.clone());
    q
}

/// `$wp_the_query` — the main query object (created on first use).
pub fn the_main_query(ctx: &Ctx) -> Rc<WpQuery> {
    let s = st(ctx);
    if let Some(q) = s.borrow().wp_the_query.clone() {
        return q;
    }
    main_query(ctx);

    s.borrow()
        .wp_the_query
        .clone()
        .expect("created by main_query")
}

/// Set `$wp_query` (e.g. `query_posts()`).
pub fn set_wp_query(ctx: &Ctx, q: Rc<WpQuery>) {
    st(ctx).borrow_mut().wp_query = Some(q);
}

/// Set both `$wp_the_query` and `$wp_query` to `q` (what `wp-settings.php` does; the
/// front controller (`WP::main()`) then runs `$wp_the_query->query( $query_vars )`).
pub fn set_main_query(ctx: &Ctx, q: Rc<WpQuery>) {
    let s = st(ctx);
    let mut g = s.borrow_mut();
    g.wp_the_query = Some(q.clone());
    g.wp_query = Some(q);
}

/// Whether `q` is `$wp_the_query`.
pub fn is_the_main_query(ctx: &Ctx, q: &WpQuery) -> bool {
    let s = st(ctx);
    let g = s.borrow();
    g.wp_the_query
        .as_ref()
        .is_some_and(|m| std::ptr::eq(Rc::as_ptr(m), q as *const WpQuery))
}

/// Global `$post`.
pub fn global_post(ctx: &Ctx) -> Option<Post> {
    st(ctx).borrow().post.clone()
}

/// Set global `$post` (`$GLOBALS['post'] = $post`).
pub fn set_global_post(ctx: &Ctx, post: Option<Post>) {
    st(ctx).borrow_mut().post = post;
}

/// Global `$authordata`.
pub fn global_authordata(ctx: &Ctx) -> Option<User> {
    st(ctx).borrow().authordata.clone()
}

/// Set global `$authordata`.
pub fn set_global_authordata(ctx: &Ctx, user: Option<User>) {
    st(ctx).borrow_mut().authordata = user;
}

/// Global `$id`.
pub fn global_id(ctx: &Ctx) -> Option<u64> {
    st(ctx).borrow().id
}

/// Read the loop globals.
pub fn with_globals<R>(ctx: &Ctx, f: impl FnOnce(&QueryGlobals) -> R) -> R {
    let s = st(ctx);
    let g = s.borrow();
    f(&g)
}

/// Modify the loop globals.
pub fn with_globals_mut<R>(ctx: &Ctx, f: impl FnOnce(&mut QueryGlobals) -> R) -> R {
    let s = st(ctx);
    let mut g = s.borrow_mut();
    f(&mut g)
}

/// A global registered by `WP::register_globals()` (`$m`, `$paged`, `$year` ...).
pub fn registered_global(ctx: &Ctx, name: &str) -> Value {
    st(ctx)
        .borrow()
        .registered
        .get(name)
        .cloned()
        .unwrap_or(Value::Null)
}

/// `WP::register_globals()` (query part): copies every main query var into the globals
/// (`$GLOBALS[ $key ] = $value`), sets `$posts`, `$post` (first post) and `$request`.
/// The integrator (rf-rewrite's `WP::main()`) calls this after the main query ran.
pub fn register_globals(ctx: &Ctx) {
    let q = main_query(ctx);
    let (vars, first) = {
        let d = q.data();
        (d.query_vars.clone(), d.posts.first().cloned())
    };
    let flags = q.flags();
    let authordata = if flags.is_author {
        let id = q.get_queried_object_id(ctx);
        if id > 0 {
            rf_models::users::get_userdata(ctx, id as u64)
                .ok()
                .flatten()
        } else {
            None
        }
    } else {
        None
    };
    let s = st(ctx);
    let mut g = s.borrow_mut();
    g.registered = vars;
    g.post = first;
    if flags.is_single || flags.is_page {
        g.more = true;
        g.registered.insert("single".into(), Value::from(1));
    }
    if flags.is_author {
        g.authordata = authordata;
    }
}

/// The query whose hook callback is running (the `$query` / `&$this` argument of
/// `pre_get_posts`, `posts_where`, `the_post`, `loop_start` ...). Rust callbacks use it to
/// mutate the query exactly like PHP callbacks mutate `$query`.
pub fn hooked_query(ctx: &Ctx) -> Option<Rc<WpQuery>> {
    st(ctx).borrow().hook_stack.last().cloned()
}

pub(crate) fn push_hook_query(ctx: &Ctx, q: Rc<WpQuery>) {
    st(ctx).borrow_mut().hook_stack.push(q);
}

pub(crate) fn pop_hook_query(ctx: &Ctx) {
    st(ctx).borrow_mut().hook_stack.pop();
}

/// Global `$page` (from `setup_postdata()`, else the `page` main query var).
pub fn global_page(ctx: &Ctx) -> i64 {
    let s = st(ctx);
    let g = s.borrow();
    if let Some(p) = g.page {
        return p;
    }
    g.registered
        .get("page")
        .map(rf_core::php::value_intval)
        .unwrap_or(0)
}

/// Global `$paged` (registered from the main query).
pub fn global_paged(ctx: &Ctx) -> i64 {
    st(ctx)
        .borrow()
        .registered
        .get("paged")
        .map(rf_core::php::value_intval)
        .unwrap_or(0)
}

/// Global `$comment` (set by `WP_Query::the_comment()`).
pub fn global_comment(ctx: &Ctx) -> Option<Comment> {
    st(ctx).borrow().comment.clone()
}
