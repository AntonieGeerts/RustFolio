//! Core URL helpers: `home_url()`, `site_url()`, `admin_url()`, `includes_url()`,
//! `content_url()`, `plugins_url()`, `rest_url()`, `is_ssl()`, `set_url_scheme()`.
//! Filters match WordPress (`home_url`, `site_url`, `admin_url`, `includes_url`, ...).

use crate::app::Ctx;
use crate::hooks::apply_filters_str;
use crate::options::get_option_str;
use crate::json;

/// `is_ssl()`.
pub fn is_ssl(ctx: &Ctx) -> bool {
    ctx.req.https
}

/// `set_url_scheme( $url, $scheme )`. `scheme`: None (auto), "http", "https", "relative", "admin", "login", "rest".
pub fn set_url_scheme(ctx: &Ctx, url: &str, scheme: Option<&str>) -> String {
    let orig = scheme;
    let resolved = match scheme {
        None | Some("") => {
            if is_ssl(ctx) { "https" } else { "http" }
        }
        Some("admin" | "login" | "login_post" | "rpc") => {
            if is_ssl(ctx) || force_ssl_admin(ctx) { "https" } else { "http" }
        }
        Some(s @ ("http" | "https" | "relative")) => s,
        Some(_) => {
            if is_ssl(ctx) { "https" } else { "http" }
        }
    };
    let url = url.trim();
    let url = if url.starts_with("//") { format!("http:{url}") } else { url.to_string() };
    let out = if resolved == "relative" {
        // ltrim( preg_replace( '#^\w+://[^/]*#', '', $url ) )
        let stripped = match scheme_len(&url) {
            Some(n) => {
                let rest = &url[n..];
                rest.find('/').map_or(String::new(), |j| rest[j..].to_string())
            }
            None => url.clone(),
        };
        let stripped = stripped.trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_string();
        if stripped.starts_with('/') {
            format!("/{}", stripped.trim_start_matches(['/', ' ', '\t', '\n', '\r', '\0', '\x0B']))
        } else {
            stripped
        }
    } else {
        match scheme_len(&url) {
            Some(n) => format!("{resolved}://{}", &url[n..]),
            None => url,
        }
    };
    if !crate::hooks::has_filter(ctx, "set_url_scheme") {
        return out;
    }
    apply_filters_str(ctx, "set_url_scheme", out, &[json!(resolved), json!(orig)])
}

/// Length of a leading `\w+://` (scheme plus separator), if present.
fn scheme_len(url: &str) -> Option<usize> {
    let i = url.find("://")?;
    (i > 0 && url[..i].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(i + 3)
}

/// `force_ssl_admin()`: the `FORCE_SSL_ADMIN` constant, defaulting to true when `siteurl`
/// is https (`wp_ssl_constants()`).
pub fn force_ssl_admin(ctx: &Ctx) -> bool {
    if ctx.cfg().constant("FORCE_SSL_ADMIN").is_some() {
        return ctx.cfg().constant_bool("FORCE_SSL_ADMIN", false);
    }
    if let Some(v) = ctx.env().force_ssl_admin {
        return v;
    }
    let v = get_option_str(ctx, "siteurl").to_ascii_lowercase().starts_with("https://");
    ctx.env_mut().force_ssl_admin = Some(v);
    v
}

fn join(base: &str, path: &str) -> String {
    if path.is_empty() {
        base.to_string()
    } else {
        format!("{}/{}", base, path.trim_start_matches('/'))
    }
}

/// `get_home_url( null, $path, $scheme )` / `home_url()`.
pub fn home_url(ctx: &Ctx, path: &str) -> String {
    home_url_scheme(ctx, path, None)
}

pub fn home_url_scheme(ctx: &Ctx, path: &str, scheme: Option<&str>) -> String {
    let home = get_option_str(ctx, "home");
    let orig_scheme = scheme.map(str::to_string);
    let scheme = match scheme {
        Some(s @ ("http" | "https" | "relative")) => Some(s),
        _ => {
            if is_ssl(ctx) { Some("https") } else { url_scheme_of(&home) }
        }
    };
    let url = set_url_scheme(ctx, &home, scheme);
    let url = join(&url, path);
    apply_filters_str(ctx, "home_url", url, &[json!(path), json!(orig_scheme), json!(null)])
}

fn url_scheme_of(url: &str) -> Option<&'static str> {
    if url.starts_with("https://") {
        Some("https")
    } else if url.starts_with("http://") {
        Some("http")
    } else {
        None
    }
}

/// `site_url( $path, $scheme )`.
pub fn site_url(ctx: &Ctx, path: &str) -> String {
    site_url_scheme(ctx, path, None)
}

pub fn site_url_scheme(ctx: &Ctx, path: &str, scheme: Option<&str>) -> String {
    let siteurl = get_option_str(ctx, "siteurl");
    let url = set_url_scheme(ctx, &siteurl, scheme);
    let url = join(&url, path);
    apply_filters_str(ctx, "site_url", url, &[json!(path), json!(scheme), json!(null)])
}

/// `admin_url( $path )`.
pub fn admin_url(ctx: &Ctx, path: &str) -> String {
    admin_url_scheme(ctx, path, "admin")
}

pub fn admin_url_scheme(ctx: &Ctx, path: &str, scheme: &str) -> String {
    let url = site_url_scheme(ctx, "wp-admin/", Some(scheme));
    let url = if path.is_empty() { url } else { format!("{url}{}", path.trim_start_matches('/')) };
    apply_filters_str(ctx, "admin_url", url, &[json!(path), json!(null), json!(scheme)])
}

/// `includes_url( $path )`.
pub fn includes_url(ctx: &Ctx, path: &str) -> String {
    let url = site_url_scheme(ctx, "/wp-includes/", None);
    let url = if path.is_empty() { url } else { format!("{url}{}", path.trim_start_matches('/')) };
    apply_filters_str(ctx, "includes_url", url, &[json!(path), json!(null)])
}

/// `content_url( $path )`.
pub fn content_url(ctx: &Ctx, path: &str) -> String {
    let base = ctx
        .cfg()
        .constant("WP_CONTENT_URL")
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}/wp-content", get_option_str(ctx, "siteurl")));
    let url = set_url_scheme(ctx, &base, None);
    let url = join(&url, path);
    apply_filters_str(ctx, "content_url", url, &[json!(path)])
}

/// `plugins_url( $path, $plugin_slug_dir )` — `plugin_dir` is the plugin folder name ("" for root).
pub fn plugins_url(ctx: &Ctx, path: &str, plugin_dir: &str) -> String {
    let base = ctx
        .cfg()
        .constant("WP_PLUGIN_URL")
        .map(str::to_string)
        .unwrap_or_else(|| {
            let content = ctx
                .cfg()
                .constant("WP_CONTENT_URL")
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}/wp-content", get_option_str(ctx, "siteurl")));
            format!("{content}/plugins")
        });
    let mut url = set_url_scheme(ctx, &base, None);
    if !plugin_dir.is_empty() {
        url = format!("{url}/{}", plugin_dir.trim_matches('/'));
    }
    let url = join(&url, path);
    apply_filters_str(ctx, "plugins_url", url, &[json!(path), json!(plugin_dir)])
}

/// `rest_get_url_prefix()`.
pub fn rest_url_prefix(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "rest_url_prefix", "wp-json", &[])
}

/// `get_rest_url( null, $path )` / `rest_url()`.
pub fn rest_url(ctx: &Ctx, path: &str) -> String {
    let path = format!("/{}", if path.is_empty() { "/" } else { path }.trim_start_matches('/'));
    let structure = get_option_str(ctx, "permalink_structure");
    let mut url = if !structure.is_empty() {
        // `$wp_rewrite->using_index_permalinks()`
        let index = structure.trim_start_matches('/').starts_with("index.php");
        let prefix = rest_url_prefix(ctx);
        let p = if index { format!("index.php/{prefix}") } else { prefix };
        let mut u = home_url_scheme(ctx, &p, Some("rest"));
        u.push_str(&path);
        u
    } else {
        let mut u = crate::util::trailingslashit(&home_url_scheme(ctx, "", Some("rest")));
        if !u.ends_with("index.php") {
            u.push_str("index.php");
        }
        crate::util::add_query_arg(&[("rest_route", Some(&path))], &u)
    };
    if is_ssl(ctx) {
        let home = home_url(ctx, "");
        let host = home.split("://").nth(1).and_then(|r| r.split(['/', ':']).next()).unwrap_or("");
        let server = ctx.req.host.split(':').next().unwrap_or("");
        if !host.is_empty() && host == server {
            url = set_url_scheme(ctx, &url, Some("https"));
        }
    }
    if ctx.is_admin() && force_ssl_admin(ctx) {
        url = set_url_scheme(ctx, &url, Some("https"));
    }
    apply_filters_str(ctx, "rest_url", url, &[json!(path), json!(null), json!("rest")])
}

/// `wp_login_url( $redirect )`.
pub fn wp_login_url(ctx: &Ctx, redirect: &str, force_reauth: bool) -> String {
    let mut url = site_url_scheme(ctx, "wp-login.php", Some("login"));
    if !redirect.is_empty() {
        url = crate::util::add_query_arg(&[("redirect_to", Some(&crate::util::urlencode(redirect)))], &url);
    }
    if force_reauth {
        url = crate::util::add_query_arg(&[("reauth", Some("1"))], &url);
    }
    apply_filters_str(ctx, "login_url", url, &[json!(redirect), json!(force_reauth)])
}

/// The site's root path (`COOKIEPATH` basis), e.g. `/` or `/blog/`.
pub fn home_path(ctx: &Ctx) -> String {
    let home = home_url(ctx, "");
    let path = match home.find("://") {
        Some(i) => {
            let rest = &home[i + 3..];
            rest.find('/').map(|j| rest[j..].to_string()).unwrap_or_default()
        }
        None => String::new(),
    };
    crate::util::trailingslashit(&path)
}
