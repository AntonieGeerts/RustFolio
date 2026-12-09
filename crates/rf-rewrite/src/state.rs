//! Per-request `$wp_rewrite` / `$wp` globals and the boot-time registry of rewrite
//! registrations.
//!
//! WordPress builds `$wp_rewrite` and `$wp` on every request (wp-settings.php) and then
//! fills them during `init`: core post types and taxonomies register their rewrite tags,
//! permastructs and query vars, `rest_api_init()` and the sitemaps server add their rules,
//! and plugins call `add_rewrite_rule()` & co. RustFolio does the same lazily on the first
//! access in a request ([`ensure`]), replaying, in this order:
//!
//! 1. built-in post types (`WP_Post_Type::add_rewrite_rules()`), then built-in taxonomies
//!    (`WP_Taxonomy::add_rewrite_rules()`) — `init` priority 0 in WordPress;
//! 2. the core registrations ([`RewriteBoot::core_ops`]: REST API and sitemaps rewrites);
//! 3. non-built-in post types and taxonomies (rf-models registries);
//! 4. every other boot registration ([`RewriteBoot::ops`], e.g. from plugins via
//!    [`add_rewrite_rule_boot`] / [`add_rewrite_init`]).

use crate::rewrite::WpRewrite;
use crate::wp::Wp;
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

/// A rewrite registration replayed on each request (an `init` callback).
pub type RewriteOp = Arc<dyn Fn(&Ctx) + Send + Sync>;

/// Boot registry of rewrite registrations.
#[derive(Default, Clone)]
pub struct RewriteBoot {
    /// Core registrations (installed by [`crate::register`]).
    pub core_ops: Vec<RewriteOp>,
    /// Everything else, in registration order.
    pub ops: Vec<RewriteOp>,
}

/// Per-request state holding the two globals.
#[derive(Default)]
pub struct RewriteGlobals {
    pub rewrite: Option<WpRewrite>,
    pub wp: Option<Wp>,
}

/// Register an arbitrary rewrite `init` callback at boot (runs on each request when the
/// rewrite globals are first needed).
pub fn add_rewrite_init(b: &mut AppBuilder, op: impl Fn(&Ctx) + Send + Sync + 'static) {
    b.registry::<RewriteBoot>().ops.push(Arc::new(op));
}

/// `add_rewrite_rule()` at boot.
pub fn add_rewrite_rule_boot(b: &mut AppBuilder, regex: &str, query: &str, after: &str) {
    let (r, q, a) = (regex.to_string(), query.to_string(), after.to_string());
    add_rewrite_init(b, move |ctx| crate::api::add_rewrite_rule(ctx, &r, &q, &a));
}

/// `add_rewrite_tag()` at boot.
pub fn add_rewrite_tag_boot(b: &mut AppBuilder, tag: &str, regex: &str, query: &str) {
    let (t, r, q) = (tag.to_string(), regex.to_string(), query.to_string());
    add_rewrite_init(b, move |ctx| crate::api::add_rewrite_tag(ctx, &t, &r, &q));
}

/// `add_rewrite_endpoint()` at boot (`query_var`: `None` = the endpoint name, `Some("")` =
/// no query var).
pub fn add_rewrite_endpoint_boot(b: &mut AppBuilder, name: &str, places: i64, query_var: Option<&str>) {
    let (n, q) = (name.to_string(), query_var.map(str::to_string));
    add_rewrite_init(b, move |ctx| crate::api::add_rewrite_endpoint(ctx, &n, places, q.as_deref()));
}

/// `add_permastruct()` at boot.
pub fn add_permastruct_boot(b: &mut AppBuilder, name: &str, struct_: &str, args: Value) {
    let (n, s) = (name.to_string(), struct_.to_string());
    add_rewrite_init(b, move |ctx| crate::api::add_permastruct(ctx, &n, &s, &args));
}

/// `$wp->add_query_var()` at boot.
pub fn add_query_var_boot(b: &mut AppBuilder, qv: &str) {
    let q = qv.to_string();
    add_rewrite_init(b, move |ctx| crate::wp::add_query_var(ctx, &q));
}

/// `add_feed( $feedname, $callback )` at boot: registers the feed name (the `do_feed_*`
/// action callback is installed by the caller on `b.hooks`).
pub fn add_feed_boot(b: &mut AppBuilder, feedname: &str) {
    let f = feedname.to_string();
    add_rewrite_init(b, move |ctx| {
        crate::state::with_wp_rewrite(ctx, |r| {
            if !r.feeds.contains(&f) {
                r.feeds.push(f.clone());
            }
        })
    });
}

/// Create and initialize the globals for this request if needed.
pub fn ensure(ctx: &Ctx) {
    let st = ctx.st::<RewriteGlobals>();
    if st.borrow().rewrite.is_some() {
        return;
    }
    let rewrite = WpRewrite::new(ctx);
    {
        let mut s = st.borrow_mut();
        if s.rewrite.is_some() {
            return;
        }
        s.rewrite = Some(rewrite);
        s.wp = Some(Wp::default());
    }
    run_init(ctx);
}

/// Discard this request's globals (the next access rebuilds them from the options and
/// registries, like a new request would).
pub fn reset(ctx: &Ctx) {
    let st = ctx.st::<RewriteGlobals>();
    let mut s = st.borrow_mut();
    s.rewrite = None;
    s.wp = None;
}

fn run_init(ctx: &Ctx) {
    let pts: Vec<rf_models::PostType> = ctx
        .reg::<rf_models::PostTypeRegistry>()
        .map(|r| r.types.values().cloned().collect())
        .unwrap_or_default();
    let taxes = rf_models::taxonomies::wp_taxonomies(ctx);
    for pt in pts.iter().filter(|p| p.builtin) {
        crate::api::post_type_add_rewrite_rules(ctx, pt);
    }
    for t in taxes.values().filter(|t| t.builtin) {
        crate::api::taxonomy_add_rewrite_rules(ctx, t);
    }
    let boot = ctx.reg::<RewriteBoot>().cloned().unwrap_or_default();
    for op in &boot.core_ops {
        op(ctx);
    }
    for pt in pts.iter().filter(|p| !p.builtin) {
        crate::api::post_type_add_rewrite_rules(ctx, pt);
    }
    for t in taxes.values().filter(|t| !t.builtin) {
        crate::api::taxonomy_add_rewrite_rules(ctx, t);
    }
    for op in &boot.ops {
        op(ctx);
    }
}

/// A snapshot (clone) of `$wp_rewrite`.
pub fn wp_rewrite(ctx: &Ctx) -> WpRewrite {
    ensure(ctx);
    ctx.st::<RewriteGlobals>().borrow().rewrite.clone().unwrap_or_default()
}

/// Run `f` on `$wp_rewrite`. `f` must not run hooks or call back into this crate's
/// global accessors (use [`update_wp_rewrite`] for operations that run hooks).
pub fn with_wp_rewrite<R>(ctx: &Ctx, f: impl FnOnce(&mut WpRewrite) -> R) -> R {
    ensure(ctx);
    let st = ctx.st::<RewriteGlobals>();
    let mut s = st.borrow_mut();
    f(s.rewrite.get_or_insert_with(WpRewrite::default))
}

/// Run a hook-calling operation on a copy of `$wp_rewrite` and store the result back.
pub fn update_wp_rewrite<R>(ctx: &Ctx, f: impl FnOnce(&mut WpRewrite) -> R) -> R {
    let mut r = wp_rewrite(ctx);
    let out = f(&mut r);
    ctx.st::<RewriteGlobals>().borrow_mut().rewrite = Some(r);
    out
}

/// A snapshot (clone) of `$wp`.
pub fn wp(ctx: &Ctx) -> Wp {
    ensure(ctx);
    ctx.st::<RewriteGlobals>().borrow().wp.clone().unwrap_or_default()
}

/// Run `f` on `$wp` (same restrictions as [`with_wp_rewrite`]).
pub fn with_wp<R>(ctx: &Ctx, f: impl FnOnce(&mut Wp) -> R) -> R {
    ensure(ctx);
    let st = ctx.st::<RewriteGlobals>();
    let mut s = st.borrow_mut();
    f(s.wp.get_or_insert_with(Wp::default))
}

/// Replace `$wp`.
pub fn set_wp(ctx: &Ctx, wp: Wp) {
    ensure(ctx);
    ctx.st::<RewriteGlobals>().borrow_mut().wp = Some(wp);
}
