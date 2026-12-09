//! `wp-includes/robots-template.php` (the `wp_robots` meta tag and its filter callbacks),
//! `do_robots()` (robots.txt) and `do_favicon()` (favicon.ico) from `functions.php`, and
//! the sitemap line `WP_Sitemaps::add_robots()` appends to robots.txt.

use crate::bridges::{bridges, is_embed, is_search, using_permalinks};
use crate::site_icon::get_site_icon_url;
use crate::util::{echo, esc_attr, esc_url, url_path};
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action};
use rf_core::options::get_option;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Response, RfResult, Value, json};

fn as_map(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    }
}

fn blog_public(ctx: &Ctx) -> bool {
    truthy(&get_option(ctx, "blog_public"))
}

/// The `<meta name='robots'>` tag `wp_robots()` prints (empty string when no directives).
pub fn get_wp_robots(ctx: &Ctx) -> String {
    let robots = apply_filters(ctx, "wp_robots", Value::Object(Map::new()), &[]);
    let mut strings: Vec<String> = Vec::new();
    for (directive, value) in as_map(robots) {
        match value {
            Value::String(s) => strings.push(format!("{directive}:{s}")),
            v if truthy(&v) => strings.push(directive),
            _ => {}
        }
    }
    if strings.is_empty() {
        return String::new();
    }
    format!("<meta name='robots' content='{}' />\n", esc_attr(ctx, &strings.join(", ")))
}

/// `wp_robots()`: echoes the robots meta tag (filter `wp_robots`).
pub fn wp_robots(ctx: &Ctx) {
    let s = get_wp_robots(ctx);
    if !s.is_empty() {
        echo(ctx, &s);
    }
}

/// `wp_robots_noindex( $robots )`.
pub fn wp_robots_noindex(ctx: &Ctx, robots: Value) -> Value {
    if !blog_public(ctx) {
        return wp_robots_no_robots(ctx, robots);
    }
    robots
}

/// `wp_robots_noindex_embeds( $robots )`.
pub fn wp_robots_noindex_embeds(ctx: &Ctx, robots: Value) -> Value {
    if is_embed(ctx) {
        return wp_robots_no_robots(ctx, robots);
    }
    robots
}

/// `wp_robots_noindex_search( $robots )`.
pub fn wp_robots_noindex_search(ctx: &Ctx, robots: Value) -> Value {
    if is_search(ctx) {
        return wp_robots_no_robots(ctx, robots);
    }
    robots
}

/// `wp_robots_no_robots( $robots )`.
pub fn wp_robots_no_robots(ctx: &Ctx, robots: Value) -> Value {
    let mut m = as_map(robots);
    m.insert("noindex".into(), json!(true));
    if blog_public(ctx) {
        m.insert("follow".into(), json!(true));
    } else {
        m.insert("nofollow".into(), json!(true));
    }
    Value::Object(m)
}

/// `wp_robots_sensitive_page( $robots )`.
pub fn wp_robots_sensitive_page(_ctx: &Ctx, robots: Value) -> Value {
    let mut m = as_map(robots);
    m.insert("noindex".into(), json!(true));
    m.insert("noarchive".into(), json!(true));
    Value::Object(m)
}

/// `wp_robots_max_image_preview_large( $robots )`.
pub fn wp_robots_max_image_preview_large(ctx: &Ctx, robots: Value) -> Value {
    let mut m = as_map(robots);
    if blog_public(ctx) {
        m.insert("max-image-preview".into(), json!("large"));
    }
    Value::Object(m)
}

/// Does the request carry `replytocom`, or `unapproved` with `moderation-hash` (the
/// default-filters.php condition for `wp_robots_no_robots`)?
pub fn wp_robots_comment_link_request(ctx: &Ctx) -> bool {
    let g = &ctx.req.get;
    g.get("replytocom").is_some_and(|v| !v.is_null())
        || (g.get("unapproved").is_some_and(|v| !v.is_null()) && g.get("moderation-hash").is_some_and(|v| !v.is_null()))
}

/// Is the sitemaps server initialised (`wp_sitemaps_get_server()` → `WP_Sitemaps::init()`
/// adds its robots.txt filter only when `wp_sitemaps_enabled()`)?
pub fn wp_sitemaps_enabled(ctx: &Ctx) -> bool {
    if let Some(f) = bridges(ctx).sitemaps_enabled {
        return f(ctx);
    }
    apply_filters_bool(ctx, "wp_sitemaps_enabled", blog_public(ctx), &[])
}

/// `WP_Sitemaps_Index::get_index_url()`.
pub fn sitemaps_index_url(ctx: &Ctx) -> String {
    if let Some(f) = bridges(ctx).sitemaps_index_url {
        return f(ctx);
    }
    if using_permalinks(ctx) {
        rf_core::links::home_url(ctx, "/wp-sitemap.xml")
    } else {
        rf_core::links::home_url(ctx, "/?sitemap=index")
    }
}

/// `WP_Sitemaps::add_robots( $output, $is_public )` (the `robots_txt` filter at priority 0).
pub fn wp_sitemaps_add_robots(ctx: &Ctx, output: String, is_public: bool) -> String {
    if is_public {
        return format!("{output}\nSitemap: {}\n", esc_url(ctx, &sitemaps_index_url(ctx)));
    }
    output
}

/// The robots.txt body `do_robots()` echoes.
pub fn robots_txt(ctx: &Ctx) -> String {
    do_action(ctx, "do_robotstxt", &[]);
    let mut output = String::from("User-agent: *\n");
    let public = blog_public(ctx);
    output.push_str(&format!("Disallow: {}\n", url_path(&rf_core::links::admin_url(ctx, ""))));
    output.push_str(&format!("Allow: {}\n", url_path(&rf_core::links::admin_url(ctx, "admin-ajax.php"))));
    apply_filters_str(ctx, "robots_txt", output, &[json!(public)])
}

/// `do_robots()`: sets `Content-Type: text/plain; charset=utf-8` and echoes robots.txt.
pub fn do_robots(ctx: &Ctx) {
    ctx.header("Content-Type", "text/plain; charset=utf-8");
    let out = robots_txt(ctx);
    echo(ctx, &out);
}

/// The robots.txt response (`do_action( 'do_robots' )` as the front controller runs it for
/// `is_robots()` requests).
pub fn robots_response(ctx: &Ctx) -> RfResult<Response> {
    crate::util::flush_assets(ctx);
    do_action(ctx, "do_robots", &[]);
    let r = ctx.check_exit().map(|_| Response::new(200));
    crate::util::respond(ctx, r)
}

/// `do_favicon()`: redirects to the site icon (32px) or the default `w-logo-gray-white-bg.png`.
pub fn do_favicon(ctx: &Ctx) -> RfResult<()> {
    do_action(ctx, "do_faviconico", &[]);
    ctx.check_exit()?;
    let fallback = rf_core::links::includes_url(ctx, "images/w-logo-gray-white-bg.png");
    let url = get_site_icon_url(ctx, 32, &fallback);
    rf_auth::redirect::wp_redirect(ctx, &url, 302)?;
    Err(rf_auth::redirect::exit())
}

/// The favicon.ico response (`do_action( 'do_favicon' )`).
pub fn favicon_response(ctx: &Ctx) -> RfResult<Response> {
    do_action(ctx, "do_favicon", &[]);
    let r = ctx.check_exit().map(|_| Response::new(200));
    crate::util::respond(ctx, r)
}

/// Install the robots/favicon default hooks (default-filters.php).
pub fn register_hooks(h: &mut rf_core::Hooks) {
    h.add_filter("wp_robots", "wp_robots_noindex", 10, |ctx, v, _| wp_robots_noindex(ctx, v));
    h.add_filter("wp_robots", "wp_robots_noindex_embeds", 10, |ctx, v, _| wp_robots_noindex_embeds(ctx, v));
    h.add_filter("wp_robots", "wp_robots_noindex_search", 10, |ctx, v, _| wp_robots_noindex_search(ctx, v));
    h.add_filter("wp_robots", "wp_robots_max_image_preview_large", 10, |ctx, v, _| {
        wp_robots_max_image_preview_large(ctx, v)
    });
    // default-filters.php: comment reply links and unapproved-comment previews are not indexed
    // (`add_filter( 'wp_robots', 'wp_robots_no_robots' )` when the request has
    // `replytocom` or `unapproved` + `moderation-hash`). Added per request, before plugins load.
    h.add_action("muplugins_loaded", "rf_login_comment_links_no_robots", i32::MIN, |ctx, _| {
        if wp_robots_comment_link_request(ctx) {
            rf_core::hooks::add_filter(ctx, "wp_robots", "wp_robots_no_robots", 10, |c, v, _| wp_robots_no_robots(c, v));
        }
    });
    h.add_action("do_robots", "do_robots", 10, |ctx, _| do_robots(ctx));
    h.add_action("do_favicon", "do_favicon", 10, |ctx, _| {
        match do_favicon(ctx) {
            Err(rf_core::RfError::Halt(r)) => ctx.exit(Some(*r)),
            Err(e) => tracing::warn!("do_favicon: {e}"),
            Ok(()) => ctx.exit(None),
        }
    });
    h.add_filter("robots_txt", "WP_Sitemaps::add_robots", 0, |ctx, v, args| {
        if !wp_sitemaps_enabled(ctx) {
            return v;
        }
        let public = args.first().is_some_and(truthy);
        json!(wp_sitemaps_add_robots(ctx, to_php_string(&v), public))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::testing::offline_builder;

    #[test]
    fn robots_meta() {
        let mut b = offline_builder();
        b.hooks.add_filter("pre_option_blog_public", "t", 10, |_, _, _| json!("0"));
        register_hooks(&mut b.hooks);
        let app = b.build();
        let ctx = Ctx::cli(app);
        assert_eq!(get_wp_robots(&ctx), "<meta name='robots' content='noindex, nofollow' />\n");
        rf_core::hooks::add_filter(&ctx, "wp_robots", "wp_robots_sensitive_page", 10, |c, v, _| wp_robots_sensitive_page(c, v));
        assert_eq!(get_wp_robots(&ctx), "<meta name='robots' content='noindex, nofollow, noarchive' />\n");
    }
}
