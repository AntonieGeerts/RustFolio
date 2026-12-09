//! XML sitemaps: wp-includes/sitemaps.php and wp-includes/sitemaps/* — `WP_Sitemaps`
//! (the server), `WP_Sitemaps_Registry`, `WP_Sitemaps_Index`, [`renderer`]
//! (`WP_Sitemaps_Renderer`), [`stylesheet`] (`WP_Sitemaps_Stylesheet`) and [`providers`]
//! (`WP_Sitemaps_Provider` + posts / taxonomies / users).
//!
//! The server is per request (`global $wp_sitemaps`): [`wp_sitemaps_get_server`] creates it
//! on `init` (default-filters.php), which adds `render_sitemaps` to `template_redirect`
//! and, when sitemaps are enabled, registers the core providers. The rewrite tags and rules
//! (`WP_Sitemaps::register_rewrites()`) are registered by rf-rewrite's core rewrite
//! operations, so they are not added again here; the robots.txt `Sitemap:` line is rf-login's
//! `robots_txt` filter, fed by this server through `LoginBridges` (see the crate docs).

pub mod providers;
pub mod renderer;
pub mod stylesheet;

use indexmap::IndexMap;
use providers::SitemapProvider;
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action};
use rf_core::php::{absint, to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Response, Value, json};
use std::sync::Arc;

/// `$wp_rewrite->using_permalinks()`.
pub fn using_permalinks(ctx: &Ctx) -> bool {
    rf_rewrite::state::with_wp_rewrite(ctx, |r| r.using_permalinks())
}

/// `WP_Sitemaps_Registry`: provider name → provider, in registration order.
#[derive(Default, Clone)]
pub struct SitemapsRegistry {
    providers: IndexMap<String, Arc<dyn SitemapProvider>>,
}

impl SitemapsRegistry {
    /// `add_provider( $name, $provider )`: `false` when the name is taken or the
    /// `wp_sitemaps_add_provider` filter (which receives `{name, object_type}` for the
    /// provider object) returns something that is not a provider object.
    pub fn add_provider(
        &mut self,
        ctx: &Ctx,
        name: &str,
        provider: Arc<dyn SitemapProvider>,
    ) -> bool {
        if self.providers.contains_key(name) {
            return false;
        }
        let pv = json!({ "name": provider.name(), "object_type": provider.object_type() });
        let filtered = apply_filters(ctx, "wp_sitemaps_add_provider", pv, &[json!(name)]);
        if !filtered.is_object() {
            return false;
        }
        self.providers.insert(name.to_string(), provider);
        true
    }

    /// `get_provider( $name )`.
    pub fn get_provider(&self, name: &str) -> Option<Arc<dyn SitemapProvider>> {
        self.providers.get(name).cloned()
    }

    /// `get_providers()`.
    pub fn get_providers(&self) -> Vec<(String, Arc<dyn SitemapProvider>)> {
        self.providers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

/// Providers registered at boot by plugins / themes: added right after `wp_sitemaps_init`
/// fired (like a `wp_register_sitemap_provider()` call in a `wp_sitemaps_init` or `init`
/// callback), whether or not sitemaps are enabled.
#[derive(Default, Clone)]
pub struct BootSitemapProviders {
    pub providers: Vec<(String, Arc<dyn SitemapProvider>)>,
}

/// Boot-time `wp_register_sitemap_provider( $name, $provider )`.
pub fn register_sitemap_provider_boot(
    b: &mut AppBuilder,
    name: &str,
    provider: Arc<dyn SitemapProvider>,
) {
    b.registry::<BootSitemapProviders>()
        .providers
        .push((name.to_string(), provider));
}

/// The per-request `global $wp_sitemaps`.
#[derive(Default)]
pub struct SitemapsState {
    server: Option<SitemapsServer>,
}

/// `WP_Sitemaps`.
#[derive(Clone, Default)]
pub struct SitemapsServer {
    pub registry: SitemapsRegistry,
    /// `$renderer`: built with the server (its stylesheet URLs are filtered then).
    pub renderer: renderer::SitemapsRenderer,
    /// `WP_Sitemaps::init()` added the `robots_txt` filter (sitemaps were enabled).
    pub robots: bool,
}

/// `wp_sitemaps_get_server()`: creates and initializes the server on first use (`init`),
/// firing `wp_sitemaps_init` (its argument, the `WP_Sitemaps` object, is a placeholder
/// object here: use the functions of this module from callbacks), then adds the
/// [`BootSitemapProviders`].
pub fn wp_sitemaps_get_server(ctx: &Ctx) -> SitemapsServer {
    let st = ctx.st::<SitemapsState>();
    if let Some(s) = st.borrow().server.clone() {
        return s;
    }
    // new WP_Sitemaps(): registry, renderer and index, then init().
    let server = SitemapsServer {
        renderer: renderer::SitemapsRenderer::new(ctx),
        ..Default::default()
    };
    st.borrow_mut().server = Some(server);
    init(ctx);
    do_action(
        ctx,
        "wp_sitemaps_init",
        &[json!({"registry": {}, "renderer": {}, "index": {}})],
    );
    let extra = ctx
        .reg::<BootSitemapProviders>()
        .map(|r| r.providers.clone())
        .unwrap_or_default();
    for (name, p) in extra {
        wp_register_sitemap_provider(ctx, &name, p);
    }
    st.borrow().server.clone().unwrap_or_default()
}

fn with_server<R>(ctx: &Ctx, f: impl FnOnce(&mut SitemapsServer) -> R) -> R {
    wp_sitemaps_get_server(ctx);
    let st = ctx.st::<SitemapsState>();
    let mut b = st.borrow_mut();
    f(b.server.get_or_insert_with(SitemapsServer::default))
}

/// `WP_Sitemaps::init()` (the rewrites are rf-rewrite's core registrations).
fn init(ctx: &Ctx) {
    rf_core::hooks::add_action(
        ctx,
        "template_redirect",
        "WP_Sitemaps::render_sitemaps",
        10,
        |ctx, _| render_sitemaps(ctx),
    );
    if !sitemaps_enabled(ctx) {
        return;
    }
    register_sitemaps(ctx);
    with_server(ctx, |s| s.robots = true);
}

/// `WP_Sitemaps::sitemaps_enabled()`: `blog_public` through `wp_sitemaps_enabled`.
pub fn sitemaps_enabled(ctx: &Ctx) -> bool {
    let is_enabled = truthy(&rf_core::options::get_option(ctx, "blog_public"));
    apply_filters_bool(ctx, "wp_sitemaps_enabled", is_enabled, &[])
}

/// `WP_Sitemaps::register_sitemaps()`: the core providers.
fn register_sitemaps(ctx: &Ctx) {
    let core: [(&str, Arc<dyn SitemapProvider>); 3] = [
        ("posts", Arc::new(providers::PostsProvider)),
        ("taxonomies", Arc::new(providers::TaxonomiesProvider)),
        ("users", Arc::new(providers::UsersProvider)),
    ];
    for (name, p) in core {
        wp_register_sitemap_provider(ctx, name, p);
    }
}

/// `wp_get_sitemap_providers()`.
pub fn wp_get_sitemap_providers(ctx: &Ctx) -> Vec<(String, Arc<dyn SitemapProvider>)> {
    with_server(ctx, |s| s.registry.get_providers())
}

/// `wp_register_sitemap_provider( $name, $provider )`.
pub fn wp_register_sitemap_provider(
    ctx: &Ctx,
    name: &str,
    provider: Arc<dyn SitemapProvider>,
) -> bool {
    // The registry is taken out while the `wp_sitemaps_add_provider` filter runs (callbacks
    // may call back into the sitemaps API).
    let mut reg = with_server(ctx, |s| std::mem::take(&mut s.registry));
    let added = reg.add_provider(ctx, name, provider);
    with_server(ctx, |s| {
        for (k, v) in std::mem::take(&mut s.registry).providers {
            reg.providers.entry(k).or_insert(v);
        }
        s.registry = reg;
    });
    added
}

/// `wp_sitemaps_get_max_urls( $object_type )` (filter `wp_sitemaps_max_urls`, default 2000).
pub fn wp_sitemaps_get_max_urls(ctx: &Ctx, object_type: &str) -> i64 {
    rf_core::php::value_intval(&apply_filters(
        ctx,
        "wp_sitemaps_max_urls",
        json!(2000),
        &[json!(object_type)],
    ))
}

/// `WP_Sitemaps_Index::get_index_url()`.
pub fn get_index_url(ctx: &Ctx) -> String {
    if using_permalinks(ctx) {
        rf_core::links::home_url(ctx, "/wp-sitemap.xml")
    } else {
        rf_core::links::home_url(ctx, "/?sitemap=index")
    }
}

/// `WP_Sitemaps_Index::get_sitemap_list()`: every provider's index entries (at most
/// 50,000).
pub fn get_sitemap_list(ctx: &Ctx) -> Vec<Value> {
    const MAX_SITEMAPS: usize = 50000;
    let mut sitemaps = Vec::new();
    for (_, provider) in wp_get_sitemap_providers(ctx) {
        let entries = provider.get_sitemap_entries(ctx);
        if entries.is_empty() {
            continue;
        }
        sitemaps.extend(entries);
        if sitemaps.len() >= MAX_SITEMAPS {
            break;
        }
    }
    sitemaps.truncate(MAX_SITEMAPS);
    sitemaps
}

/// `get_sitemap_url( $name, $subtype_name, $page )` (`None` = `false`).
pub fn get_sitemap_url(ctx: &Ctx, name: &str, subtype_name: &str, page: i64) -> Option<String> {
    wp_sitemaps_get_server(ctx);
    if name == "index" {
        return Some(get_index_url(ctx));
    }
    let provider = with_server(ctx, |s| s.registry.get_provider(name))?;
    if truthy(&json!(subtype_name)) && !provider.get_object_subtypes(ctx).contains_key(subtype_name)
    {
        return None;
    }
    // absint( $page ), then 1 for 0.
    let page = if page == 0 { 1 } else { page.saturating_abs() };
    Some(provider.get_sitemap_url(ctx, subtype_name, page))
}

/// `WP_Sitemaps::send_404()`.
fn send_404(ctx: &Ctx) {
    rf_query::main_query(ctx).set_404(ctx);
    ctx.status(404);
    rf_auth::redirect::nocache_headers(ctx);
}

/// Ends the request with the echoed document (`exit;`), keeping the `Content-Type` set
/// with `header()`.
fn exit_with_output(ctx: &Ctx) {
    let mut r = Response::new(200);
    r.body = ctx.take_output().into_bytes();
    ctx.exit(Some(r));
}

/// `WP_Sitemaps::render_sitemaps()` (`template_redirect`): renders the stylesheet, the
/// index or a provider's sitemap page and exits; unknown routes get a 404 (`set_404()`, the
/// theme's 404 template follows).
pub fn render_sitemaps(ctx: &Ctx) {
    let qv = |k: &str| rf_query::conditionals::get_query_var(ctx, k, json!(""));
    if !truthy(&qv("sitemap")) && !truthy(&qv("sitemap-stylesheet")) {
        return;
    }
    // sanitize_text_field(): '' for arrays / objects (`?sitemap[]=x`).
    let text_field = |k: &str| match qv(k) {
        Value::Array(_) | Value::Object(_) => String::new(),
        v => rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(&v)),
    };
    let sitemap = text_field("sitemap");
    let object_subtype = text_field("sitemap-subtype");
    let stylesheet_type = text_field("sitemap-stylesheet");
    let mut paged = absint(&qv("paged")) as i64;
    let empty = |s: &str| s.is_empty() || s == "0";
    if empty(&sitemap) && empty(&stylesheet_type) {
        send_404(ctx);
        return;
    }
    if !sitemaps_enabled(ctx) {
        send_404(ctx);
        return;
    }
    if !empty(&stylesheet_type) {
        if stylesheet_type != "sitemap" && stylesheet_type != "index" {
            send_404(ctx);
            return;
        }
        stylesheet::render_stylesheet(ctx, &stylesheet_type);
        exit_with_output(ctx);
        return;
    }
    if sitemap == "index" {
        let list = get_sitemap_list(ctx);
        with_server(ctx, |s| s.renderer.clone()).render_index(ctx, &list);
        exit_with_output(ctx);
        return;
    }
    let Some(provider) = with_server(ctx, |s| s.registry.get_provider(&sitemap)) else {
        send_404(ctx);
        return;
    };
    if paged == 0 {
        paged = 1;
    }
    let url_list = provider.get_url_list(ctx, paged, &object_subtype);
    if url_list.is_empty() {
        send_404(ctx);
        return;
    }
    with_server(ctx, |s| s.renderer.clone()).render_sitemap(ctx, &url_list);
    exit_with_output(ctx);
}

/// Whether the server registered its robots.txt line (`WP_Sitemaps::init()` adds the
/// `robots_txt` filter `WP_Sitemaps::add_robots` only when sitemaps are enabled at that
/// time; rf-login owns that filter and asks through `LoginBridges::sitemaps_enabled`).
pub fn robots_enabled(ctx: &Ctx) -> bool {
    wp_sitemaps_get_server(ctx).robots
}
