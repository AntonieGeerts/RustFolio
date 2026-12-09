//! The front controller: `index.php` → `wp-blog-header.php` → `wp()` + `template-loader.php`.
//!
//! ```text
//! wp-blog-header.php / template-loader.php      RustFolio
//! ---------------------------------------------------------------------------------
//! wp() → $wp->main()                            [`wp`]
//!   init(), parse_request()                      rf-rewrite (`parse_request` → [`rest_api_loaded`])
//!   query_posts(): build_query_string(),         rf-rewrite + rf-query's main WP_Query
//!     $wp_the_query->query( $query_vars )
//!   handle_404()                                 rf-rewrite (`set_404` fired on the live query)
//!   register_globals()                           rf-rewrite + rf-query
//!   send_headers(), do_action_ref_array( 'wp' )  rf-rewrite
//! if ( wp_using_themes() )                       [`wp_using_themes`] (`WP_USE_THEMES`, filter)
//!   do_action( 'template_redirect' )             [`template_loader`]
//! HEAD + exit_on_http_head → exit                same
//! is_robots() / is_favicon()                     do_robots / do_favicon actions (rf-login)
//! is_feed() → do_feed()                          [`do_feed`] → `do_feed_{$feed}` (rf-feeds)
//! is_trackback() → wp-trackback.php              the `wp-trackback.php` route (rf-login)
//! $tag_templates, get_index_template()           rf-query `template_loader` + [`crate::resolver`]
//! template_include, realpath/is_file checks      [`include_template`]
//! do_action( 'wp_before_include_template' )      rf-query `include_template` (enhancement buffer)
//! include $template                              template-canvas.php (rf-theme),
//!                                                theme-compat/embed.php ([`embed_php`]),
//!                                                classic templates: `render_classic_template` slot
//! ```

use rf_core::hooks::{apply_filters_bool, do_action, has_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::routes::Routes;
use rf_core::{Ctx, Map, Response, RfError, RfResult, Value, json};
use rf_query::conditionals as cond;
use rf_query::template::TemplateChoice;

/// `index.php` (`define( 'WP_USE_THEMES', true )` + wp-blog-header.php): `wp()` then
/// template-loader.php. Output is echoed into `ctx`; the dispatcher assembles the response
/// from it and the pending headers/status.
pub fn front_controller(ctx: &Ctx) -> RfResult<Response> {
    ctx.define("WP_USE_THEMES", json!(true));
    wp(ctx, &json!(""))?;
    template_loader(ctx)
}

/// `wp-blog-header.php` requested directly: `wp()` and template-loader.php without
/// `WP_USE_THEMES` (nothing is rendered; the status and headers of `wp()` remain).
pub fn wp_blog_header_php(ctx: &Ctx) -> RfResult<Response> {
    wp(ctx, &json!(""))?;
    template_loader(ctx)
}

/// `wp-activate.php`: `require wp-blog-header.php` ([`wp_blog_header_php`]: `wp()` sends the
/// 404 status and no-cache headers of the unmatched request), then rf-login's single-site
/// redirect to the registration URL.
pub fn wp_activate_php(ctx: &Ctx) -> RfResult<Response> {
    wp_blog_header_php(ctx)?;
    rf_login::signup::wp_activate_php(ctx)
}

/// `wp_using_themes()`: the `wp_using_themes` filter over `defined( 'WP_USE_THEMES' ) &&
/// WP_USE_THEMES` (index.php defines it, see [`front_controller`]).
pub fn wp_using_themes(ctx: &Ctx) -> bool {
    let default = ctx.constant_bool("WP_USE_THEMES", false);
    apply_filters_bool(ctx, "wp_using_themes", default, &[])
}

/// `wp( $query_vars )` = `$wp->main( $query_vars )`.
pub fn wp(ctx: &Ctx, query_args: &Value) -> RfResult<()> {
    rf_rewrite::wp::init(ctx);
    let parsed = rf_rewrite::wp::parse_request(ctx, query_args)?;
    ctx.check_exit()?;
    if parsed {
        query_posts(ctx)?;
        handle_404(ctx);
        ctx.check_exit()?;
        // register_globals().
        let qv: Map<String, Value> = rf_rewrite::wp::query_vars(ctx);
        rf_rewrite::wp::register_globals(ctx, &qv);
        rf_query::state::register_globals(ctx);
    }
    sync_main_query_flags(ctx);
    rf_rewrite::wp::send_headers(ctx)?;
    ctx.check_exit()?;
    rf_rewrite::wp::do_wp_action(ctx);
    ctx.check_exit()
}

/// The post wp-trackback.php works on, for rf-login's `LoginBridges::main_query_post_id`:
/// runs `wp( array( 'tb' => '1' ) )` when the request did not go through the front
/// controller (a direct `/wp-trackback.php?p=N` request), then
/// `( is_single() || is_page() ) ? $posts[0]->ID : null`.
pub fn trackback_main_query_post_id(ctx: &Ctx) -> Option<u64> {
    if rf_core::hooks::did_action(ctx, "wp") == 0
        && let Err(e) = wp(ctx, &json!({"tb": "1"}))
    {
        tracing::debug!(error = %e, "wp-trackback.php: wp() stopped");
        return None;
    }
    let none = json!("");
    if !(rf_query::conditionals::is_single(ctx, &none)
        || rf_query::conditionals::is_page(ctx, &none))
    {
        return None;
    }
    rf_query::main_query(ctx).data().posts.first().map(|p| p.id)
}

/// `WP::query_posts()`: `build_query_string()` and `$wp_the_query->query( $this->query_vars )`.
pub fn query_posts(ctx: &Ctx) -> RfResult<()> {
    rf_rewrite::wp::build_query_string(ctx);
    let qv: Map<String, Value> = rf_rewrite::wp::query_vars(ctx);
    let q = rf_query::the_main_query(ctx);
    q.query(ctx, &Value::Object(qv))?;
    ctx.check_exit()
}

/// `WP::handle_404()` (rf-rewrite, against the main query through its `RewriteBridges`).
/// rf-rewrite's query view cannot fire the `set_404` action (no `Ctx`): when it marked the
/// query as a 404, `WP_Query::set_404()` is replayed on the live query so that it fires.
pub fn handle_404(ctx: &Ctx) {
    let q = rf_query::the_main_query(ctx);
    let before = q.is_404();
    rf_rewrite::wp::handle_404(ctx);
    if !before && q.is_404() {
        q.set_404(ctx);
    }
}

/// Sync the main query's `is_feed()` / `is_embed()` into the crates' request flags (the
/// `sync_query_flags` slot, else [`sync_query_flags`]).
fn sync_main_query_flags(ctx: &Ctx) {
    match crate::slots(ctx).sync_query_flags {
        Some(f) => f(ctx),
        None => sync_query_flags(ctx),
    }
}

/// Default for the `sync_query_flags` slot: push `is_feed()` / `is_embed()` into rf-auth's
/// and rf-assets' request flags.
pub fn sync_query_flags(ctx: &Ctx) {
    let is_feed = cond::is_feed(ctx, cond::NO_ARG);
    let is_embed = cond::is_embed(ctx);
    rf_auth::request::update_request_flags(ctx, |f| f.is_feed = is_feed);
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_feed = Some(is_feed);
        f.is_embed = Some(is_embed);
    });
}

/// Push the request facts of `ctx.env()` into the crates that keep their own copy (the
/// fallback of the `set_rest_request` slot; the integrator's version is
/// `rustfolio::glue::sync_request_flags`).
pub fn sync_request_flags(ctx: &Ctx) {
    let env = ctx.env().clone();
    let blog_admin = env.is_admin
        && !env.is_network_admin
        && !env.is_user_admin
        && !env.doing_ajax
        && env.pagenow != "admin-post.php"
        && env.pagenow != "async-upload.php";
    rf_l10n::set_request_env(
        ctx,
        rf_l10n::RequestEnv {
            is_admin: Some(env.is_admin),
            is_network_admin: Some(env.is_network_admin),
            installing: Some(env.installing),
            pagenow: Some(env.pagenow.clone()),
            text_direction: None,
            local_package: None,
        },
    );
    rf_auth::request::update_request_flags(ctx, |f| {
        f.doing_ajax = Some(env.doing_ajax);
        f.rest_request = Some(env.rest_request);
        f.xmlrpc_request = Some(env.xmlrpc_request);
        f.is_admin = Some(env.is_admin);
        f.is_blog_admin = Some(blog_admin);
    });
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_admin = Some(env.is_admin);
        f.is_network_admin = Some(env.is_network_admin);
        f.is_rest = Some(env.rest_request);
        f.installing = Some(env.installing);
        f.pagenow = Some(env.pagenow.clone());
    });
}

/// `define( 'REST_REQUEST', true )` through the `set_rest_request` slot.
fn set_rest_request(ctx: &Ctx) {
    match crate::slots(ctx).set_rest_request {
        Some(f) => f(ctx),
        None => {
            ctx.env_mut().rest_request = true;
            sync_request_flags(ctx);
        }
    }
}

/// `rest_api_loaded()` (on `parse_request`): serve `$wp->query_vars['rest_route']` (set by
/// the REST rewrite rules or `?rest_route=`) and `die()`.
pub fn rest_api_loaded(ctx: &Ctx) {
    if ctx.is_admin() || ctx.exiting() {
        return;
    }
    let qv = rf_rewrite::wp::query_vars(ctx);
    let Some(route) = qv.get("rest_route").filter(|v| truthy(v)).cloned() else {
        return;
    };
    let result = match route {
        Value::String(route) => {
            set_rest_request(ctx);
            let mut route = rf_core::util::untrailingslashit(&route);
            if route.is_empty() {
                route = "/".into();
            }
            rf_rest::api::serve_request(ctx, &route)
        }
        // Not a string: rf-rest's wp_die( 'rest_path_invalid_type' ).
        _ => rf_rest::api::rest_api_loaded(ctx).map(|r| r.unwrap_or_else(|| Response::new(200))),
    };
    match result {
        Ok(resp) => ctx.exit(Some(resp)),
        Err(RfError::Halt(r)) => ctx.exit(Some(*r)),
        Err(e) => {
            tracing::error!("REST request {} failed: {e}", ctx.req.request_uri());
            let resp = match crate::slots(ctx).error_response {
                Some(f) => f(ctx, e),
                None => critical_error_response(ctx),
            };
            ctx.exit(Some(resp));
        }
    }
}

/// WordPress' "There has been a critical error on this website." page (500).
pub fn critical_error_response(ctx: &Ctx) -> Response {
    while ctx.ob_level() > 1 {
        ctx.ob_end_clean();
    }
    ctx.take_output();
    let mut r = Response::html(CRITICAL_ERROR);
    r.status = 500;
    r.set_header("Content-Type", "text/html; charset=UTF-8");
    r
}

const CRITICAL_ERROR: &str = "<!DOCTYPE html>\n<html lang=\"en-US\">\n<head>\n\t<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\" />\n\t<meta name=\"viewport\" content=\"width=device-width\">\n\t<meta name='robots' content='max-image-preview:large, noindex, follow' />\n\t<title>WordPress &rsaquo; Error</title>\n</head>\n<body id=\"error-page\">\n\t<div class=\"wp-die-message\"><p>There has been a critical error on this website.</p><p><a href=\"https://wordpress.org/documentation/article/faq-troubleshooting/\">Learn more about troubleshooting WordPress.</a></p></div></body>\n</html>\n";

/// `is_admin_bar_showing()` returns false for embeds (admin-bar.php checks
/// `is_embed()` right after the XML-RPC/Ajax/iframe/JSON checks). rf-admin cannot
/// see the main query, so the value is fixed here before `_wp_admin_bar_init`
/// (`template_redirect`@0) first asks for it. Only a `show_admin_bar` filter could
/// observe the difference (PHP does not run it for embeds).
fn hide_admin_bar_on_embeds(ctx: &Ctx) {
    let skip = {
        let env = ctx.env();
        env.xmlrpc_request || env.doing_ajax || env.iframe_request || env.rest_request
    };
    if !skip && rf_query::conditionals::is_embed(ctx) {
        rf_admin::admin_bar::show_admin_bar(ctx, false);
    }
}

/// wp-includes/template-loader.php (with `WP_USE_THEMES`).
pub fn template_loader(ctx: &Ctx) -> RfResult<Response> {
    let using_themes = wp_using_themes(ctx);
    if using_themes {
        hide_admin_bar_on_embeds(ctx);
        do_action(ctx, "template_redirect", &[]);
        ctx.check_exit()?;
    }
    if ctx.req.method == "HEAD" && apply_filters_bool(ctx, "exit_on_http_head", true, &[]) {
        ctx.exit(None);
        ctx.check_exit()?;
    }
    // rf-query: robots / favicon (their actions run there), feed, trackback, then the
    // template hierarchy and `template_include` (only `if ( wp_using_themes() )`).
    let choice = if using_themes {
        rf_query::template::template_loader(ctx)
    } else if cond::is_robots(ctx) {
        do_action(ctx, "do_robots", &[]);
        TemplateChoice::Robots
    } else if cond::is_favicon(ctx) {
        do_action(ctx, "do_favicon", &[]);
        TemplateChoice::Favicon
    } else if cond::is_feed(ctx, cond::NO_ARG) {
        TemplateChoice::Feed
    } else if cond::is_trackback(ctx) {
        TemplateChoice::Trackback
    } else {
        return Ok(Response::new(200));
    };
    match choice {
        TemplateChoice::Robots | TemplateChoice::Favicon => {
            ctx.check_exit()?;
        }
        TemplateChoice::Feed => {
            do_feed(ctx)?;
            ctx.check_exit()?;
        }
        TemplateChoice::Trackback => {
            if let Some(h) = ctx
                .app
                .get::<Routes>()
                .and_then(|r| r.get("wp-trackback.php"))
                .cloned()
            {
                return h(ctx);
            }
        }
        TemplateChoice::Template(template) => {
            include_template(ctx, &template)?;
            ctx.check_exit()?;
        }
    }
    Ok(Response::new(200))
}

/// `do_feed()`: fires `do_feed_{$feed}` (the feed templates are added by the feeds crate), or
/// `wp_die()`s with a 404 when no such action exists.
pub fn do_feed(ctx: &Ctx) -> RfResult<()> {
    let feed = to_php_string(&cond::get_query_var(ctx, "feed", json!("")));
    // Remove the pad, if present.
    let feed = feed.trim_start_matches('_').to_string();
    let feed = if feed.is_empty() || feed == "feed" {
        rf_rewrite::wp::get_default_feed(ctx)
    } else {
        feed
    };
    let tag = format!("do_feed_{feed}");
    if !has_action(ctx, &tag) {
        let msg = rf_l10n::__(
            ctx,
            "<strong>Error:</strong> This is not a valid feed template.",
            "default",
        );
        return Err(rf_auth::wp_die(ctx, msg, "", rf_auth::DieArgs::status(404)));
    }
    let is_comment_feed = cond::is_comment_feed(ctx);
    do_action(ctx, &tag, &[json!(is_comment_feed), json!(feed)]);
    ctx.check_exit()
}

/// What an included template file is, for RustFolio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateKind {
    /// `wp-includes/template-canvas.php`: the block template canvas.
    Canvas,
    /// `wp-includes/theme-compat/embed.php` (or `embed-template.php`).
    Embed,
    /// Any other file (a classic theme template).
    Classic,
}

/// Classifies a template path.
pub fn template_kind(ctx: &Ctx, template: &str) -> TemplateKind {
    let inc = ctx.cfg().web_root.join("wp-includes");
    let inc = std::fs::canonicalize(&inc).unwrap_or(inc);
    let p = std::path::Path::new(template);
    if p.parent() == Some(inc.as_path()) {
        match p.file_name().and_then(|n| n.to_str()) {
            Some("template-canvas.php") => return TemplateKind::Canvas,
            Some("embed-template.php") => return TemplateKind::Embed,
            _ => {}
        }
    }
    if p.parent() == Some(inc.join("theme-compat").as_path())
        && p.file_name().and_then(|n| n.to_str()) == Some("embed.php")
    {
        return TemplateKind::Embed;
    }
    TemplateKind::Classic
}

/// The include step of template-loader.php: `realpath()` + the `.php`/`.html`, `is_file()`
/// checks, `wp_before_include_template`, then the template; otherwise the theme-errors
/// `wp_die()` for users who can switch themes.
pub fn include_template(ctx: &Ctx, template: &str) -> RfResult<()> {
    let real = if template.is_empty() {
        None
    } else {
        std::fs::canonicalize(template)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
    };
    match real {
        Some(path)
            if (path.ends_with(".php") || path.ends_with(".html"))
                && std::path::Path::new(&path).is_file() =>
        {
            let kind = template_kind(ctx, &path);
            rf_query::template::include_template(ctx, &path, |ctx| match kind {
                TemplateKind::Canvas => {
                    rf_theme::template_loader::template_canvas(
                        ctx,
                        &rf_theme::template_loader::default_canvas_callbacks(),
                    );
                }
                TemplateKind::Embed => embed_php(ctx),
                TemplateKind::Classic => match crate::slots(ctx).render_classic_template {
                    Some(f) => f(ctx, &path),
                    None => tracing::warn!(
                        "classic theme template {path} cannot be rendered (PHP templates are not supported)"
                    ),
                },
            });
            Ok(())
        }
        _ => {
            if rf_models::capabilities::current_user_can(ctx, "switch_themes", &[])
                && let Some(errors) = rf_theme::wp_get_theme(ctx, "", "").errors()
            {
                return Err(rf_auth::wp_die(
                    ctx,
                    errors,
                    "",
                    rf_auth::DieArgs::default(),
                ));
            }
            Ok(())
        }
    }
}

/// `load_template()` of a located file: `wp_before_load_template`, the renderer,
/// `wp_after_load_template`.
fn load_located(
    ctx: &Ctx,
    located: &str,
    load_once: bool,
    args: &Value,
    render: impl FnOnce(&Ctx),
) -> bool {
    if located.is_empty() {
        return false;
    }
    rf_query::template::load_template(ctx, located, load_once, args, render);
    true
}

/// `get_header( 'embed' )` / `get_footer( 'embed' )` / `get_template_part( 'embed', … )` of
/// wp-includes/theme-compat/embed.php, rendering the theme-compat parts (a theme's own
/// `embed-*.php` cannot run).
fn embed_part(ctx: &Ctx, kind: &str, name: &str) {
    let args = Value::Array(Vec::new());
    let templates: Vec<String> = match kind {
        "header" | "footer" => {
            do_action(ctx, &format!("get_{kind}"), &[json!(name), args.clone()]);
            vec![format!("{kind}-{name}.php"), format!("{kind}.php")]
        }
        _ => {
            do_action(
                ctx,
                &format!("get_template_part_{kind}"),
                &[json!(kind), json!(name), args.clone()],
            );
            let t = vec![format!("{kind}-{name}.php"), format!("{kind}.php")];
            do_action(
                ctx,
                "get_template_part",
                &[json!(kind), json!(name), json!(t), args.clone()],
            );
            t
        }
    };
    let located = rf_query::template::locate_template(ctx, &templates);
    let file = std::path::Path::new(&located)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    load_located(ctx, &located, kind != "embed", &args, |ctx| {
        match file.as_str() {
            "header-embed.php" => rf_media::embed_template::header_embed(ctx),
            "footer-embed.php" => rf_media::embed_template::footer_embed(ctx),
            "embed-content.php" => rf_media::embed_template::embed_content(ctx),
            "embed-404.php" => rf_media::embed_template::embed_404(ctx),
            other => tracing::warn!("embed template part {other} cannot be rendered"),
        }
    });
}

/// wp-includes/theme-compat/embed.php.
pub fn embed_php(ctx: &Ctx) {
    embed_part(ctx, "header", "embed");
    if cond::have_posts(ctx) {
        while cond::have_posts(ctx) {
            cond::the_post(ctx);
            embed_part(ctx, "embed", "content");
        }
    } else {
        embed_part(ctx, "embed", "404");
    }
    embed_part(ctx, "footer", "embed");
}
