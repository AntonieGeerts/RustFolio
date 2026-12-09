//! `WP` (wp-includes/class-wp.php): query vars, request parsing, headers, `main()`.
//!
//! The request's `$wp` lives in [`crate::state`]; the free functions here ([`parse_request`],
//! [`send_headers`], [`handle_404`], [`main`] ...) operate on it. [`Wp`] methods that do not
//! touch hooks can also be used on standalone instances.

use crate::query::{QueryView, main_query};
use crate::state::{set_wp, with_wp, wp};
use crate::util::{addslashes, is_scalar, parse_str};
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action_ref, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// The default `WP::$public_query_vars`.
pub const PUBLIC_QUERY_VARS: &[&str] = &[
    "m", "p", "posts", "w", "cat", "withcomments", "withoutcomments", "s", "search", "exact", "sentence", "calendar",
    "page", "paged", "more", "tb", "pb", "author", "order", "orderby", "year", "monthnum", "day", "hour", "minute",
    "second", "name", "category_name", "tag", "feed", "author_name", "pagename", "page_id", "error", "attachment",
    "attachment_id", "subpost", "subpost_id", "preview", "robots", "favicon", "taxonomy", "term", "cpage", "post_type",
    "embed",
];

/// The default `WP::$private_query_vars`.
pub const PRIVATE_QUERY_VARS: &[&str] = &[
    "offset", "posts_per_page", "posts_per_archive_page", "showposts", "nopaging", "post_type", "post_status",
    "category__in", "category__not_in", "category__and", "tag__in", "tag__not_in", "tag__and", "tag_slug__in",
    "tag_slug__and", "tag_id", "post_mime_type", "perm", "comments_per_page", "post__in", "post__not_in", "post_parent",
    "post_parent__in", "post_parent__not_in", "title", "fields",
];

/// `WP`.
#[derive(Debug, Clone)]
pub struct Wp {
    pub public_query_vars: Vec<String>,
    pub private_query_vars: Vec<String>,
    pub extra_query_vars: Map<String, Value>,
    pub query_vars: Map<String, Value>,
    pub query_string: String,
    pub request: String,
    pub matched_rule: String,
    pub matched_query: String,
    pub did_permalink: bool,
}

impl Default for Wp {
    fn default() -> Self {
        Wp {
            public_query_vars: PUBLIC_QUERY_VARS.iter().map(|s| s.to_string()).collect(),
            private_query_vars: PRIVATE_QUERY_VARS.iter().map(|s| s.to_string()).collect(),
            extra_query_vars: Map::new(),
            query_vars: Map::new(),
            query_string: String::new(),
            request: String::new(),
            matched_rule: String::new(),
            matched_query: String::new(),
            did_permalink: false,
        }
    }
}

impl Wp {
    /// `WP::add_query_var( $qv )`.
    pub fn add_query_var(&mut self, qv: &str) {
        if !self.public_query_vars.iter().any(|v| v == qv) {
            self.public_query_vars.push(qv.to_string());
        }
    }

    /// `WP::remove_query_var( $name )`.
    pub fn remove_query_var(&mut self, name: &str) {
        self.public_query_vars.retain(|v| v != name);
    }

    /// `WP::set_query_var( $key, $value )`.
    pub fn set_query_var(&mut self, key: &str, value: Value) {
        self.query_vars.insert(key.to_string(), value);
    }

    /// The object as a PHP-like array (for hooks receiving `$wp`).
    pub fn to_value(&self) -> Value {
        json!({
            "public_query_vars": self.public_query_vars,
            "private_query_vars": self.private_query_vars,
            "extra_query_vars": Value::Object(self.extra_query_vars.clone()),
            "query_vars": Value::Object(self.query_vars.clone()),
            "query_string": self.query_string,
            "request": self.request,
            "matched_rule": self.matched_rule,
            "matched_query": self.matched_query,
            "did_permalink": self.did_permalink,
        })
    }

    /// Read back the mutable properties a hook may have changed on the PHP-like object.
    fn absorb(&mut self, v: &Value) {
        let Value::Object(m) = v else { return };
        if let Some(Value::Object(q)) = m.get("query_vars") {
            self.query_vars = q.clone();
        } else if let Some(Value::Array(a)) = m.get("query_vars") {
            self.query_vars = a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect();
        }
        if let Some(Value::Array(a)) = m.get("public_query_vars") {
            self.public_query_vars = a.iter().map(to_php_string).collect();
        }
        if let Some(Value::String(s)) = m.get("query_string") {
            self.query_string = s.clone();
        }
        if let Some(Value::String(s)) = m.get("matched_rule") {
            self.matched_rule = s.clone();
        }
        if let Some(Value::String(s)) = m.get("matched_query") {
            self.matched_query = s.clone();
        }
        if let Some(Value::String(s)) = m.get("request") {
            self.request = s.clone();
        }
    }
}

/// `$wp->add_query_var( $qv )` on the request's `$wp`.
pub fn add_query_var(ctx: &Ctx, qv: &str) {
    with_wp(ctx, |w| w.add_query_var(qv));
}

/// `$wp->remove_query_var( $name )` on the request's `$wp`.
pub fn remove_query_var(ctx: &Ctx, name: &str) {
    with_wp(ctx, |w| w.remove_query_var(name));
}

/// `$wp->set_query_var( $key, $value )` on the request's `$wp`.
pub fn set_query_var(ctx: &Ctx, key: &str, value: Value) {
    with_wp(ctx, |w| w.set_query_var(key, value));
}

/// `$wp->query_vars` of the request.
pub fn query_vars(ctx: &Ctx) -> Map<String, Value> {
    wp(ctx).query_vars
}

/// The server variables `WP::parse_request()` reads (`$_SERVER['REQUEST_URI']`,
/// `$_SERVER['PHP_SELF']`, `$_SERVER['PATH_INFO']`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerVars {
    pub request_uri: String,
    pub php_self: String,
    pub path_info: Option<String>,
}

#[derive(Default)]
struct ServerVarsOverride(Option<ServerVars>);

/// Override the server variables for this request (front controllers behind unusual
/// rewrites, tests).
pub fn set_server_vars(ctx: &Ctx, sv: ServerVars) {
    ctx.st::<ServerVarsOverride>().borrow_mut().0 = Some(sv);
}

/// The server variables of the current request. Without an override they are derived
/// like Apache + mod_rewrite would set them for WordPress' front controller: `PHP_SELF` is
/// `{home path}/index.php`, and for PATHINFO permalinks (`/index.php/foo/`) `PATH_INFO` is
/// the decoded remainder and `PHP_SELF` the decoded full path.
pub fn server_vars(ctx: &Ctx) -> ServerVars {
    if let Some(sv) = ctx.st::<ServerVarsOverride>().borrow().0.clone() {
        return sv;
    }
    let home = rf_core::links::home_url(ctx, "");
    let home_path = crate::util::parse_url(&home).and_then(|p| p.path).unwrap_or_default();
    let script = format!("{}/index.php", home_path.trim_end_matches('/'));
    let decoded = rf_core::util::rawurldecode(&ctx.req.path);
    let (php_self, path_info) = match decoded.strip_prefix(&script) {
        Some(rest) if rest.starts_with('/') => (decoded.clone(), Some(rest.to_string())),
        _ => (script.clone(), None),
    };
    ServerVars { request_uri: ctx.request_uri(), php_self, path_info }
}

fn empty_str(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// `WP::parse_request( $extra_query_vars )` on the request's `$wp`. `extra_query_vars` is a
/// PHP array (object) or query string. Returns `Ok(false)` when `do_parse_request` vetoed
/// parsing; `Err` is the `wp_die()` for a GET/POST variable mismatch.
pub fn parse_request(ctx: &Ctx, extra_query_vars: &Value) -> RfResult<bool> {
    let mut w = wp(ctx);
    let r = parse_request_on(ctx, &mut w, extra_query_vars);
    set_wp(ctx, w);
    r
}

fn parse_request_on(ctx: &Ctx, w: &mut Wp, extra_query_vars: &Value) -> RfResult<bool> {
    if has_filter(ctx, "do_parse_request")
        && !apply_filters_bool(ctx, "do_parse_request", true, &[w.to_value(), extra_query_vars.clone()])
    {
        return Ok(false);
    }
    w.query_vars = Map::new();
    let mut post_type_query_vars: Map<String, Value> = Map::new();
    match extra_query_vars {
        Value::Object(m) => w.extra_query_vars = m.clone(),
        Value::Array(a) => w.extra_query_vars = a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        v if truthy(v) => w.extra_query_vars = parse_str(&to_php_string(v)),
        _ => {}
    }

    let mut get: Map<String, Value> = ctx.req.get.as_object().cloned().unwrap_or_default();
    let post: Map<String, Value> = ctx.req.post.as_object().cloned().unwrap_or_default();
    let mut error: Option<String> = None;
    let mut perma_query_vars: Option<Map<String, Value>> = None;

    let rewrite = crate::api::wp_rewrite_rules(ctx);
    if !rewrite.is_empty() {
        let rw = crate::state::wp_rewrite(ctx);
        error = Some("404".into());
        w.did_permalink = true;
        let sv = server_vars(ctx);
        let pathinfo_raw = sv.path_info.clone().unwrap_or_default();
        let pathinfo = pathinfo_raw.split('?').next().unwrap_or("").replace('%', "%25");
        let mut req_uri = sv.request_uri.split('?').next().unwrap_or("").to_string();
        let mut self_ = sv.php_self.clone();
        let home = rf_core::links::home_url(ctx, "");
        let home_path = crate::util::parse_url(&home).and_then(|p| p.path);
        let mut home_path_regex = String::new();
        if let Some(hp) = home_path.filter(|h| !h.is_empty()) {
            let hp = hp.trim_matches('/');
            home_path_regex = format!("(?i)^{}", crate::preg::preg_quote(hp, Some('|')));
        }
        if !pathinfo.is_empty() {
            req_uri = req_uri.replace(&pathinfo, "");
        }
        let mut req_uri = req_uri.trim_matches('/').to_string();
        let mut pathinfo = pathinfo.trim_matches('/').to_string();
        self_ = self_.trim_matches('/').to_string();
        if !home_path_regex.is_empty() {
            req_uri = crate::preg::preg_replace(&home_path_regex, "", &req_uri).trim_matches('/').to_string();
            pathinfo = crate::preg::preg_replace(&home_path_regex, "", &pathinfo).trim_matches('/').to_string();
            self_ = crate::preg::preg_replace(&home_path_regex, "", &self_).trim_matches('/').to_string();
        }
        
        let requested_path = if !empty_str(&pathinfo) && !crate::preg::preg_test(&format!("^.*{}$", rw.index), &pathinfo) {
            pathinfo.clone()
        } else {
            if req_uri == rw.index {
                req_uri = String::new();
            }
            req_uri.clone()
        };
        let requested_file = req_uri.clone();
        w.request = requested_path.clone();

        let mut request_match = requested_path.clone();
        let mut query = String::new();
        let mut matches: Vec<String> = Vec::new();
        if empty_str(&request_match) {
            if let Some(q) = rewrite.get("$") {
                w.matched_rule = "$".into();
                query = q.clone();
                matches = vec![String::new()];
            }
        } else {
            for (m, q) in &rewrite {
                if !empty_str(&requested_file) && m.starts_with(&requested_file) && requested_file != requested_path {
                    request_match = format!("{requested_file}/{requested_path}");
                }
                let pat = format!("^{m}");
                let found = crate::preg::preg_match(&pat, &request_match)
                    .or_else(|| crate::preg::preg_match(&pat, &rf_core::util::urldecode(&request_match)));
                let Some(found) = found else { continue };
                if rw.use_verbose_page_rules
                    && let Some(vm) = crate::preg::preg_match(r"pagename=\$matches\[([0-9]+)\]", q) {
                        let idx: usize = vm[1].parse().unwrap_or(0);
                        let path = found.get(idx).cloned().unwrap_or_default();
                        let Some(page) = rf_models::posts::get_page_by_path(ctx, &path, &["page"])? else { continue };
                        let status = rf_models::post_types::get_post_status_object(ctx, &page.post_status);
                        if let Some(so) = status
                            && !so.public && !so.protected && !so.private && so.exclude_from_search {
                                continue;
                            }
                    }
                w.matched_rule = m.clone();
                query = q.clone();
                matches = found;
                break;
            }
        }
        if !w.matched_rule.is_empty() {
            let q = crate::preg::preg_replace(r"^.+\?", "", &query);
            let q = addslashes(&crate::api::matches_map_regex_apply(&q, &matches));
            w.matched_query = q.clone();
            perma_query_vars = Some(parse_str(&q));
            if error.as_deref() == Some("404") {
                error = None;
                get.shift_remove("error");
            }
        }
        if empty_str(&requested_path) || requested_file == self_ || sv.php_self.contains("wp-admin/") {
            error = None;
            get.shift_remove("error");
            if perma_query_vars.is_some() && sv.php_self.contains("wp-admin/") {
                perma_query_vars = None;
            }
            w.did_permalink = false;
        }
    }

    if has_filter(ctx, "query_vars") {
        let v = apply_filters(ctx, "query_vars", json!(w.public_query_vars), &[]);
        w.public_query_vars = match v {
            Value::Array(a) => a.iter().map(to_php_string).collect(),
            Value::Object(m) => m.values().map(to_php_string).collect(),
            _ => Vec::new(),
        };
    } else {
        rf_core::hooks::apply_filters(ctx, "query_vars", Value::Null, &[]);
    }

    for t in rf_models::post_types::get_post_types_objects(ctx, &Value::Null, "and") {
        if rf_models::post_types::is_post_type_object_viewable(ctx, t) && truthy(&t.query_var) {
            post_type_query_vars.insert(to_php_string(&t.query_var), json!(t.name));
        }
    }

    let isset = |m: &Map<String, Value>, k: &str| m.get(k).is_some_and(|v| !v.is_null());
    let public = w.public_query_vars.clone();
    for wpvar in &public {
        if isset(&w.extra_query_vars, wpvar) {
            let v = w.extra_query_vars[wpvar.as_str()].clone();
            w.query_vars.insert(wpvar.clone(), v);
        } else if isset(&get, wpvar) && isset(&post, wpvar) && get[wpvar.as_str()] != post[wpvar.as_str()] {
            return Err(rf_auth::die::wp_die(
                ctx,
                rf_l10n::__(ctx, "A variable mismatch has been detected.", "default"),
                &rf_l10n::__(ctx, "Sorry, you are not allowed to view this item.", "default"),
                rf_auth::die::DieArgs { response: Some(400), ..Default::default() },
            ));
        } else if isset(&post, wpvar) {
            w.query_vars.insert(wpvar.clone(), post[wpvar.as_str()].clone());
        } else if isset(&get, wpvar) {
            w.query_vars.insert(wpvar.clone(), get[wpvar.as_str()].clone());
        } else if let Some(pv) = perma_query_vars.as_ref().filter(|p| isset(p, wpvar)) {
            w.query_vars.insert(wpvar.clone(), pv[wpvar.as_str()].clone());
        }
        if let Some(v) = w.query_vars.get(wpvar.as_str()).cloned()
            && truthy(&v) {
                let nv = match v {
                    Value::Array(a) => Value::Array(
                        a.into_iter().map(|x| if is_scalar(&x) { Value::String(to_php_string(&x)) } else { x }).collect(),
                    ),
                    Value::Object(m) => Value::Object(
                        m.into_iter()
                            .map(|(k, x)| (k, if is_scalar(&x) { Value::String(to_php_string(&x)) } else { x }))
                            .collect(),
                    ),
                    other => Value::String(to_php_string(&other)),
                };
                w.query_vars.insert(wpvar.clone(), nv.clone());
                if let Some(pt) = post_type_query_vars.get(wpvar.as_str()) {
                    w.query_vars.insert("post_type".into(), pt.clone());
                    w.query_vars.insert("name".into(), nv);
                }
            }
    }

    for t in rf_models::taxonomies::get_taxonomies_objects(ctx, &Value::Null, "and") {
        if truthy(&t.query_var) {
            let qv = to_php_string(&t.query_var);
            if let Some(v) = w.query_vars.get(&qv).cloned().filter(|v| !v.is_null()) {
                let nv = match v {
                    Value::String(s) => Value::String(s.replace(' ', "+")),
                    Value::Array(a) => Value::Array(
                        a.into_iter()
                            .map(|x| match x {
                                Value::String(s) => Value::String(s.replace(' ', "+")),
                                o => o,
                            })
                            .collect(),
                    ),
                    o => o,
                };
                w.query_vars.insert(qv, nv);
            }
        }
    }

    if !ctx.is_admin() {
        for t in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"publicly_queryable": false}), "and") {
            if w.query_vars.get("taxonomy").is_some_and(|v| *v == Value::String(t.name.clone())) {
                w.query_vars.shift_remove("taxonomy");
                w.query_vars.shift_remove("term");
            }
        }
    }

    if let Some(pt) = w.query_vars.get("post_type").cloned().filter(|v| !v.is_null()) {
        let queryable = rf_models::post_types::get_post_types(ctx, &json!({"publicly_queryable": true}), "and");
        match pt {
            Value::Array(a) => {
                let kept: Vec<Value> = a.into_iter().filter(|x| queryable.contains(&to_php_string(x))).collect();
                w.query_vars.insert("post_type".into(), Value::Array(kept));
            }
            Value::Object(m) => {
                let kept: Map<String, Value> =
                    m.into_iter().filter(|(_, x)| queryable.contains(&to_php_string(x))).collect();
                w.query_vars.insert("post_type".into(), Value::Object(kept));
            }
            other => {
                let in_list = matches!(&other, Value::String(s) if queryable.contains(s));
                if !in_list {
                    w.query_vars.shift_remove("post_type");
                }
            }
        }
    }

    w.query_vars = crate::api::wp_resolve_numeric_slug_conflicts(ctx, std::mem::take(&mut w.query_vars))?;

    for var in w.private_query_vars.clone() {
        if isset(&w.extra_query_vars, &var) {
            let v = w.extra_query_vars[var.as_str()].clone();
            w.query_vars.insert(var, v);
        }
    }

    if let Some(e) = error {
        w.query_vars.insert("error".into(), json!(e));
    }

    let qv = apply_filters(ctx, "request", Value::Object(std::mem::take(&mut w.query_vars)), &[]);
    w.query_vars = match qv {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    };

    if has_filter(ctx, "parse_request") {
        set_wp(ctx, w.clone());
        let v = do_action_ref(ctx, "parse_request", w.to_value(), &[]);
        let mut cur = wp(ctx);
        cur.absorb(&v);
        *w = cur;
    } else {
        rf_core::hooks::do_action(ctx, "parse_request", &[]);
    }
    Ok(true)
}

/// `get_default_feed()`.
pub fn get_default_feed(ctx: &Ctx) -> String {
    let f = rf_core::hooks::apply_filters_str(ctx, "default_feed", "rss2", &[]);
    if f == "rss" { "rss2".into() } else { f }
}

/// `feed_content_type( $type )`.
pub fn feed_content_type(ctx: &Ctx, type_: &str) -> String {
    let t = if type_.is_empty() { get_default_feed(ctx) } else { type_.to_string() };
    let ct = match t.as_str() {
        "rss" | "rss2" => "application/rss+xml",
        "rss-http" => "text/xml",
        "atom" => "application/atom+xml",
        "rdf" => "application/rdf+xml",
        _ => "application/octet-stream",
    };
    rf_core::hooks::apply_filters_str(ctx, "feed_content_type", ct, &[json!(t)])
}

/// `get_bloginfo( 'pingback_url', 'display' )`.
pub fn pingback_url(ctx: &Ctx) -> String {
    let url = rf_core::links::site_url(ctx, "xmlrpc.php");
    rf_core::hooks::apply_filters_str(ctx, "bloginfo_url", url, &[json!("pingback_url")])
}

/// MySQL datetime → unix timestamp (UTC).
fn mysql_ts(s: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok().map(|d| d.and_utc().timestamp())
}

/// PHP `strtotime()` for HTTP dates (`D, d M Y H:i:s GMT` and RFC 2822 variants).
fn http_date_ts(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(d) = chrono::DateTime::parse_from_rfc2822(s) {
        return Some(d.timestamp());
    }
    let t = s.trim_end_matches(" GMT").trim_end_matches(" UTC");
    chrono::NaiveDateTime::parse_from_str(t, "%a, %d %b %Y %H:%M:%S").ok().map(|d| d.and_utc().timestamp())
}

/// `wp_get_nocache_headers()` as header-name/value pairs, including the trailing
/// `'Last-Modified' => false` entry that WordPress appends after the `nocache_headers`
/// filter (the rf-auth port drops it; the `wp_headers` filter must still see it).
fn nocache_header_values(ctx: &Ctx) -> Vec<(String, Value)> {
    let mut v: Vec<(String, Value)> = rf_auth::redirect::wp_get_nocache_headers(ctx)
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    v.push(("Last-Modified".into(), Value::Bool(false)));
    v
}

/// `WP::send_headers()`: computes the headers like WordPress and records them on the
/// context (`header()` semantics). A 304 / 403 / 500 / 502 / 503 status exits the request
/// (`Err(Halt)` with the pending headers and status).
pub fn send_headers(ctx: &Ctx) -> RfResult<()> {
    let w = wp(ctx);
    let mut headers: Vec<(String, Value)> = Vec::new();
    let set = |h: &mut Vec<(String, Value)>, k: &str, v: Value| {
        if let Some(e) = h.iter_mut().find(|(n, _)| n == k) {
            e.1 = v;
        } else {
            h.push((k.to_string(), v));
        }
    };
    let mut status: Option<i64> = None;
    let mut exit_required = false;
    let date_format = "%a, %d %b %Y %H:%M:%S";
    let qv = &w.query_vars;
    let q = |k: &str| qv.get(k).cloned().unwrap_or(Value::Null);
    if ctx.is_user_logged_in() {
        for (k, v) in nocache_header_values(ctx) {
            set(&mut headers, &k, v);
        }
    } else if truthy(&ctx.req.get.get("unapproved").cloned().unwrap_or(Value::Null))
        && truthy(&ctx.req.get.get("moderation-hash").cloned().unwrap_or(Value::Null))
    {
        let expires = 10 * 60;
        let t = chrono::DateTime::from_timestamp(ctx.time() + expires, 0).unwrap_or_default();
        set(&mut headers, "Expires", json!(t.format(date_format).to_string()));
        set(&mut headers, "Cache-Control", json!(format!("max-age={expires}, must-revalidate")));
    }
    let html_ct = || {
        format!(
            "{}; charset={}",
            rf_core::options::get_option_str(ctx, "html_type"),
            rf_core::options::get_option_str(ctx, "blog_charset")
        )
    };
    if truthy(&q("error")) {
        let st = rf_core::php::value_intval(&q("error"));
        status = Some(st);
        if st == 404 {
            if !ctx.is_user_logged_in() {
                for (k, v) in nocache_header_values(ctx) {
                    set(&mut headers, &k, v);
                }
            }
            set(&mut headers, "Content-Type", json!(html_ct()));
        } else if [403, 500, 502, 503].contains(&st) {
            exit_required = true;
        }
    } else if !truthy(&q("feed")) {
        set(&mut headers, "Content-Type", json!(html_ct()));
    } else {
        let feed = to_php_string(&q("feed"));
        let type_ = if feed == "feed" { get_default_feed(ctx) } else { feed.clone() };
        set(
            &mut headers,
            "Content-Type",
            json!(format!("{}; charset={}", feed_content_type(ctx, &type_), rf_core::options::get_option_str(ctx, "blog_charset"))),
        );
        let fmt = |d: Option<String>| -> String {
            d.and_then(|d| mysql_ts(&d))
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.format(date_format).to_string())
                .unwrap_or_default()
        };
        let lpm = rf_models::posts::get_lastpostmodified(ctx, "GMT", "any").ok().flatten();
        let mut wp_last_modified = if truthy(&q("withcomments"))
            || feed.contains("comments-")
            || (!truthy(&q("withoutcomments"))
                && (truthy(&q("p"))
                    || truthy(&q("name"))
                    || truthy(&q("page_id"))
                    || truthy(&q("pagename"))
                    || truthy(&q("attachment"))
                    || truthy(&q("attachment_id"))))
        {
            let post_m = fmt(lpm.clone());
            let lcm = rf_models::comments::get_lastcommentmodified(ctx, "GMT").ok().flatten();
            let comment_m = fmt(lcm);
            let pt = http_date_ts(&post_m).unwrap_or(0);
            let ct = http_date_ts(&comment_m).unwrap_or(0);
            if pt > ct { post_m } else { comment_m }
        } else {
            fmt(lpm)
        };
        if wp_last_modified.is_empty() {
            wp_last_modified = chrono::DateTime::from_timestamp(ctx.time(), 0).unwrap_or_default().format(date_format).to_string();
        }
        wp_last_modified.push_str(" GMT");
        let wp_etag = format!("\"{}\"", rf_core::util::md5_hex(wp_last_modified.as_bytes()));
        set(&mut headers, "Last-Modified", json!(wp_last_modified));
        set(&mut headers, "ETag", json!(wp_etag));
        let client_etag = ctx.req.header("if-none-match").unwrap_or("").to_string();
        let client_last_modified = ctx.req.header("if-modified-since").map(|s| s.trim().to_string()).unwrap_or_default();
        let client_ts: Option<i64> = if client_last_modified.is_empty() { Some(0) } else { http_date_ts(&client_last_modified) };
        let wp_ts = http_date_ts(&wp_last_modified).unwrap_or(0);
        let ge = client_ts.is_some_and(|c| c >= wp_ts);
        let cond = if !client_last_modified.is_empty() && !client_etag.is_empty() {
            ge && client_etag == wp_etag
        } else {
            ge || client_etag == wp_etag
        };
        if cond {
            status = Some(304);
            exit_required = true;
        }
    }

    let mq = main_query(ctx);
    if mq.is_singular() {
        let post = mq.post();
        if let Some(p) = &post {
            if rf_models::comments::pings_open(ctx, p.id).unwrap_or(false) {
                set(&mut headers, "X-Pingback", json!(pingback_url(ctx)));
            }
            if !p.post_password.is_empty() {
                for (k, v) in nocache_header_values(ctx) {
                    set(&mut headers, &k, v);
                }
            }
        }
    }

    let hv = Value::Object(headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let hv = if has_filter(ctx, "wp_headers") { apply_filters(ctx, "wp_headers", hv, &[w.to_value()]) } else { hv };
    let headers: Vec<(String, Value)> = match hv {
        Value::Object(m) => m.into_iter().collect(),
        _ => Vec::new(),
    };
    if let Some(s) = status.filter(|s| *s != 0) {
        ctx.status(s as u16);
    }
    for (name, val) in &headers {
        if name == "Last-Modified" && *val == Value::Bool(false) {
            ctx.remove_header("Last-Modified");
            continue;
        }
        ctx.header(name, &to_php_string(val));
    }
    if exit_required {
        ctx.exit(None);
        return ctx.check_exit();
    }
    if has_filter(ctx, "send_headers") {
        let v = do_action_ref(ctx, "send_headers", w.to_value(), &[]);
        with_wp(ctx, |cur| cur.absorb(&v));
    } else {
        rf_core::hooks::do_action(ctx, "send_headers", &[]);
    }
    ctx.check_exit()
}

/// `WP::build_query_string()`.
pub fn build_query_string(ctx: &Ctx) {
    let mut w = wp(ctx);
    let mut qs = String::new();
    for (k, v) in &w.query_vars {
        if *v == Value::String(String::new()) {
            continue;
        }
        if !qs.is_empty() {
            qs.push('&');
        }
        if !is_scalar(v) {
            continue;
        }
        qs.push_str(&format!("{k}={}", rf_core::util::rawurlencode(&to_php_string(v))));
    }
    w.query_string = qs;
    if has_filter(ctx, "query_string") {
        let f = rf_core::hooks::apply_filters_str(ctx, "query_string", w.query_string.clone(), &[]);
        w.query_string = f;
        w.query_vars = parse_str(&w.query_string);
    }
    set_wp(ctx, w);
}

/// The globals `WP::register_globals()` exports (`$query_string`, `$more`, `$single`,
/// `$authordata`; `$posts`/`$post`/`$request` belong to the main query).
#[derive(Debug, Clone, Default)]
pub struct RegisteredGlobals {
    pub query_vars: Map<String, Value>,
    pub query_string: String,
    pub more: bool,
    pub single: bool,
    pub authordata: Option<rf_models::User>,
}

/// `WP::register_globals()`: records the exported globals in the request state
/// (read them with [`registered_globals`]).
pub fn register_globals(ctx: &Ctx, query_vars: &Map<String, Value>) {
    let mq = main_query(ctx);
    let w = wp(ctx);
    let mut g = RegisteredGlobals { query_vars: query_vars.clone(), query_string: w.query_string, ..Default::default() };
    if mq.is_single() || mq.is_page() {
        g.more = true;
        g.single = true;
    }
    if mq.is_author() {
        g.authordata = rf_models::users::get_userdata(ctx, mq.queried_object_id()).ok().flatten();
    }
    *ctx.st::<RegisteredGlobals>().borrow_mut() = g;
}

/// The globals recorded by [`register_globals`].
pub fn registered_globals(ctx: &Ctx) -> RegisteredGlobals {
    ctx.st::<RegisteredGlobals>().borrow().clone()
}

/// `WP::init()` (`wp_get_current_user()`).
pub fn init(ctx: &Ctx) {
    let _ = ctx.current_user_id();
}

/// `is_user_member_of_blog( $user_id )` on a single site: the user exists and has a role
/// or capability on the site.
fn is_user_member_of_blog(ctx: &Ctx, user_id: u64) -> bool {
    let Ok(Some(_)) = rf_models::users::get_userdata(ctx, user_id) else { return false };
    let prefix = ctx.db().t("");
    let caps = rf_models::users::get_user_meta(ctx, user_id, &format!("{prefix}capabilities"), true);
    truthy(&caps)
}

/// `WP::handle_404()` against the main query ([`crate::query::main_query`]).
pub fn handle_404(ctx: &Ctx) {
    let mq = main_query(ctx);
    handle_404_with(ctx, mq.as_ref());
}

/// `WP::handle_404()` against an explicit query.
pub fn handle_404_with(ctx: &Ctx, q: &dyn QueryView) {
    // `false !== apply_filters( 'pre_handle_404', false, $wp_query )`: any other value
    // (including `null` / `0`) short-circuits.
    if apply_filters(ctx, "pre_handle_404", json!(false), &[]) != json!(false) {
        return;
    }
    if q.is_404() {
        return;
    }
    let w = wp(ctx);
    let mut set_404 = true;
    if ctx.is_admin() || q.is_robots() || q.is_favicon() || q.is_sitemap() || truthy(&q.get("sitemap-stylesheet")) {
        set_404 = false;
    } else if q.post_count() > 0 {
        let mut content_found = true;
        if q.is_singular() {
            let page = w.query_vars.get("page").cloned().unwrap_or(Value::Null);
            if let Some(post) = q.post()
                && truthy(&page) {
                    let next = "<!--nextpage-->";
                    if post.post_content.contains(next) {
                        let p = rf_core::php::intval(to_php_string(&page).trim_matches('/'));
                        content_found = p <= post.post_content.matches(next).count() as i64 + 1;
                    } else {
                        content_found = false;
                    }
                }
        }
        if q.is_posts_page() && w.query_vars.get("page").is_some_and(truthy) {
            content_found = false;
        }
        if content_found {
            set_404 = false;
        }
    } else if !q.is_paged() {
        let author = q.get("author");
        let author_s = to_php_string(&author);
        let author_ok = q.is_author()
            && rf_core::php::is_numeric(&author_s)
            && rf_core::php::floatval(&author_s) > 0.0
            && is_user_member_of_blog(ctx, rf_core::php::intval(&author_s) as u64);
        let obj = (q.is_tag() || q.is_category() || q.is_tax() || q.is_post_type_archive())
            && q.queried_object() != crate::query::QueriedObject::None;
        if author_ok || obj || q.is_home() || q.is_search() || q.is_feed() {
            set_404 = false;
        }
    }
    if set_404 {
        q.set_404();
        ctx.status(404);
        rf_auth::redirect::nocache_headers(ctx);
    } else {
        ctx.status(200);
    }
}

/// `WP::main( $query_args )`: `init()`, `parse_request()`, then (when parsed)
/// `build_query_string()`, `query_posts()` (the `query_posts` callback runs the main
/// `WP_Query` on the final query vars and should install it with
/// [`crate::query::set_main_query`] or the bridge), `handle_404()`, `register_globals()`;
/// then `send_headers()` and the `wp` action.
pub fn main(
    ctx: &Ctx,
    query_args: &Value,
    query_posts: impl FnOnce(&Ctx, &Map<String, Value>) -> RfResult<()>,
) -> RfResult<()> {
    init(ctx);
    let parsed = parse_request(ctx, query_args)?;
    if parsed {
        build_query_string(ctx);
        let qv = query_vars(ctx);
        query_posts(ctx, &qv)?;
        ctx.check_exit()?;
        handle_404(ctx);
        register_globals(ctx, &qv);
    }
    send_headers(ctx)?;
    do_wp_action(ctx);
    ctx.check_exit()
}

/// `do_action_ref_array( 'wp', array( &$this ) )`, the end of `WP::main()` (callbacks may
/// change the `WP` object).
pub fn do_wp_action(ctx: &Ctx) {
    if has_filter(ctx, "wp") {
        let v = do_action_ref(ctx, "wp", wp(ctx).to_value(), &[]);
        with_wp(ctx, |cur| cur.absorb(&v));
    } else {
        rf_core::hooks::do_action(ctx, "wp", &[]);
    }
}
