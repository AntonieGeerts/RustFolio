//! canonical.php: `redirect_canonical()`, `_remove_qs_args_if_not_in_url()`,
//! `strip_fragment_from_url()`, `redirect_guess_404_permalink()`,
//! `wp_redirect_admin_locations()`.
//!
//! [`redirect_canonical_with`] takes the query state as a [`QueryView`] and the request's
//! `$_GET`, so it can be driven by a plain [`crate::query::SimpleQuery`] in tests;
//! [`redirect_canonical`] uses the main query and the current request.

use crate::links::{
    PostArg, TermArg, get_attachment_link, get_author_posts_url, get_day_link, get_feed_link, get_month_link, get_permalink,
    get_post_comments_feed_link, get_term_link, get_year_link, ok_or_log, user_trailingslashit,
};
use crate::query::{QueriedObject, QueryView, main_query};
use rf_core::hooks::apply_filters;
use rf_core::links::home_url;
use rf_core::php::{intval, to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg, trailingslashit, untrailingslashit};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_formatting::url::ParsedUrl;
use std::sync::Arc;

/// A `get_sitemap_url( $name, $subtype_name, $page )` implementation (sitemaps owner).
pub type SitemapUrlFn = Arc<dyn Fn(&Ctx, &str, &str, i64) -> Option<String> + Send + Sync>;

/// Boot registry: the sitemaps owner's `get_sitemap_url()`. Without it a local port of
/// the core providers' URL scheme is used (see [`get_sitemap_url`]).
#[derive(Default, Clone)]
pub struct CanonicalBridges {
    pub get_sitemap_url: Option<SitemapUrlFn>,
}

/// `get_sitemap_url( $name, $subtype_name, $page )`.
///
/// Fallback (no [`CanonicalBridges`]): the core providers `posts` (public, viewable post
/// types except `attachment`, `wp_sitemaps_post_types` filter), `taxonomies` (public,
/// viewable taxonomies, `wp_sitemaps_taxonomies` filter) and `users`, registered only when
/// `blog_public` / `wp_sitemaps_enabled` allow and `wp_sitemaps_add_provider` does not
/// return a falsy value (the filter receives the provider *name* in place of the provider
/// object); `index` always resolves.
pub fn get_sitemap_url(ctx: &Ctx, name: &str, subtype_name: &str, page: i64) -> Option<String> {
    if let Some(f) = ctx.reg::<CanonicalBridges>().and_then(|b| b.get_sitemap_url.clone()) {
        return f(ctx, name, subtype_name, page);
    }
    let using = crate::state::with_wp_rewrite(ctx, |r| r.using_permalinks());
    if name == "index" {
        return Some(if using { home_url(ctx, "/wp-sitemap.xml") } else { home_url(ctx, "/?sitemap=index") });
    }
    let enabled = truthy(&rf_core::options::get_option(ctx, "blog_public"));
    if !truthy(&apply_filters(ctx, "wp_sitemaps_enabled", json!(enabled), &[])) {
        return None;
    }
    if !matches!(name, "posts" | "taxonomies" | "users") {
        return None;
    }
    // `WP_Sitemaps_Registry::add_provider()`: the provider can be vetoed.
    if !truthy(&apply_filters(ctx, "wp_sitemaps_add_provider", json!(name), &[json!(name)])) {
        return None;
    }
    // `get_object_subtypes()` of the provider (the filtered arrays are keyed by name).
    let keys = |v: Value| -> Vec<String> {
        match v {
            Value::Object(m) => m.keys().cloned().collect(),
            _ => Vec::new(),
        }
    };
    let subtypes: Vec<String> = match name {
        "posts" => {
            let types: Map<String, Value> = rf_models::post_types::get_post_types_objects(ctx, &json!({"public": true}), "and")
                .into_iter()
                .filter(|p| p.name != "attachment" && rf_models::post_types::is_post_type_object_viewable(ctx, p))
                .map(|p| (p.name.clone(), p.to_value()))
                .collect();
            keys(apply_filters(ctx, "wp_sitemaps_post_types", Value::Object(types), &[]))
        }
        "taxonomies" => {
            let taxes: Map<String, Value> = rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"public": true}), "and")
                .into_iter()
                .filter(|t| rf_models::taxonomies::is_taxonomy_viewable(ctx, &t.name))
                .map(|t| (t.name.clone(), rf_models::taxonomies::taxonomy_to_value(&t)))
                .collect();
            keys(apply_filters(ctx, "wp_sitemaps_taxonomies", Value::Object(taxes), &[]))
        }
        _ => Vec::new(),
    };
    if !subtype_name.is_empty() && !subtypes.iter().any(|s| s == subtype_name) {
        return None;
    }
    // `absint( $page )`, then pages below 1 become 1.
    let page = page.unsigned_abs();
    let page = if page == 0 { 1 } else { page };
    let mut params: Vec<(&str, String)> = vec![("sitemap", name.to_string())];
    if !subtype_name.is_empty() && subtype_name != "0" {
        params.push(("sitemap-subtype", subtype_name.to_string()));
    }
    params.push(("paged", page.to_string()));
    let basename = if using {
        format!("/wp-sitemap-{}.xml", params.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("-"))
    } else {
        let q: Vec<String> =
            params.iter().map(|(k, v)| format!("{}={}", rf_core::util::urlencode(k), rf_core::util::urlencode(v))).collect();
        format!("/?{}", q.join("&"))
    };
    Some(home_url(ctx, &basename))
}

/// `wp_registration_url()`.
pub fn wp_registration_url(ctx: &Ctx) -> String {
    let u = rf_core::links::site_url_scheme(ctx, "wp-login.php?action=register", Some("login"));
    rf_core::hooks::apply_filters_str(ctx, "register_url", u, &[])
}

/// `_remove_qs_args_if_not_in_url( $query_string, $args_to_check, $url )`.
pub fn _remove_qs_args_if_not_in_url(query_string: &str, args_to_check: &[&str], url: &str) -> String {
    let parsed = rf_formatting::url::parse_url(url);
    match parsed.and_then(|p| p.query).filter(|q| !q.is_empty()) {
        Some(q) => {
            let pq = crate::util::parse_str(&q);
            let mut qs = query_string.to_string();
            for qv in args_to_check {
                if !pq.get(*qv).is_some_and(|v| !v.is_null()) {
                    qs = remove_query_arg(&[qv], &qs);
                }
            }
            qs
        }
        None => remove_query_arg(args_to_check, query_string),
    }
}

/// `strip_fragment_from_url( $url )`.
pub fn strip_fragment_from_url(url: &str) -> String {
    let Some(p) = rf_formatting::url::wp_parse_url(url) else { return url.to_string() };
    let Some(host) = p.host.filter(|h| !h.is_empty()) else { return url.to_string() };
    let mut out = String::new();
    if let Some(s) = p.scheme.filter(|s| !s.is_empty()) {
        out.push_str(&s);
        out.push(':');
    }
    out.push_str("//");
    out.push_str(&host);
    if let Some(port) = p.port.filter(|p| *p != 0) {
        out.push_str(&format!(":{port}"));
    }
    if let Some(path) = p.path.filter(|s| !s.is_empty() && s != "0") {
        out.push_str(&path);
    }
    if let Some(q) = p.query.filter(|s| !s.is_empty() && s != "0") {
        out.push('?');
        out.push_str(&q);
    }
    out
}

fn qv(q: &dyn QueryView, k: &str) -> Value {
    q.get(k)
}

fn qv_int(q: &dyn QueryView, k: &str) -> i64 {
    value_intval(&q.get(k))
}

fn qv_str(q: &dyn QueryView, k: &str) -> String {
    to_php_string(&q.get(k))
}

/// `redirect_guess_404_permalink()` against the main query.
pub fn redirect_guess_404_permalink(ctx: &Ctx) -> Option<String> {
    let q = main_query(ctx);
    redirect_guess_404_permalink_with(ctx, q.as_ref())
}

/// `redirect_guess_404_permalink()` against an explicit query (`false` → `None`).
pub fn redirect_guess_404_permalink_with(ctx: &Ctx, q: &dyn QueryView) -> Option<String> {
    if apply_filters(ctx, "do_redirect_guess_404_permalink", json!(true), &[]) == json!(false) {
        return None;
    }
    let pre = apply_filters(ctx, "pre_redirect_guess_404_permalink", Value::Null, &[]);
    if !pre.is_null() {
        return if truthy(&pre) { Some(to_php_string(&pre)) } else { None };
    }
    if !truthy(&qv(q, "name")) {
        return None;
    }
    let esc = rf_models::posts::esc_sql;
    let statuses: Vec<String> = rf_models::post_types::get_post_stati(ctx, &Value::Null, "and")
        .into_iter()
        .filter(|s| rf_models::post_types::is_post_status_viewable(ctx, s))
        .collect();
    let types: Vec<String> = rf_models::post_types::get_post_types(ctx, &json!({"exclude_from_search": false}), "and")
        .into_iter()
        .filter(|t| rf_models::post_types::is_post_type_viewable(ctx, t))
        .collect();
    let strict = truthy(&apply_filters(ctx, "strict_redirect_guess_404_permalink", json!(false), &[]));
    let name = qv_str(q, "name");
    let mut wh = if strict {
        format!("post_name = '{}'", esc(&name))
    } else {
        let like = name.replace('\\', "\\\\").replace('_', "\\_").replace('%', "\\%");
        format!("post_name LIKE '{}%'", esc(&like))
    };
    match qv(q, "post_type") {
        Value::Array(a) if !a.is_empty() => {
            let pts: Vec<String> = a.iter().map(to_php_string).filter(|t| types.contains(t)).collect();
            if pts.is_empty() {
                return None;
            }
            let l: Vec<String> = pts.iter().map(|t| esc(t)).collect();
            wh.push_str(&format!(" AND post_type IN ('{}')", l.join("', '")));
        }
        v if truthy(&v) => {
            let pt = to_php_string(&v);
            if !types.contains(&pt) {
                return None;
            }
            wh.push_str(&format!(" AND post_type = '{}'", esc(&pt)));
        }
        _ => {
            let l: Vec<String> = types.iter().map(|t| esc(t)).collect();
            wh.push_str(&format!(" AND post_type IN ('{}')", l.join("', '")));
        }
    }
    for (k, f) in [("year", "YEAR"), ("monthnum", "MONTH"), ("day", "DAYOFMONTH")] {
        if truthy(&qv(q, k)) {
            wh.push_str(&format!(" AND {f}(post_date) = {}", qv_int(q, k)));
        }
    }
    let sl: Vec<String> = statuses.iter().map(|s| esc(s)).collect();
    let sql = format!("SELECT ID FROM {} WHERE {wh} AND post_status IN ('{}')", ctx.db().posts(), sl.join("', '"));
    let post_id: u64 = ok_or_log(ctx.db().get_var(&sql, ())).and_then(|s| s.parse().ok()).unwrap_or(0);
    if post_id == 0 {
        return None;
    }
    if truthy(&qv(q, "feed")) {
        Some(get_post_comments_feed_link(ctx, post_id, &qv_str(q, "feed")))
    } else if qv_int(q, "page") > 1 {
        Some(
            trailingslashit(&get_permalink(ctx, PostArg::Id(post_id), false).unwrap_or_default())
                + &user_trailingslashit(ctx, &qv_str(q, "page"), "single_paged"),
        )
    } else {
        get_permalink(ctx, PostArg::Id(post_id), false)
    }
}

#[derive(Default, Clone, Debug)]
struct Parts {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
    query: String,
}

impl Parts {
    fn from(p: ParsedUrl) -> Parts {
        Parts {
            scheme: p.scheme.unwrap_or_default(),
            host: p.host.unwrap_or_default(),
            port: p.port,
            path: p.path.unwrap_or_default(),
            query: p.query.unwrap_or_default(),
        }
    }
}

/// `redirect_canonical( $requested_url, $do_redirect )` for the current request and main
/// query. With `do_redirect` a redirect is issued (`Err(Halt)`) and `Ok(None)` returned
/// otherwise; without it the redirect URL (if any) is returned.
pub fn redirect_canonical(ctx: &Ctx, requested_url: Option<&str>, do_redirect: bool) -> RfResult<Option<String>> {
    let q = main_query(ctx);
    let get = ctx.req.get.as_object().cloned().unwrap_or_default();
    redirect_canonical_with(ctx, q.as_ref(), &get, requested_url, do_redirect)
}

fn rtrim_chars(s: &str, chars: &str) -> String {
    s.trim_end_matches(|c| chars.contains(c)).to_string()
}

fn get_nonempty(get: &Map<String, Value>, k: &str) -> bool {
    get.get(k).is_some_and(truthy)
}

/// `redirect_canonical()` against an explicit query state and `$_GET`.
pub fn redirect_canonical_with(
    ctx: &Ctx,
    q: &dyn QueryView,
    get: &Map<String, Value>,
    requested_url: Option<&str>,
    do_redirect: bool,
) -> RfResult<Option<String>> {
    let method = ctx.req.method.to_uppercase();
    if !method.is_empty() && method != "GET" && method != "HEAD" {
        return Ok(None);
    }
    if q.is_preview() && truthy(&qv(q, "p")) {
        let p = qv_int(q, "p").max(0) as u64;
        if ok_or_log(rf_models::posts::get_post_status(ctx, p)).as_deref() == Some("publish") {
            let ok = get.contains_key("preview_id")
                && get.get("preview_nonce").is_some()
                && rf_auth::nonces::wp_verify_nonce(
                    ctx,
                    &get.get("preview_nonce").map(to_php_string).unwrap_or_default(),
                    &format!("post_preview_{}", get.get("preview_id").map(value_intval).unwrap_or(0)),
                )
                .is_some_and(|r| r > 0);
            if !ok {
                q.set_preview(false);
            }
        }
    }
    if q.is_admin() || ctx.is_admin() || q.is_search() || q.is_preview() || q.is_trackback() || q.is_favicon() {
        return Ok(None);
    }
    let requested_url = match requested_url.filter(|u| !u.is_empty()) {
        Some(u) => u.to_string(),
        None => {
            if ctx.req.host.is_empty() {
                return Ok(None);
            }
            let scheme = if rf_core::links::is_ssl(ctx) { "https://" } else { "http://" };
            format!("{scheme}{}{}", ctx.req.host, crate::wp::server_vars(ctx).request_uri)
        }
    };
    let Some(original) = rf_formatting::url::parse_url(&requested_url) else { return Ok(None) };
    let original = Parts::from(original);
    let mut redirect = original.clone();
    let mut redirect_url: Option<String> = None;
    let mut redirect_obj: Option<rf_models::Post> = None;
    let rw = crate::state::wp_rewrite(ctx);

    redirect.path = crate::preg::preg_replace("(?i)(%C2%A0)+$", "", &redirect.path);
    if truthy(&qv(q, "preview")) {
        redirect.query = remove_query_arg(&["preview"], &redirect.query);
    }
    let mut post_id = qv_int(q, "p");
    if q.is_feed() && post_id != 0 {
        let u = get_post_comments_feed_link(ctx, post_id.max(0) as u64, &qv_str(q, "feed"));
        redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(post_id.max(0) as u64));
        if !u.is_empty() {
            redirect.query = _remove_qs_args_if_not_in_url(
                &redirect.query,
                &["p", "page_id", "attachment_id", "pagename", "name", "post_type", "feed"],
                &u,
            );
            redirect.path = rf_formatting::url::parse_url(&u).and_then(|p| p.path).unwrap_or_default();
            redirect_url = Some(u);
        }
    }
    if q.is_singular() && q.post_count() < 1 && post_id != 0 {
        let row = ok_or_log(ctx.db().get_row(
            &format!("SELECT post_type, post_parent FROM {} WHERE ID = {}", ctx.db().posts(), post_id),
            (),
        ));
        if let Some(row) = row {
            if row.s("post_type") == "revision" && row.u64("post_parent") > 0 {
                post_id = row.u64("post_parent") as i64;
            }
            let u = get_permalink(ctx, PostArg::Id(post_id.max(0) as u64), false);
            redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(post_id.max(0) as u64));
            if let Some(u) = u.filter(|u| !u.is_empty()) {
                redirect.query = _remove_qs_args_if_not_in_url(
                    &redirect.query,
                    &["p", "page_id", "attachment_id", "pagename", "name", "post_type"],
                    &u,
                );
                redirect_url = Some(u);
            } else {
                redirect_url = None;
            }
        }
    }

    if q.is_404() {
        let pid = qv_int(q, "p").max(qv_int(q, "page_id")).max(qv_int(q, "attachment_id"));
        let redirect_post = if pid > 0 { crate::links::resolve_post(ctx, PostArg::Id(pid as u64)) } else { None };
        if let Some(rp) = redirect_post {
            let public = rf_models::post_types::get_post_type_object(ctx, &rp.post_type).is_some_and(|p| p.public);
            if public && rp.post_status != "auto-draft" {
                let u = get_permalink(ctx, PostArg::Post(&rp), false).unwrap_or_default();
                redirect.query = _remove_qs_args_if_not_in_url(
                    &redirect.query,
                    &["p", "page_id", "attachment_id", "pagename", "name", "post_type"],
                    &u,
                );
                redirect_url = Some(u).filter(|u| !u.is_empty());
                redirect_obj = Some(rp);
            }
        }
        let (year, month, day) = (qv_int(q, "year"), qv_int(q, "monthnum"), qv_int(q, "day"));
        if year != 0 && month != 0 && day != 0 {
            let date = format!("{year:04}-{month:02}-{day:02}");
            if !rf_models::posts::time::wp_checkdate(ctx, &month.to_string(), &day.to_string(), &year.to_string(), &date) {
                let u = get_month_link(ctx, year, month);
                redirect.query = _remove_qs_args_if_not_in_url(&redirect.query, &["year", "monthnum", "day"], &u);
                redirect_url = Some(u);
            }
        } else if year != 0 && month != 0 && month > 12 {
            let u = get_year_link(ctx, year);
            redirect.query = _remove_qs_args_if_not_in_url(&redirect.query, &["year", "monthnum"], &u);
            redirect_url = Some(u);
        }
        if truthy(&qv(q, "page")) {
            let mut pid = 0u64;
            if let QueriedObject::Post(p) = q.queried_object() {
                pid = p.id;
            } else if let Some(p) = q.post() {
                pid = p.id;
            }
            if pid > 0 {
                redirect_url = get_permalink(ctx, PostArg::Id(pid), false);
                redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(pid));
                redirect.path = rtrim_chars(&redirect.path, &format!("{}/", qv_int(q, "page")));
                redirect.query = remove_query_arg(&["page"], &redirect.query);
            }
        }
        if redirect_url.as_deref().is_none_or(|u| u.is_empty()) {
            redirect_url = redirect_guess_404_permalink_with(ctx, q);
            if let Some(u) = &redirect_url {
                redirect.query = _remove_qs_args_if_not_in_url(
                    &redirect.query,
                    &["page", "feed", "p", "page_id", "attachment_id", "pagename", "name", "post_type"],
                    u,
                );
            }
        }
    } else if rw.using_permalinks() {
        let wp_qv_keys: Vec<String> = crate::state::wp(ctx).query_vars.keys().cloned().collect();
        let has_url = |u: &Option<String>| u.as_deref().is_some_and(|u| !u.is_empty());
        if q.is_attachment() && wp_qv_keys.iter().all(|k| k == "attachment" || k == "attachment_id") && !has_url(&redirect_url) {
            if get_nonempty(get, "attachment_id") {
                let aid = qv_int(q, "attachment_id").max(0) as u64;
                let u = get_attachment_link(ctx, PostArg::Id(aid), false);
                redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(aid));
                if !u.is_empty() {
                    redirect.query = remove_query_arg(&["attachment_id"], &redirect.query);
                }
                redirect_url = Some(u);
            } else {
                redirect_url = Some(get_attachment_link(ctx, PostArg::Current, false));
                redirect_obj = crate::query::current_post(ctx);
            }
        } else if q.is_single() && get_nonempty(get, "p") && !has_url(&redirect_url) {
            let p = qv_int(q, "p").max(0) as u64;
            redirect_url = get_permalink(ctx, PostArg::Id(p), false);
            redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(p));
            if has_url(&redirect_url) {
                redirect.query = remove_query_arg(&["p", "post_type"], &redirect.query);
            }
        } else if q.is_single() && get_nonempty(get, "name") && !has_url(&redirect_url) {
            let id = q.queried_object_id();
            redirect_url = get_permalink(ctx, PostArg::Id(id), false);
            redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(id));
            if has_url(&redirect_url) {
                redirect.query = remove_query_arg(&["name"], &redirect.query);
            }
        } else if q.is_page() && get_nonempty(get, "page_id") && !has_url(&redirect_url) {
            let id = qv_int(q, "page_id").max(0) as u64;
            redirect_url = get_permalink(ctx, PostArg::Id(id), false);
            redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(id));
            if has_url(&redirect_url) {
                redirect.query = remove_query_arg(&["page_id"], &redirect.query);
            }
        } else if q.is_page()
            && !q.is_feed()
            && !has_url(&redirect_url)
            && rf_core::options::get_option_str(ctx, "show_on_front") == "page"
            && q.queried_object_id() as i64 == intval(&rf_core::options::get_option_str(ctx, "page_on_front"))
        {
            redirect_url = Some(home_url(ctx, "/"));
        } else if q.is_home()
            && get_nonempty(get, "page_id")
            && !has_url(&redirect_url)
            && rf_core::options::get_option_str(ctx, "show_on_front") == "page"
            && qv_int(q, "page_id") == intval(&rf_core::options::get_option_str(ctx, "page_for_posts"))
        {
            let pfp = intval(&rf_core::options::get_option_str(ctx, "page_for_posts")).max(0) as u64;
            redirect_url = get_permalink(ctx, PostArg::Id(pfp), false);
            redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(pfp));
            if has_url(&redirect_url) {
                redirect.query = remove_query_arg(&["page_id"], &redirect.query);
            }
        } else if get_nonempty(get, "m") && (q.is_year() || q.is_month() || q.is_day()) {
            let m = qv_str(q, "m");
            let sub = |a: usize, b: usize| intval(m.get(a..b).unwrap_or(""));
            redirect_url = match m.len() {
                4 => Some(get_year_link(ctx, intval(&m))),
                6 => Some(get_month_link(ctx, sub(0, 4), sub(4, 6))),
                8 => Some(get_day_link(ctx, sub(0, 4), sub(4, 6), sub(6, 8))),
                _ => None,
            };
            if has_url(&redirect_url) {
                redirect.query = remove_query_arg(&["m"], &redirect.query);
            }
        } else if q.is_date() {
            let (year, month, day) = (qv_int(q, "year"), qv_int(q, "monthnum"), qv_int(q, "day"));
            if q.is_day() && year != 0 && month != 0 && get_nonempty(get, "day") {
                redirect_url = Some(get_day_link(ctx, year, month, day));
                redirect.query = remove_query_arg(&["year", "monthnum", "day"], &redirect.query);
            } else if q.is_month() && year != 0 && get_nonempty(get, "monthnum") {
                redirect_url = Some(get_month_link(ctx, year, month));
                redirect.query = remove_query_arg(&["year", "monthnum"], &redirect.query);
            } else if q.is_year() && get_nonempty(get, "year") {
                redirect_url = Some(get_year_link(ctx, year));
                redirect.query = remove_query_arg(&["year"], &redirect.query);
            }
        } else if q.is_author()
            && get_nonempty(get, "author")
            && matches!(get.get("author"), Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        {
            let aid = qv_int(q, "author").max(0) as u64;
            if let Some(author) = ok_or_log(rf_models::users::get_userdata(ctx, aid)) {
                let has_posts = ok_or_log(ctx.db().get_var(
                    &format!(
                        "SELECT ID FROM {p} WHERE {p}.post_author = {} AND {p}.post_status = 'publish' LIMIT 1",
                        author.id,
                        p = ctx.db().posts()
                    ),
                    (),
                ))
                .is_some_and(|v| truthy(&json!(v)));
                if has_posts {
                    redirect_url = Some(get_author_posts_url(ctx, author.id as i64, &author.user_nicename));
                    redirect.query = remove_query_arg(&["author"], &redirect.query);
                }
            }
        } else if q.is_category() || q.is_tag() || q.is_tax() {
            let term_count = q.queried_terms_count();
            if let QueriedObject::Term(obj) = q.queried_object()
                && term_count <= 1 && obj.term_id > 0
                    && let Some(tax_url) = get_term_link(ctx, TermArg::Id(obj.term_id), &obj.taxonomy)
                        && !redirect.query.is_empty() {
                            let mut qv_remove: Vec<String> = vec!["term".into(), "taxonomy".into()];
                            if q.is_category() {
                                qv_remove.push("category_name".into());
                                qv_remove.push("cat".into());
                            } else if q.is_tag() {
                                qv_remove.push("tag".into());
                                qv_remove.push("tag_id".into());
                            } else if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &obj.taxonomy)
                                && t.query_var != Value::Bool(false) {
                                    qv_remove.push(to_php_string(&t.query_var));
                                }
                            let rewrite_vars: Vec<String> = q.query().keys().filter(|k| !get.contains_key(*k)).cloned().collect();
                            if rewrite_vars.is_empty() {
                                let refs: Vec<&str> = qv_remove.iter().map(|s| s.as_str()).collect();
                                redirect.query = remove_query_arg(&refs, &redirect.query);
                                let tu = rf_formatting::url::parse_url(&tax_url).unwrap_or_default();
                                match tu.query.filter(|s| !s.is_empty()) {
                                    Some(tq) => {
                                        let qvs = crate::util::parse_str(&tq);
                                        let pairs: Vec<(&str, Option<Value>)> =
                                            qvs.iter().map(|(k, v)| (k.as_str(), Some(v.clone()))).collect();
                                        redirect.query = rf_core::util::add_query_arg_values(&pairs, &redirect.query);
                                    }
                                    None => redirect.path = tu.path.unwrap_or_default(),
                                }
                            }
                            // else: PHP checks `isset( $rewrite_vars[ $_qv ] )` on a list,
                            // which never matches; nothing is removed.
                        }
        } else if q.is_single() && rw.permalink_structure.contains("%category%") {
            let cn = qv_str(q, "category_name");
            if truthy(&json!(cn)) {
                let cat = ok_or_log(rf_models::terms::get_category_by_path(ctx, &cn, true));
                let qid = q.queried_object_id();
                let ok = cat.as_ref().is_some_and(|c| {
                    ok_or_log(rf_models::terms::has_term(ctx, &[json!(c.term_id)], "category", qid))
                });
                if !ok {
                    redirect_url = get_permalink(ctx, PostArg::Id(qid), false);
                    redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(qid));
                }
            }
        }

        if q.is_singular() && truthy(&qv(q, "page")) {
            let page = qv_int(q, "page");
            if !has_url(&redirect_url) {
                let id = q.queried_object_id();
                redirect_url = get_permalink(ctx, PostArg::Id(id), false);
                redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(id));
            }
            if page > 1 {
                let mut u = trailingslashit(redirect_url.as_deref().unwrap_or(""));
                if q.is_front_page() {
                    u.push_str(&user_trailingslashit(ctx, &format!("{}/{page}", rw.pagination_base), "paged"));
                } else {
                    u.push_str(&user_trailingslashit(ctx, &page.to_string(), "single_paged"));
                }
                redirect_url = Some(u);
            }
            redirect.query = remove_query_arg(&["page"], &redirect.query);
        }

        if truthy(&qv(q, "sitemap")) {
            redirect_url = get_sitemap_url(ctx, &qv_str(q, "sitemap"), &qv_str(q, "sitemap-subtype"), qv_int(q, "paged"));
            redirect.query = remove_query_arg(&["sitemap", "sitemap-subtype", "paged"], &redirect.query);
        } else if truthy(&qv(q, "paged")) || q.is_feed() || truthy(&qv(q, "cpage")) {
            let paged = qv_int(q, "paged");
            let feed = qv_str(q, "feed");
            let cpage = qv_int(q, "cpage");
            let pb = crate::preg::preg_quote(&rw.pagination_base, None);
            let cpb = crate::preg::preg_quote(&rw.comments_pagination_base, None);
            let re1 = format!("/{pb}/?[0-9]+?(/+)?$");
            let re2 = "/(comments/?)?(feed|rss2?|rdf|atom)(/+)?$".to_string();
            let re2r = "/(comments/?)?(feed|rss2?|rdf|atom)(/+|$)";
            let re3 = format!("/{cpb}-[0-9]+(/+)?$");
            let re3r = format!("/{cpb}-[0-9]+?(/+)?$");
            let mut guard = 0;
            while (crate::preg::preg_test(&re1, &redirect.path)
                || crate::preg::preg_test(&re2, &redirect.path)
                || crate::preg::preg_test(&re3, &redirect.path))
                && guard < 100
            {
                guard += 1;
                redirect.path = crate::preg::preg_replace(&re1, "/", &redirect.path);
                redirect.path = crate::preg::preg_replace(re2r, "/", &redirect.path);
                redirect.path = crate::preg::preg_replace(&re3r, "/", &redirect.path);
            }
            let mut addl_path = String::new();
            let default_feed = crate::wp::get_default_feed(ctx);
            if q.is_feed() && rw.feeds.contains(&feed) {
                if !q.is_singular() && truthy(&qv(q, "withcomments")) {
                    addl_path.push_str("comments/");
                }
                let format = if (default_feed == "rss" && feed == "feed") || feed == "rss" {
                    if default_feed == "rss2" { String::new() } else { "rss2".into() }
                } else if default_feed == feed || feed == "feed" {
                    String::new()
                } else {
                    feed.clone()
                };
                addl_path.push_str(&user_trailingslashit(ctx, &format!("feed/{format}"), "feed"));
                redirect.query = remove_query_arg(&["feed"], &redirect.query);
            } else if q.is_feed() && feed == "old" {
                let base = rf_formatting::url::wp_basename(&redirect.path, "");
                let target = match base.as_str() {
                    "wp-atom.php" => Some("atom".to_string()),
                    "wp-commentsrss2.php" => Some("comments_rss2".to_string()),
                    "wp-feed.php" => Some(default_feed.clone()),
                    "wp-rdf.php" => Some("rdf".to_string()),
                    "wp-rss.php" | "wp-rss2.php" => Some("rss2".to_string()),
                    _ => None,
                };
                if let Some(t) = target {
                    let u = get_feed_link(ctx, &t);
                    rf_auth::redirect::wp_redirect(ctx, &u, 301)?;
                    ctx.exit(None);
                    ctx.check_exit()?;
                    return Ok(None);
                }
            }
            if paged > 0 {
                redirect.query = remove_query_arg(&["paged"], &redirect.query);
                if !q.is_feed() {
                    if !q.is_single() {
                        if !addl_path.is_empty() {
                            addl_path = trailingslashit(&addl_path);
                        }
                        if paged > 1 {
                            addl_path.push_str(&user_trailingslashit(ctx, &format!("{}/{paged}", rw.pagination_base), "paged"));
                        }
                    }
                } else if paged > 1 {
                    redirect.query = add_query_arg(&[("paged", Some(&paged.to_string()))], &redirect.query);
                }
            }
            let dcp = rf_core::options::get_option_str(ctx, "default_comments_page");
            if truthy(&rf_core::options::get_option(ctx, "page_comments"))
                && ((dcp == "newest" && cpage > 0) || (dcp != "newest" && cpage > 1))
            {
                if !addl_path.is_empty() {
                    addl_path = trailingslashit(&addl_path);
                }
                addl_path.push_str(&user_trailingslashit(
                    ctx,
                    &format!("{}-{cpage}", rw.comments_pagination_base),
                    "commentpaged",
                ));
                redirect.query = remove_query_arg(&["cpage"], &redirect.query);
            }
            let idx = crate::preg::preg_quote(&rw.index, Some('|'));
            redirect.path = crate::preg::preg_replace(&format!("/{idx}/?$"), "/", &redirect.path);
            redirect.path = user_trailingslashit(ctx, &redirect.path, "");
            if !addl_path.is_empty() && rw.using_index_permalinks() && !redirect.path.contains(&format!("/{}/", rw.index)) {
                redirect.path = format!("{}{}/", trailingslashit(&redirect.path), rw.index);
            }
            if !addl_path.is_empty() {
                redirect.path = trailingslashit(&redirect.path) + &addl_path;
            }
            redirect_url = Some(format!("{}://{}{}", redirect.scheme, redirect.host, redirect.path));
        }

        if rf_formatting::url::wp_basename(&redirect.path, "") == "wp-register.php" {
            let u = wp_registration_url(ctx);
            rf_auth::redirect::wp_redirect(ctx, &u, 301)?;
            ctx.exit(None);
            ctx.check_exit()?;
            return Ok(None);
        }
    }

    let mut is_attachment_redirect = false;
    if q.is_attachment() && !truthy(&rf_core::options::get_option(ctx, "wp_attachment_pages_enabled")) {
        let aid = qv_int(q, "attachment_id").max(0) as u64;
        let ap = crate::links::resolve_post(ctx, PostArg::Id(aid));
        let parent = ap.as_ref().map(|p| p.post_parent).unwrap_or(0);
        let au = match &ap {
            Some(p) => ok_or_log(rf_models::attachments::wp_get_attachment_url(ctx, p.id)),
            None => None,
        };
        if au != redirect_url {
            if parent > 0 {
                redirect_obj = crate::links::resolve_post(ctx, PostArg::Id(parent));
            }
            redirect_url = au;
        }
        is_attachment_redirect = true;
    }

    redirect.query = crate::preg::preg_replace(r"^\??&*?", "", &redirect.query);
    let has = |u: &Option<String>| u.as_deref().is_some_and(|u| !u.is_empty() && u != "0");
    if has(&redirect_url) && !redirect.query.is_empty() {
        let mut parsed_query = crate::util::parse_str(&redirect.query);
        let ru = redirect_url.clone().unwrap_or_default();
        let rp = Parts::from(rf_formatting::url::parse_url(&ru).unwrap_or_default());
        if parsed_query.get("name").is_some_and(truthy) && !rp.query.is_empty() {
            let prq = crate::util::parse_str(&rp.query);
            if !prq.get("name").is_some_and(truthy) {
                parsed_query.shift_remove("name");
            }
        }
        let pairs: Vec<(String, Value)> = parsed_query
            .into_iter()
            .map(|(k, v)| (rf_core::util::rawurlencode(&k), rf_formatting::text::rawurlencode_deep(&v)))
            .collect();
        let refs: Vec<(&str, Option<Value>)> = pairs.iter().map(|(k, v)| (k.as_str(), Some(v.clone()))).collect();
        redirect_url = Some(rf_core::util::add_query_arg_values(&refs, &ru));
    }
    if has(&redirect_url) {
        redirect = Parts::from(rf_formatting::url::parse_url(redirect_url.as_deref().unwrap_or("")).unwrap_or_default());
    }
    let user_home = rf_formatting::url::parse_url(&home_url(ctx, "")).unwrap_or_default();
    if let Some(h) = user_home.host.clone().filter(|h| !h.is_empty()) {
        redirect.host = h;
    }
    let user_home_path = user_home.path.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "/".into());
    redirect.port = user_home.port.filter(|p| *p != 0);

    let idx = crate::preg::preg_quote(&rw.index, Some('|'));
    redirect.path = crate::preg::preg_replace(&format!("/{idx}/*?$"), "/", &redirect.path);
    let punct = [
        " ", "%20", "!", "%21", "\"", "%22", "'", "%27", "(", "%28", ")", "%29", ",", "%2C", ".", "%2E", ";", "%3B", "{",
        "%7B", "}", "%7D", "%E2%80%9C", "%E2%80%9D",
    ]
    .iter()
    .map(|s| crate::preg::preg_quote(s, None))
    .collect::<Vec<_>>()
    .join("|");
    redirect.path = crate::preg::preg_replace(&format!("({punct})+$"), "", &redirect.path);
    if !redirect.query.is_empty() {
        redirect.query = crate::preg::preg_replace(&format!("((^|&)(p|page_id|cat|tag)=[^&]*?)({punct})+$"), "$1", &redirect.query);
        redirect.query = crate::preg::preg_replace("(^|&)(p|page_id|cat|tag)=?(&|$)", "&", &redirect.query)
            .trim_matches('&')
            .to_string();
        redirect.query = crate::preg::preg_replace("(^|&)feed=rss(&|$)", "${1}feed=rss2$2", &redirect.query);
        redirect.query = crate::preg::preg_replace(r"^\??&*?", "", &redirect.query);
    }
    if !rw.using_index_permalinks() {
        redirect.path = redirect.path.replace(&format!("/{}/", rw.index), "/");
    }
    if rw.using_permalinks()
        && !is_attachment_redirect
        && !q.is_404()
        && (!q.is_front_page() || (q.is_front_page() && qv_int(q, "paged") > 1))
    {
        let mut ts_type = "";
        if qv_int(q, "paged") > 0 {
            ts_type = "paged";
        } else {
            let checks: [(&str, bool); 7] = [
                ("single", q.is_single()),
                ("category", q.is_category()),
                ("page", q.is_page()),
                ("day", q.is_day()),
                ("month", q.is_month()),
                ("year", q.is_year()),
                ("home", q.is_home()),
            ];
            if let Some((t, _)) = checks.iter().find(|(_, b)| *b) {
                ts_type = t;
            }
        }
        redirect.path = user_trailingslashit(ctx, &redirect.path, ts_type);
    } else if q.is_front_page() {
        redirect.path = trailingslashit(&redirect.path);
    }
    if q.is_robots() || truthy(&qv(q, "sitemap")) || truthy(&qv(q, "sitemap-stylesheet")) {
        redirect.path = untrailingslashit(&redirect.path);
    }
    if redirect.path.contains("//") {
        redirect.path = crate::preg::preg_replace("/+", "/", &redirect.path);
    }
    if trailingslashit(&redirect.path) == trailingslashit(&user_home_path) {
        redirect.path = trailingslashit(&redirect.path);
    }
    let ohl = original.host.to_lowercase();
    let rhl = redirect.host.to_lowercase();
    if ohl == rhl || (format!("www.{ohl}") != rhl && format!("www.{rhl}") != ohl) {
        redirect.host = original.host.clone();
    }
    let mut compare_original = vec![original.host.clone(), original.path.clone()];
    if let Some(p) = original.port.filter(|p| *p != 0) {
        compare_original.push(p.to_string());
    }
    if !original.query.is_empty() && original.query != "0" {
        compare_original.push(original.query.clone());
    }
    let mut compare_redirect = vec![redirect.host.clone(), redirect.path.clone()];
    if let Some(p) = redirect.port.filter(|p| *p != 0) {
        compare_redirect.push(p.to_string());
    }
    if !redirect.query.is_empty() && redirect.query != "0" {
        compare_redirect.push(redirect.query.clone());
    }
    if compare_original != compare_redirect {
        let mut u = format!("{}://{}", redirect.scheme, redirect.host);
        if let Some(p) = redirect.port.filter(|p| *p != 0) {
            u.push_str(&format!(":{p}"));
        }
        u.push_str(&redirect.path);
        if !redirect.query.is_empty() && redirect.query != "0" {
            u.push('?');
            u.push_str(&redirect.query);
        }
        redirect_url = Some(u);
    }
    let Some(mut redirect_url) = redirect_url.filter(|u| !u.is_empty() && u != "0" && *u != requested_url) else {
        return Ok(None);
    };
    let mut requested_url = requested_url;
    if requested_url.contains('%') {
        let re = regex::Regex::new("%[a-fA-F0-9][a-fA-F0-9]").expect("static regex");
        requested_url = re.replace_all(&requested_url, |c: &regex::Captures| c[0].to_lowercase()).into_owned();
    }
    let mut url_v = json!(redirect_url);
    if let Some(obj) = &redirect_obj {
        let status = ok_or_log(rf_models::posts::get_post_status_of(ctx, obj));
        let private = rf_models::post_types::get_post_status_object(ctx, &status).is_some_and(|s| s.private);
        let readable = private && rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(obj.id)]);
        if !readable && !ok_or_log(rf_models::posts::is_post_publicly_viewable(ctx, obj.id)) {
            url_v = json!(false);
        }
    }
    let url_v = apply_filters(ctx, "redirect_canonical", url_v, &[json!(requested_url)]);
    if !truthy(&url_v) {
        return Ok(None);
    }
    redirect_url = to_php_string(&url_v);
    if strip_fragment_from_url(&redirect_url) == strip_fragment_from_url(&requested_url) {
        return Ok(None);
    }
    if do_redirect {
        if redirect_canonical_with(ctx, q, get, Some(&redirect_url), false)?.is_none() {
            rf_auth::redirect::wp_redirect(ctx, &redirect_url, 301)?;
            ctx.exit(None);
            ctx.check_exit()?;
        }
        return Ok(None);
    }
    Ok(Some(redirect_url))
}

/// `wp_redirect_admin_locations()` (hooked to `template_redirect` at priority 1000).
pub fn wp_redirect_admin_locations(ctx: &Ctx) -> RfResult<()> {
    let using = crate::state::with_wp_rewrite(ctx, |r| r.using_permalinks());
    if !(main_query(ctx).is_404() && using) {
        return Ok(());
    }
    let uri = untrailingslashit(&crate::wp::server_vars(ctx).request_uri);
    let rel = |p: &str| rf_core::links::home_url_scheme(ctx, p, Some("relative"));
    let srel = |p: &str| rf_core::links::site_url_scheme(ctx, p, Some("relative"));
    let admins = [rel("wp-admin"), rel("dashboard"), rel("admin"), srel("dashboard"), srel("admin")];
    if admins.contains(&uri) {
        rf_auth::redirect::wp_redirect(ctx, &rf_core::links::admin_url(ctx, ""), 302)?;
        ctx.exit(None);
        return ctx.check_exit();
    }
    let logins = [rel("wp-login.php"), rel("login.php"), rel("login"), srel("login")];
    if logins.contains(&uri) {
        rf_auth::redirect::wp_redirect(ctx, &rf_core::links::wp_login_url(ctx, "", false), 302)?;
        ctx.exit(None);
        return ctx.check_exit();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_fragment() {
        assert_eq!(strip_fragment_from_url("http://a.b:8/x?y=1#frag"), "http://a.b:8/x?y=1");
        assert_eq!(strip_fragment_from_url("/rel#x"), "/rel#x");
    }

    #[test]
    fn remove_qs_args() {
        assert_eq!(_remove_qs_args_if_not_in_url("p=1&x=2", &["p"], "http://h/?p=3"), "p=1&x=2");
        assert_eq!(_remove_qs_args_if_not_in_url("p=1&x=2", &["p"], "http://h/slug/"), "x=2");
    }

    #[test]
    fn rtrim_list() {
        assert_eq!(rtrim_chars("/hello-world/2/", "2/"), "/hello-world");
    }
}
