//! The rewrite API (wp-includes/rewrite.php) plus the rewrite halves of
//! `WP_Post_Type::add_rewrite_rules()` / `remove_rewrite_rules()` and
//! `WP_Taxonomy::add_rewrite_rules()` / `remove_rewrite_rules()`.

use crate::state::{update_wp_rewrite, with_wp_rewrite, wp_rewrite};
use crate::util::{Rules, addslashes, parse_str};
use rf_core::hooks::{apply_filters_str, did_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// `add_rewrite_rule( $regex, $query, $after )`.
pub fn add_rewrite_rule(ctx: &Ctx, regex: &str, query: &str, after: &str) {
    with_wp_rewrite(ctx, |r| {
        r.add_rule(regex, query, after);
    });
}

/// `add_rewrite_rule( $regex, array $query, $after )`.
pub fn add_rewrite_rule_array(ctx: &Ctx, regex: &str, query: &[(&str, &str)], after: &str) {
    with_wp_rewrite(ctx, |r| r.add_rule_array(regex, query, after));
}

/// `WP_Rewrite::add_external_rule()`.
pub fn add_external_rule(ctx: &Ctx, regex: &str, query: &str) {
    with_wp_rewrite(ctx, |r| r.add_external_rule(regex, query));
}

/// `add_rewrite_tag( $tag, $regex, $query )`: an empty `query` registers the query var
/// `trim( $tag, '%' )`.
pub fn add_rewrite_tag(ctx: &Ctx, tag: &str, regex: &str, query: &str) {
    if tag.len() < 3 || !tag.starts_with('%') || !tag.ends_with('%') {
        return;
    }
    let mut query = query.to_string();
    if query.is_empty() {
        let qv = tag.trim_matches('%').to_string();
        crate::wp::add_query_var(ctx, &qv);
        query = format!("{qv}=");
    }
    with_wp_rewrite(ctx, |r| r.add_rewrite_tag(tag, regex, &query));
}

/// `remove_rewrite_tag( $tag )`.
pub fn remove_rewrite_tag(ctx: &Ctx, tag: &str) {
    with_wp_rewrite(ctx, |r| r.remove_rewrite_tag(tag));
}

/// `add_permastruct( $name, $struct, $args )`.
pub fn add_permastruct(ctx: &Ctx, name: &str, struct_: &str, args: &Value) {
    with_wp_rewrite(ctx, |r| r.add_permastruct(name, struct_, args));
}

/// `remove_permastruct( $name )`.
pub fn remove_permastruct(ctx: &Ctx, name: &str) {
    with_wp_rewrite(ctx, |r| r.remove_permastruct(name));
}

/// `add_feed( $feedname, $callback )`: registers the feed name and the `do_feed_{$feedname}`
/// action (replacing the default callback with the same id). Returns the hook name.
pub fn add_feed(ctx: &Ctx, feedname: &str, callback_id: &str, callback: impl Fn(&Ctx, &[Value]) + Send + Sync + 'static) -> String {
    with_wp_rewrite(ctx, |r| {
        if !r.feeds.iter().any(|f| f == feedname) {
            r.feeds.push(feedname.to_string());
        }
    });
    let hook = format!("do_feed_{feedname}");
    rf_core::hooks::remove_filter(ctx, &hook, &hook, Some(10));
    rf_core::hooks::add_action(ctx, &hook, callback_id, 10, callback);
    hook
}

/// `add_rewrite_endpoint( $name, $places, $query_var )`. `query_var`: `None` = `true`
/// (the endpoint name), `Some("")` = `false`, `Some(qv)` = a custom query var.
pub fn add_rewrite_endpoint(ctx: &Ctx, name: &str, places: i64, query_var: Option<&str>) {
    let qv = with_wp_rewrite(ctx, |r| r.add_endpoint(name, places, query_var));
    if !qv.is_empty() {
        crate::wp::add_query_var(ctx, &qv);
    }
}

/// `flush_rewrite_rules( $hard )` / `WP_Rewrite::flush_rules()`. Before `wp_loaded` the
/// flush is deferred to that action, like WordPress. `.htaccess` / `web.config` are never
/// written (RustFolio serves its own routing).
pub fn flush_rewrite_rules(ctx: &Ctx, hard: bool) {
    if did_action(ctx, "wp_loaded") == 0 {
        rf_core::hooks::add_action(ctx, "wp_loaded", "WP_Rewrite::flush_rules", 10, |ctx, _| {
            flush_rewrite_rules(ctx, true);
        });
        return;
    }
    refresh_rewrite_rules(ctx);
    let _ = hard && rf_core::hooks::apply_filters_bool(ctx, "flush_rewrite_rules_hard", true, &[]);
}

/// `WP_Rewrite::refresh_rewrite_rules()`.
fn refresh_rewrite_rules(ctx: &Ctx) {
    let rules = update_wp_rewrite(ctx, |r| {
        r.rules = None;
        r.matches = "matches".into();
        r.rewrite_rules(ctx)
    });
    if did_action(ctx, "wp_loaded") == 0 {
        rf_core::hooks::add_action(ctx, "wp_loaded", "WP_Rewrite::flush_rules", 10, |ctx, _| {
            flush_rewrite_rules(ctx, true);
        });
    } else {
        // Without a permalink structure `rewrite_rules()` returns `$this->rules`, which
        // refresh_rewrite_rules() just set to '' (an empty string is stored, not an array).
        let value = if with_wp_rewrite(ctx, |r| r.using_permalinks()) {
            crate::util::rules_to_value(&rules)
        } else {
            Value::String(String::new())
        };
        let _ = rf_core::options::update_option(ctx, "rewrite_rules", value, None);
    }
}

/// `WP_Rewrite::wp_rewrite_rules()`: the rules stored in the `rewrite_rules` option,
/// regenerated (and stored once `wp_loaded` has fired) when empty.
pub fn wp_rewrite_rules(ctx: &Ctx) -> Rules {
    let stored = rf_core::options::get_option(ctx, "rewrite_rules");
    if truthy(&stored) {
        let rules = crate::util::rules_from_value(&stored);
        with_wp_rewrite(ctx, |r| r.rules = Some(rules.clone()));
        return rules;
    }
    refresh_rewrite_rules(ctx);
    wp_rewrite(ctx).rules.unwrap_or_default()
}

/// `$wp_rewrite->rewrite_rules()` on the request's rewrite object (does not touch the
/// option). Set `matches` first to get `$matches[N]` references (`'matches'`).
pub fn generate_rules(ctx: &Ctx, matches: &str) -> Rules {
    update_wp_rewrite(ctx, |r| {
        r.matches = matches.to_string();
        r.rewrite_rules(ctx)
    })
}

/// `$wp_rewrite->set_permalink_structure( $structure )`.
pub fn set_permalink_structure(ctx: &Ctx, structure: &str) -> RfResult<()> {
    let old = wp_rewrite(ctx).permalink_structure;
    if old != structure {
        rf_core::options::update_option(ctx, "permalink_structure", json!(structure), None)?;
        update_wp_rewrite(ctx, |r| r.init(ctx));
        rf_core::hooks::do_action(ctx, "permalink_structure_changed", &[json!(old), json!(structure)]);
    }
    Ok(())
}

/// `$wp_rewrite->set_category_base( $category_base )`.
pub fn set_category_base(ctx: &Ctx, base: &str) -> RfResult<()> {
    if rf_core::options::get_option_str(ctx, "category_base") != base {
        rf_core::options::update_option(ctx, "category_base", json!(base), None)?;
        update_wp_rewrite(ctx, |r| r.init(ctx));
    }
    Ok(())
}

/// `$wp_rewrite->set_tag_base( $tag_base )`.
pub fn set_tag_base(ctx: &Ctx, base: &str) -> RfResult<()> {
    if rf_core::options::get_option_str(ctx, "tag_base") != base {
        rf_core::options::update_option(ctx, "tag_base", json!(base), None)?;
        update_wp_rewrite(ctx, |r| r.init(ctx));
    }
    Ok(())
}

/// `_wp_filter_taxonomy_base( $base )`.
pub fn _wp_filter_taxonomy_base(base: &str) -> String {
    if base.is_empty() {
        return String::new();
    }
    let b = base.strip_prefix("/index.php/").unwrap_or(base);
    b.trim_matches('/').to_string()
}

fn is_admin(ctx: &Ctx) -> bool {
    ctx.is_admin()
}

/// `WP_Post_Type::add_rewrite_rules()`.
pub fn post_type_add_rewrite_rules(ctx: &Ctx, pt: &rf_models::PostType) {
    let qv = &pt.query_var;
    if *qv != Value::Bool(false) && !qv.is_null() && rf_models::post_types::is_post_type_object_viewable(ctx, pt) {
        crate::wp::add_query_var(ctx, &to_php_string(qv));
    }
    let permalinks = !rf_core::options::get_option_str(ctx, "permalink_structure").is_empty();
    if pt.rewrite == Value::Bool(false) || pt.rewrite.is_null() || !(is_admin(ctx) || permalinks) {
        return;
    }
    let rw = pt.rewrite.as_object().cloned().unwrap_or_default();
    let name = &pt.name;
    let qv_s = if truthy(qv) { to_php_string(qv) } else { String::new() };
    if pt.hierarchical {
        let q = if !qv_s.is_empty() { format!("{qv_s}=") } else { format!("post_type={name}&pagename=") };
        add_rewrite_tag(ctx, &format!("%{name}%"), "(.+?)", &q);
    } else {
        let q = if !qv_s.is_empty() { format!("{qv_s}=") } else { format!("post_type={name}&name=") };
        add_rewrite_tag(ctx, &format!("%{name}%"), "([^/]+)", &q);
    }
    let slug = rw.get("slug").map(to_php_string).unwrap_or_default();
    if truthy(&pt.has_archive) {
        let mut archive_slug = if pt.has_archive == Value::Bool(true) { slug.clone() } else { to_php_string(&pt.has_archive) };
        let r = wp_rewrite(ctx);
        if rw.get("with_front").is_some_and(truthy) {
            archive_slug = format!("{}{archive_slug}", r.front.get(1..).unwrap_or(""));
        } else {
            archive_slug = format!("{}{archive_slug}", r.root);
        }
        add_rewrite_rule(ctx, &format!("{archive_slug}/?$"), &format!("index.php?post_type={name}"), "top");
        if rw.get("feeds").is_some_and(truthy) && !r.feeds.is_empty() {
            let feeds = format!("({})", r.feeds.join("|").trim());
            add_rewrite_rule(
                ctx,
                &format!("{archive_slug}/feed/{feeds}/?$"),
                &format!("index.php?post_type={name}&feed=$matches[1]"),
                "top",
            );
            add_rewrite_rule(
                ctx,
                &format!("{archive_slug}/{feeds}/?$"),
                &format!("index.php?post_type={name}&feed=$matches[1]"),
                "top",
            );
        }
        if rw.get("pages").is_some_and(truthy) {
            add_rewrite_rule(
                ctx,
                &format!("{archive_slug}/{}/([0-9]{{1,}})/?$", r.pagination_base),
                &format!("index.php?post_type={name}&paged=$matches[1]"),
                "top",
            );
        }
    }
    let mut args = rw.clone();
    let feeds = rw.get("feeds").cloned().unwrap_or(Value::Null);
    args.insert("feed".into(), feeds);
    add_permastruct(ctx, name, &format!("{slug}/%{name}%"), &Value::Object(args));
}

/// `WP_Post_Type::remove_rewrite_rules()` (rewrite part).
pub fn post_type_remove_rewrite_rules(ctx: &Ctx, pt: &rf_models::PostType) {
    if pt.query_var != Value::Bool(false) {
        crate::wp::remove_query_var(ctx, &to_php_string(&pt.query_var));
    }
    if pt.rewrite != Value::Bool(false) {
        remove_rewrite_tag(ctx, &format!("%{}%", pt.name));
        remove_permastruct(ctx, &pt.name);
        let needle = format!("index.php?post_type={}", pt.name);
        with_wp_rewrite(ctx, |r| r.extra_rules_top.retain(|_, q| !q.contains(&needle)));
    }
}

/// `WP_Taxonomy::add_rewrite_rules()`.
pub fn taxonomy_add_rewrite_rules(ctx: &Ctx, t: &rf_models::Taxonomy) {
    let qv = &t.query_var;
    if *qv != Value::Bool(false) && !qv.is_null() {
        crate::wp::add_query_var(ctx, &to_php_string(qv));
    }
    let permalinks = !rf_core::options::get_option_str(ctx, "permalink_structure").is_empty();
    if t.rewrite == Value::Bool(false) || t.rewrite.is_null() || !(is_admin(ctx) || permalinks) {
        return;
    }
    let rw = t.rewrite.as_object().cloned().unwrap_or_default();
    let tag = if t.hierarchical && rw.get("hierarchical").is_some_and(truthy) { "(.+?)" } else { "([^/]+)" };
    let name = &t.name;
    let q = if truthy(qv) { format!("{}=", to_php_string(qv)) } else { format!("taxonomy={name}&term=") };
    add_rewrite_tag(ctx, &format!("%{name}%"), tag, &q);
    let slug = rw.get("slug").map(to_php_string).unwrap_or_default();
    add_permastruct(ctx, name, &format!("{slug}/%{name}%"), &Value::Object(rw));
}

/// `WP_Taxonomy::remove_rewrite_rules()`.
pub fn taxonomy_remove_rewrite_rules(ctx: &Ctx, t: &rf_models::Taxonomy) {
    if t.query_var != Value::Bool(false) {
        crate::wp::remove_query_var(ctx, &to_php_string(&t.query_var));
    }
    if t.rewrite != Value::Bool(false) {
        remove_rewrite_tag(ctx, &format!("%{}%", t.name));
        remove_permastruct(ctx, &t.name);
    }
}

/// `rest_api_register_rewrites()` + `$wp->add_query_var( 'rest_route' )` (`rest_api_init()`).
pub fn rest_api_register_rewrites(ctx: &Ctx) {
    let prefix = rf_core::links::rest_url_prefix(ctx);
    let index = wp_rewrite(ctx).index;
    add_rewrite_rule(ctx, &format!("^{prefix}/?$"), "index.php?rest_route=/", "top");
    add_rewrite_rule(ctx, &format!("^{prefix}/(.*)?"), "index.php?rest_route=/$matches[1]", "top");
    add_rewrite_rule(ctx, &format!("^{index}/{prefix}/?$"), "index.php?rest_route=/", "top");
    add_rewrite_rule(ctx, &format!("^{index}/{prefix}/(.*)?"), "index.php?rest_route=/$matches[1]", "top");
    crate::wp::add_query_var(ctx, "rest_route");
}

/// `WP_Sitemaps::register_rewrites()`.
pub fn sitemaps_register_rewrites(ctx: &Ctx) {
    add_rewrite_tag(ctx, "%sitemap%", "([^?]+)", "");
    add_rewrite_tag(ctx, "%sitemap-subtype%", "([^?]+)", "");
    add_rewrite_rule(ctx, "^wp-sitemap\\.xml$", "index.php?sitemap=index", "top");
    add_rewrite_tag(ctx, "%sitemap-stylesheet%", "([^?]+)", "");
    add_rewrite_rule(ctx, "^wp-sitemap\\.xsl$", "index.php?sitemap-stylesheet=sitemap", "top");
    add_rewrite_rule(ctx, "^wp-sitemap-index\\.xsl$", "index.php?sitemap-stylesheet=index", "top");
    add_rewrite_rule(
        ctx,
        "^wp-sitemap-([a-z]+?)-([a-z\\d_-]+?)-(\\d+?)\\.xml$",
        "index.php?sitemap=$matches[1]&sitemap-subtype=$matches[2]&paged=$matches[3]",
        "top",
    );
    add_rewrite_rule(ctx, "^wp-sitemap-([a-z]+?)-(\\d+?)\\.xml$", "index.php?sitemap=$matches[1]&paged=$matches[2]", "top");
}

/// `WP_MatchesMapRegex::apply( $subject, $matches )`: replaces `$matches[N]` with
/// `urlencode( $matches[N] )` (empty when the group is missing).
pub fn matches_map_regex_apply(subject: &str, matches: &[String]) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"\$matches\[[1-9]+[0-9]*\]").expect("static regex"));
    RE.replace_all(subject, |c: &regex::Captures| {
        let m = &c[0];
        let idx: usize = m[9..m.len() - 1].parse().unwrap_or(usize::MAX);
        matches.get(idx).map(|v| rf_core::util::urlencode(v)).unwrap_or_default()
    })
    .into_owned()
}

/// `wp_resolve_numeric_slug_conflicts( $query_vars )`.
pub fn wp_resolve_numeric_slug_conflicts(ctx: &Ctx, mut qv: Map<String, Value>) -> RfResult<Map<String, Value>> {
    let isset = |m: &Map<String, Value>, k: &str| m.get(k).is_some_and(|v| !v.is_null());
    if !isset(&qv, "year") && !isset(&qv, "monthnum") && !isset(&qv, "day") {
        return Ok(qv);
    }
    let ps = rf_core::options::get_option_str(ctx, "permalink_structure");
    let parts: Vec<&str> = ps.split('/').filter(|p| !p.is_empty() && *p != "0").collect();
    let Some(postname_index) = parts.iter().position(|p| *p == "%postname%") else { return Ok(qv) };
    let compare = if postname_index == 0 && (isset(&qv, "year") || isset(&qv, "monthnum")) {
        "year"
    } else if postname_index > 0
        && parts[postname_index - 1] == "%year%"
        && (isset(&qv, "monthnum") || isset(&qv, "day"))
    {
        "monthnum"
    } else if postname_index > 0 && parts[postname_index - 1] == "%monthnum%" && isset(&qv, "day") {
        "day"
    } else {
        ""
    };
    if compare.is_empty() {
        return Ok(qv);
    }
    let value = qv.get(compare).map(to_php_string).unwrap_or_default();
    let Some(post) = rf_models::posts::get_page_by_path(ctx, &value, &["post"])? else { return Ok(qv) };
    if let Some(m) = crate::preg::preg_match(r"^([0-9]{4})\-([0-9]{2})", &post.post_date)
        && isset(&qv, "year") && (compare == "monthnum" || compare == "day") {
            let qy = crate::util::intval(&qv["year"]);
            if qy != m[1].parse::<i64>().unwrap_or(0) {
                return Ok(qv);
            }
            if compare == "day" && isset(&qv, "monthnum") && crate::util::intval(&qv["monthnum"]) != m[2].parse::<i64>().unwrap_or(0)
            {
                return Ok(qv);
            }
        }
    let maybe_page = if compare == "year" && isset(&qv, "monthnum") {
        to_php_string(&qv["monthnum"])
    } else if compare == "monthnum" && isset(&qv, "day") {
        to_php_string(&qv["day"])
    } else {
        String::new()
    };
    let maybe_page = rf_core::php::intval(maybe_page.trim_matches('/'));
    let post_page_count = post.post_content.matches("<!--nextpage-->").count() as i64 + 1;
    if post_page_count == 1 && maybe_page != 0 {
        return Ok(qv);
    }
    if post_page_count > 1 && maybe_page > post_page_count {
        return Ok(qv);
    }
    qv.insert("page".into(), json!(maybe_page));
    qv.shift_remove("year");
    qv.shift_remove("monthnum");
    qv.shift_remove("day");
    qv.insert("name".into(), json!(post.post_name));
    Ok(qv)
}

/// `url_to_postid( $url )`.
pub fn url_to_postid(ctx: &Ctx, url: &str) -> RfResult<u64> {
    let url = apply_filters_str(ctx, "url_to_postid", url, &[]);
    let strip_www = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_string();
    let url_host = crate::util::parse_url(&url).and_then(|p| p.host).map(|h| strip_www(&h)).unwrap_or_default();
    let home = rf_core::links::home_url(ctx, "");
    let home_host = crate::util::parse_url(&home).and_then(|p| p.host).map(|h| strip_www(&h)).unwrap_or_default();
    if !url_host.is_empty() && url_host != home_host {
        return Ok(0);
    }
    if let Some(m) = crate::preg::preg_match(r"[?&](p|page_id|attachment_id)=(\d+)", &url) {
        let id = rf_core::php::intval(&m[2]).max(0) as u64;
        if id > 0 {
            return Ok(id);
        }
    }
    let url = url.split('#').next().unwrap_or("").to_string();
    let url = url.split('?').next().unwrap_or("").to_string();
    let scheme = crate::util::parse_url(&home).and_then(|p| p.scheme);
    let mut url = rf_core::links::set_url_scheme(ctx, &url, scheme.as_deref());
    if home.contains("://www.") && !url.contains("://www.") {
        url = url.replace("://", "://www.");
    }
    if !home.contains("://www.") {
        url = url.replace("://www.", "://");
    }
    if url.trim_matches('/') == home && rf_core::options::get_option_str(ctx, "show_on_front") == "page" {
        let pof = rf_core::php::intval(&rf_core::options::get_option_str(ctx, "page_on_front"));
        if pof > 0 && rf_models::posts::get_post(ctx, pof as u64)?.is_some() {
            return Ok(pof as u64);
        }
    }
    let rewrite = wp_rewrite_rules(ctx);
    if rewrite.is_empty() {
        return Ok(0);
    }
    let r = wp_rewrite(ctx);
    if !r.using_index_permalinks() {
        url = url.replace(&format!("{}/", r.index), "");
    }
    let home_slash = rf_core::links::home_url(ctx, "/");
    if rf_core::util::trailingslashit(&url).contains(&home_slash) {
        url = url.replace(&home, "");
    } else {
        let hp = crate::util::parse_url(&home_slash).and_then(|p| p.path).unwrap_or_default();
        let re = format!("^{}", crate::preg::preg_quote(&hp, Some('#')));
        url = crate::preg::preg_replace(&re, "", &rf_core::util::trailingslashit(&url));
    }
    let url = url.trim_matches('/').to_string();
    let request = url.clone();
    let mut post_type_query_vars: Map<String, Value> = Map::new();
    for t in rf_models::post_types::get_post_types_objects(ctx, &Value::Null, "and") {
        if truthy(&t.query_var) {
            post_type_query_vars.insert(to_php_string(&t.query_var), json!(t.name));
        }
    }
    let public_qv = crate::state::wp(ctx).public_query_vars;
    let mut request_match = request.clone();
    for (m, query) in &rewrite {
        if !url.is_empty() && url != request && m.starts_with(&url) {
            request_match = format!("{url}/{request}");
        }
        let Some(matches) = crate::preg::preg_match(&format!("^{m}"), &request_match) else { continue };
        if r.use_verbose_page_rules
            && let Some(vm) = crate::preg::preg_match(r"pagename=\$matches\[([0-9]+)\]", query) {
                let idx: usize = vm[1].parse().unwrap_or(0);
                let path = matches.get(idx).cloned().unwrap_or_default();
                let Some(page) = rf_models::posts::get_page_by_path(ctx, &path, &["page"])? else { continue };
                if let Some(so) = rf_models::post_types::get_post_status_object(ctx, &page.post_status)
                    && !so.public && !so.protected && !so.private && so.exclude_from_search {
                        continue;
                    }
            }
        let q = crate::preg::preg_replace(r"^.+\?", "", query);
        let q = addslashes(&matches_map_regex_apply(&q, &matches));
        let parsed = parse_str(&q);
        let mut qv: Map<String, Value> = Map::new();
        for (key, value) in parsed {
            if public_qv.contains(&key) {
                qv.insert(key.clone(), value.clone());
                if let Some(pt) = post_type_query_vars.get(&key) {
                    qv.insert("post_type".into(), pt.clone());
                    qv.insert("name".into(), value);
                }
            }
        }
        let qv = wp_resolve_numeric_slug_conflicts(ctx, qv)?;
        return Ok(crate::query::singular_query(ctx, &qv).unwrap_or(0));
    }
    Ok(0)
}

#[allow(dead_code)]
/// `_post_format_request( $qvs )` (post-formats.php, hooked to `request`): maps a format
/// name to its term slug and restricts the query to the taxonomy's object types.
pub fn _post_format_request(ctx: &Ctx, qvs: Value) -> Value {
    let Value::Object(mut m) = qvs else { return qvs };
    let Some(pf) = m.get("post_format").cloned().filter(|v| !v.is_null()) else { return Value::Object(m) };
    let pf_s = to_php_string(&pf);
    if crate::util::is_scalar(&pf) && rf_models::posts::formats::get_post_format_slugs().contains(&pf_s.as_str()) {
        m.insert("post_format".into(), json!(format!("post-format-{pf_s}")));
    }
    if !ctx.is_admin() {
        let ot = rf_models::taxonomies::get_taxonomy(ctx, "post_format").map(|t| t.object_type.clone()).unwrap_or_default();
        m.insert("post_type".into(), json!(ot));
    }
    Value::Object(m)
}

/// `_post_format_link( $link, $term, $taxonomy )` (post-formats.php, hooked to `term_link`).
pub fn _post_format_link(ctx: &Ctx, link: &str, term_slug: &str, taxonomy: &str) -> String {
    if taxonomy != "post_format" {
        return link.to_string();
    }
    let short = term_slug.replace("post-format-", "");
    if with_wp_rewrite(ctx, |r| r.get_extra_permastruct(taxonomy)).is_some_and(|s| !s.is_empty()) {
        link.replace(&format!("/{term_slug}"), &format!("/{short}"))
    } else {
        let l = rf_core::util::remove_query_arg(&["post_format"], link);
        rf_core::util::add_query_arg(&[("post_format", Some(short.as_str()))], &l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_map() {
        let m = vec!["all".to_string(), "a b".to_string(), "".to_string()];
        assert_eq!(
            matches_map_regex_apply("index.php?name=$matches[1]&page=$matches[2]&x=$matches[3]", &m),
            "index.php?name=a+b&page=&x="
        );
    }

    #[test]
    fn taxonomy_base() {
        assert_eq!(_wp_filter_taxonomy_base("/index.php/topics/"), "topics");
        assert_eq!(_wp_filter_taxonomy_base("/topics"), "topics");
        assert_eq!(_wp_filter_taxonomy_base(""), "");
    }
}
