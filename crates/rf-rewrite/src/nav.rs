//! Navigation from link-template.php: adjacent / boundary posts and their links,
//! `get_pagenum_link()`, posts and comments pagination links, the navigation blocks
//! (`get_the_post_navigation()` ...), `_navigation_markup()` and `paginate_links()`
//! (general-template.php).
//!
//! Functions whose PHP versions echo return the echoed string. Functions that take a PHP
//! `$args` array take a `&Value` object.

use crate::links::{PostArg, get_permalink, ok_or_log, user_trailingslashit};
use crate::query::{current_post, get_query_var, get_query_var_int, main_query};
use crate::util::{amp_encode_label, str_replace_arr};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::links::home_url;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, trailingslashit, untrailingslashit, wp_parse_args};
use rf_core::{Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_models::Post;

fn rw<R>(ctx: &Ctx, f: impl FnOnce(&mut crate::rewrite::WpRewrite) -> R) -> R {
    crate::state::with_wp_rewrite(ctx, f)
}

/// `$excluded_terms` normalisation of `get_adjacent_post()`: a comma (or `' and '`)
/// separated string or an array → integer list (as a PHP array value).
fn excluded_terms_value(excluded: &Value) -> Value {
    match excluded {
        Value::String(s) if truthy(excluded) => {
            let parts: Vec<&str> = if s.contains(" and ") { s.split(" and ").collect() } else { s.split(',').collect() };
            Value::Array(parts.iter().map(|p| json!(rf_core::php::intval(p.trim_start()))).collect())
        }
        other => other.clone(),
    }
}

fn value_int_list(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a.iter().map(value_intval).collect(),
        Value::Object(m) => m.values().map(value_intval).collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::String(s) if s.is_empty() => Vec::new(),
        o => vec![value_intval(o)],
    }
}

/// `wp_get_object_terms( $post_id, $taxonomy, array( 'fields' => 'ids' ) )` (`WP_Error` or a
/// database error → `None`).
fn object_term_ids(ctx: &Ctx, post_id: u64, taxonomy: &str) -> Option<Vec<u64>> {
    match rf_models::terms::wp_get_object_terms(ctx, &[post_id], &[taxonomy], &json!({"fields": "ids"})) {
        Ok(Ok(rf_models::terms::TermsResult::Ids(ids))) => Some(ids),
        Ok(Ok(rf_models::terms::TermsResult::Terms(t))) => Some(t.iter().map(|t| t.term_id).collect()),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!(error = %e, "rf-rewrite: database error");
            None
        }
    }
}

/// `get_previous_post( $in_same_term, $excluded_terms, $taxonomy )`.
pub fn get_previous_post(ctx: &Ctx, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> Option<Post> {
    get_adjacent_post(ctx, in_same_term, excluded_terms, true, taxonomy)
}

/// `get_next_post( $in_same_term, $excluded_terms, $taxonomy )`.
pub fn get_next_post(ctx: &Ctx, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> Option<Post> {
    get_adjacent_post(ctx, in_same_term, excluded_terms, false, taxonomy)
}

/// `get_adjacent_post( $in_same_term, $excluded_terms, $previous, $taxonomy )` relative to
/// the global post. `null` and `''` results are both `None`.
pub fn get_adjacent_post(
    ctx: &Ctx,
    in_same_term: bool,
    excluded_terms: &Value,
    previous: bool,
    taxonomy: &str,
) -> Option<Post> {
    let post = current_post(ctx)?;
    if !rf_models::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return None;
    }
    let db = ctx.db();
    let mut join = String::new();
    let mut where_ = String::new();
    let adjacent = if previous { "previous" } else { "next" };
    let excluded = excluded_terms_value(excluded_terms);
    let excluded = apply_filters(ctx, &format!("get_{adjacent}_post_excluded_terms"), excluded, &[]);
    let excluded_list = value_int_list(&excluded);
    if in_same_term || truthy(&excluded) {
        if in_same_term {
            join.push_str(&format!(
                " INNER JOIN {} AS tr ON p.ID = tr.object_id INNER JOIN {} AS tt ON tr.term_taxonomy_id = tt.term_taxonomy_id",
                db.term_relationships(),
                db.term_taxonomy()
            ));
            where_.push_str(&format!("AND tt.taxonomy = '{}'", rf_models::posts::esc_sql(taxonomy)));
            if !rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, taxonomy) {
                return None;
            }
            let terms = object_term_ids(ctx, post.id, taxonomy)?;
            let terms: Vec<u64> = terms.into_iter().filter(|t| !excluded_list.contains(&(*t as i64))).collect();
            if terms.is_empty() {
                return None;
            }
            let list: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
            where_.push_str(&format!(" AND tt.term_id IN ({})", list.join(",")));
        }
        if truthy(&excluded) {
            let list: Vec<String> = excluded_list.iter().map(|t| t.to_string()).collect();
            where_.push_str(&format!(
                " AND p.ID NOT IN ( SELECT tr.object_id FROM {} tr LEFT JOIN {} tt ON (tr.term_taxonomy_id = tt.term_taxonomy_id) WHERE tt.term_id IN ({}) )",
                db.term_relationships(),
                db.term_taxonomy(),
                list.join(",")
            ));
        }
    }
    if ctx.is_user_logged_in() {
        let user_id = ctx.current_user_id();
        let read_private_cap = rf_models::post_types::get_post_type_object(ctx, &post.post_type)
            .and_then(|p| p.cap.get("read_private_posts").cloned())
            .unwrap_or_else(|| format!("read_private_{}s", post.post_type));
        let private_states = rf_models::post_types::get_post_stati(ctx, &json!({"private": true}), "and");
        where_.push_str(" AND ( p.post_status = 'publish'");
        for state in private_states {
            let st = rf_models::posts::esc_sql(&state);
            if rf_models::capabilities::current_user_can(ctx, &read_private_cap, &[]) {
                where_.push_str(&format!(" OR p.post_status = '{st}'"));
            } else {
                where_.push_str(&format!(" OR (p.post_author = {user_id} AND p.post_status = '{st}')"));
            }
        }
        where_.push_str(" )");
    } else {
        where_.push_str(" AND p.post_status = 'publish'");
    }
    let op = if previous { "<" } else { ">" };
    let order = if previous { "DESC" } else { "ASC" };
    let pv = post.to_value();
    let fargs = [json!(in_same_term), excluded.clone(), json!(taxonomy), pv.clone()];
    let join = apply_filters_str(ctx, &format!("get_{adjacent}_post_join"), join, &fargs);
    let date = rf_models::posts::esc_sql(&post.post_date);
    let where_prepared = format!(
        "WHERE (p.post_date {op} '{date}' OR (p.post_date = '{date}' AND p.ID {op} {})) AND p.post_type = '{}' {where_}",
        post.id,
        rf_models::posts::esc_sql(&post.post_type)
    );
    let where_ = apply_filters_str(ctx, &format!("get_{adjacent}_post_where"), where_prepared, &fargs);
    let sort = apply_filters_str(
        ctx,
        &format!("get_{adjacent}_post_sort"),
        format!("ORDER BY p.post_date {order}, p.ID {order} LIMIT 1"),
        &[pv, json!(order)],
    );
    let query = format!("SELECT p.ID FROM {} AS p {join} {where_} {sort}", db.posts());
    let id = ok_or_log(db.get_var(&query, ()))?;
    let id: u64 = id.parse().ok()?;
    if id == 0 {
        return None;
    }
    ok_or_log(rf_models::posts::get_post(ctx, id))
}

/// `get_adjacent_post_rel_link( $title, $in_same_term, $excluded_terms, $previous, $taxonomy )`.
pub fn get_adjacent_post_rel_link(
    ctx: &Ctx,
    title: &str,
    in_same_term: bool,
    excluded_terms: &Value,
    previous: bool,
    taxonomy: &str,
) -> Option<String> {
    let cur = current_post(ctx);
    let post = if previous && main_query(ctx).is_attachment() && let Some(cur) = &cur {
        crate::links::resolve_post(ctx, PostArg::Id(cur.post_parent))
    } else {
        get_adjacent_post(ctx, in_same_term, excluded_terms, previous, taxonomy)
    }?;
    let mut post_title = crate::links::the_title_attribute(ctx, &post);
    if post_title.is_empty() {
        post_title = rf_l10n::__(ctx, if previous { "Previous Post" } else { "Next Post" }, "default");
    }
    let date = rf_l10n::mysql2date(ctx, &rf_core::options::get_option_str(ctx, "date_format"), &post.post_date, true)
        .unwrap_or_default();
    let title = title.replace("%title", &post_title).replace("%date", &date);
    let mut link = if previous { "<link rel='prev' title='".to_string() } else { "<link rel='next' title='".to_string() };
    link.push_str(&esc_attr(ctx, &title));
    link.push_str(&format!("' href='{}' />\n", get_permalink(ctx, PostArg::Post(&post), false).unwrap_or_default()));
    let adjacent = if previous { "previous" } else { "next" };
    Some(apply_filters_str(ctx, &format!("{adjacent}_post_rel_link"), link, &[]))
}

/// `adjacent_posts_rel_link( $title, $in_same_term, $excluded_terms, $taxonomy )`.
pub fn adjacent_posts_rel_link(ctx: &Ctx, title: &str, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> String {
    let mut out = get_adjacent_post_rel_link(ctx, title, in_same_term, excluded_terms, true, taxonomy).unwrap_or_default();
    out.push_str(&get_adjacent_post_rel_link(ctx, title, in_same_term, excluded_terms, false, taxonomy).unwrap_or_default());
    out
}

/// `adjacent_posts_rel_link_wp_head()`.
pub fn adjacent_posts_rel_link_wp_head(ctx: &Ctx) -> String {
    let mq = main_query(ctx);
    if !mq.is_single() || mq.is_attachment() {
        return String::new();
    }
    adjacent_posts_rel_link(ctx, "%title", false, &json!(""), "category")
}

/// `next_post_rel_link( ... )`.
pub fn next_post_rel_link(ctx: &Ctx, title: &str, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> String {
    get_adjacent_post_rel_link(ctx, title, in_same_term, excluded_terms, false, taxonomy).unwrap_or_default()
}

/// `prev_post_rel_link( ... )`.
pub fn prev_post_rel_link(ctx: &Ctx, title: &str, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> String {
    get_adjacent_post_rel_link(ctx, title, in_same_term, excluded_terms, true, taxonomy).unwrap_or_default()
}

/// `get_boundary_post( $in_same_term, $excluded_terms, $start, $taxonomy )`: the
/// `get_posts()` call it makes (published `post`s by date, one result, restricted to
/// the `tax_query` it builds, resolved like `WP_Tax_Query`: absint'ed term IDs — so
/// "excluded" terms end up included, as in WordPress —, children of hierarchical terms,
/// term_taxonomy_ids). `None` = `null`.
pub fn get_boundary_post(
    ctx: &Ctx,
    in_same_term: bool,
    excluded_terms: &Value,
    start: bool,
    taxonomy: &str,
) -> Option<Vec<Post>> {
    let post = current_post(ctx)?;
    let mq = main_query(ctx);
    if !mq.is_single() || mq.is_attachment() || !rf_models::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return None;
    }
    let db = ctx.db();
    let excluded: Vec<i64> = match excluded_terms {
        Value::String(s) if !s.is_empty() && s != "0" => s.split(',').map(rf_core::php::intval).collect(),
        Value::Array(_) => value_int_list(excluded_terms),
        _ => Vec::new(),
    };
    let mut tax_where = String::new();
    if in_same_term || !excluded.is_empty() {
        let mut term_array: Vec<i64> = Vec::new();
        if in_same_term
            && let Some(ids) = object_term_ids(ctx, post.id, taxonomy) {
                term_array = ids.iter().map(|i| *i as i64).collect();
            }
        let inverse: Vec<i64> = excluded.iter().filter(|e| !term_array.contains(e)).map(|e| -e).collect();
        // The `tax_query` clause as `WP_Tax_Query::clean_query()` resolves it: the terms go
        // through `wp_parse_id_list()` (absint, so the "inverse" excluded IDs become plain
        // IDs and are *included*, as in WordPress), children are added for hierarchical
        // taxonomies (`include_children`), then the IDs are mapped to term_taxonomy_ids.
        let mut terms: Vec<u64> = Vec::new();
        for t in term_array.iter().chain(inverse.iter()) {
            let t = t.unsigned_abs();
            if !terms.contains(&t) {
                terms.push(t);
            }
        }
        if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
            let mut with_children: Vec<u64> = Vec::new();
            for t in &terms {
                if let Ok(Ok(kids)) = rf_models::terms::get_term_children(ctx, *t, taxonomy) {
                    with_children.extend(kids);
                }
                with_children.push(*t);
            }
            terms = with_children;
        }
        let terms: Vec<String> = terms.iter().filter(|t| **t > 0).map(|t| t.to_string()).collect();
        if terms.is_empty() {
            return Some(Vec::new());
        }
        let tt_ids = ok_or_log(db.get_col(
            &format!(
                "SELECT term_taxonomy_id FROM {} WHERE taxonomy = '{}' AND term_id IN ({})",
                db.term_taxonomy(),
                rf_models::posts::esc_sql(taxonomy),
                terms.join(",")
            ),
            (),
        ));
        if tt_ids.is_empty() {
            return Some(Vec::new());
        }
        tax_where = format!(
            " AND p.ID IN (SELECT tr.object_id FROM {} tr WHERE tr.term_taxonomy_id IN ({}))",
            db.term_relationships(),
            tt_ids.join(",")
        );
    }
    let order = if start { "ASC" } else { "DESC" };
    let sql = format!(
        "SELECT p.ID FROM {} p WHERE 1=1 AND p.post_type = 'post' AND p.post_status = 'publish'{tax_where} ORDER BY p.post_date {order} LIMIT 0, 1",
        db.posts()
    );
    let ids = ok_or_log(db.get_col(&sql, ()));
    Some(
        ids.iter()
            .filter_map(|i| i.parse::<u64>().ok())
            .filter_map(|i| ok_or_log(rf_models::posts::get_post(ctx, i)))
            .collect(),
    )
}

/// `get_previous_post_link( $format, $link, $in_same_term, $excluded_terms, $taxonomy )`.
pub fn get_previous_post_link(
    ctx: &Ctx,
    format: &str,
    link: &str,
    in_same_term: bool,
    excluded_terms: &Value,
    taxonomy: &str,
) -> String {
    get_adjacent_post_link(ctx, format, link, in_same_term, excluded_terms, true, taxonomy)
}

/// `get_next_post_link( $format, $link, $in_same_term, $excluded_terms, $taxonomy )`.
pub fn get_next_post_link(
    ctx: &Ctx,
    format: &str,
    link: &str,
    in_same_term: bool,
    excluded_terms: &Value,
    taxonomy: &str,
) -> String {
    get_adjacent_post_link(ctx, format, link, in_same_term, excluded_terms, false, taxonomy)
}

/// `previous_post_link( ... )` (returns what PHP echoes).
pub fn previous_post_link(ctx: &Ctx, format: &str, link: &str, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> String {
    get_previous_post_link(ctx, format, link, in_same_term, excluded_terms, taxonomy)
}

/// `next_post_link( ... )` (returns what PHP echoes).
pub fn next_post_link(ctx: &Ctx, format: &str, link: &str, in_same_term: bool, excluded_terms: &Value, taxonomy: &str) -> String {
    get_next_post_link(ctx, format, link, in_same_term, excluded_terms, taxonomy)
}

/// `get_adjacent_post_link( $format, $link, $in_same_term, $excluded_terms, $previous, $taxonomy )`.
pub fn get_adjacent_post_link(
    ctx: &Ctx,
    format: &str,
    link: &str,
    in_same_term: bool,
    excluded_terms: &Value,
    previous: bool,
    taxonomy: &str,
) -> String {
    let post = if previous && main_query(ctx).is_attachment() {
        current_post(ctx).and_then(|p| crate::links::resolve_post(ctx, PostArg::Id(p.post_parent)))
    } else {
        get_adjacent_post(ctx, in_same_term, excluded_terms, previous, taxonomy)
    };
    let output = match &post {
        None => String::new(),
        Some(post) => {
            let mut title = post.post_title.clone();
            if post.post_title.is_empty() {
                title = rf_l10n::__(ctx, if previous { "Previous Post" } else { "Next Post" }, "default");
            }
            let title = apply_filters_str(ctx, "the_title", title, &[json!(post.id)]);
            let date = rf_l10n::mysql2date(ctx, &rf_core::options::get_option_str(ctx, "date_format"), &post.post_date, true)
                .unwrap_or_default();
            let rel = if previous { "prev" } else { "next" };
            let string = format!(
                "<a href=\"{}\" rel=\"{rel}\">",
                get_permalink(ctx, PostArg::Post(post), false).unwrap_or_default()
            );
            let inlink = link.replace("%title", &title).replace("%date", &date);
            let inlink = format!("{string}{inlink}</a>");
            format.replace("%link", &inlink)
        }
    };
    let adjacent = if previous { "previous" } else { "next" };
    let pv = post.as_ref().map(|p| p.to_value()).unwrap_or(json!(""));
    apply_filters_str(
        ctx,
        &format!("{adjacent}_post_link"),
        output,
        &[json!(format), json!(link), pv, json!(adjacent)],
    )
}

/// `adjacent_post_link( ... )` (returns what PHP echoes).
pub fn adjacent_post_link(
    ctx: &Ctx,
    format: &str,
    link: &str,
    in_same_term: bool,
    excluded_terms: &Value,
    previous: bool,
    taxonomy: &str,
) -> String {
    get_adjacent_post_link(ctx, format, link, in_same_term, excluded_terms, previous, taxonomy)
}

/// `get_bloginfo( 'url' )` (`home_url()`).
fn bloginfo_url(ctx: &Ctx) -> String {
    home_url(ctx, "")
}

/// `get_pagenum_link( $pagenum, $escape )` for the current request URI.
pub fn get_pagenum_link(ctx: &Ctx, pagenum: i64, escape: bool) -> String {
    let uri = crate::wp::server_vars(ctx).request_uri;
    get_pagenum_link_for(ctx, &uri, pagenum, escape)
}

/// `get_pagenum_link()` with an explicit `$_SERVER['REQUEST_URI']`.
pub fn get_pagenum_link_for(ctx: &Ctx, request_uri: &str, pagenum: i64, escape: bool) -> String {
    let result = pagenum_link_raw_for(ctx, request_uri, pagenum);
    let result = apply_filters_str(ctx, "get_pagenum_link", result, &[json!(pagenum)]);
    if escape { esc_url(ctx, &result) } else { rf_formatting::escape::sanitize_url(ctx, &result, None) }
}

/// [`get_pagenum_link_for`] before its filter and escaping.
pub fn pagenum_link_raw_for(ctx: &Ctx, request_uri: &str, pagenum: i64) -> String {
    let request = rf_core::util::remove_query_arg(&["paged"], request_uri);
    let home_root = crate::util::parse_url(&home_url(ctx, "")).and_then(|p| p.path).unwrap_or_default();
    let home_root = crate::preg::preg_quote(&home_root, Some('|'));
    let request = crate::preg::preg_replace(&format!("(?i)^{home_root}"), "", &request);
    let mut request = crate::preg::preg_replace("^/+", "", &request);
    let (using, using_index, pagination_base, index) =
        rw(ctx, |r| (r.using_permalinks(), r.using_index_permalinks(), r.pagination_base.clone(), r.index.clone()));
    
    if !using || ctx.is_admin() {
        let base = trailingslashit(&bloginfo_url(ctx));
        if pagenum > 1 {
            add_query_arg(&[("paged", Some(&pagenum.to_string()))], &format!("{base}{request}"))
        } else {
            format!("{base}{request}")
        }
    } else {
        let qs_regex = r"\?.*?$";
        let qs_match = crate::preg::preg_match(qs_regex, &request).and_then(|m| m.into_iter().next()).unwrap_or_default();
        let mut parts: Vec<String> = vec![untrailingslashit(&bloginfo_url(ctx))];
        let query_string = if !qs_match.is_empty() {
            request = crate::preg::preg_replace(qs_regex, "", &request);
            qs_match
        } else {
            String::new()
        };
        request = crate::preg::preg_replace(&format!(r"{pagination_base}/\d+/?$"), "", &request);
        request = crate::preg::preg_replace(&format!("(?i)^{}", crate::preg::preg_quote(&index, Some('|'))), "", &request);
        let request = request.trim_start_matches('/').to_string();
        if using_index && (pagenum > 1 || !request.is_empty()) {
            parts.push(index.clone());
        }
        parts.push(untrailingslashit(&request));
        if pagenum > 1 {
            parts.push(pagination_base.clone());
            parts.push(pagenum.to_string());
        }
        let parts: Vec<String> = parts.into_iter().filter(|p| !p.is_empty() && p != "0").collect();
        let mut result = user_trailingslashit(ctx, &parts.join("/"), "paged");
        if !query_string.is_empty() {
            result.push_str(&query_string);
        }
        result
    }
}

/// `get_pagenum_link()` for the current request URI before its `get_pagenum_link` filter
/// and escaping (rf-query's link provider).
pub fn pagenum_link_raw(ctx: &Ctx, pagenum: i64) -> String {
    let uri = crate::wp::server_vars(ctx).request_uri;
    pagenum_link_raw_for(ctx, &uri, pagenum)
}

/// The `$paged` global (`get_query_var( 'paged' )` of the main query).
fn global_paged(ctx: &Ctx) -> i64 {
    get_query_var_int(ctx, "paged")
}

/// `get_next_posts_page_link( $max_page )`.
pub fn get_next_posts_page_link(ctx: &Ctx, max_page: i64) -> Option<String> {
    if main_query(ctx).is_single() {
        return None;
    }
    let paged = global_paged(ctx).max(0);
    let paged = if paged == 0 { 1 } else { paged };
    let next_page = paged + 1;
    if max_page == 0 || max_page >= next_page {
        return Some(get_pagenum_link(ctx, next_page, true));
    }
    None
}

/// `next_posts( $max_page, false )`.
pub fn next_posts(ctx: &Ctx, max_page: i64) -> String {
    get_next_posts_page_link(ctx, max_page).map(|l| esc_url(ctx, &l)).unwrap_or_default()
}

/// `get_next_posts_link( $label, $max_page )`.
pub fn get_next_posts_link(ctx: &Ctx, label: Option<&str>, max_page: i64) -> Option<String> {
    let mq = main_query(ctx);
    let max_page = if max_page == 0 { mq.max_num_pages() as i64 } else { max_page };
    let paged = global_paged(ctx);
    let paged = if paged == 0 { 1 } else { paged };
    let next_page = paged + 1;
    let label = label.map(|s| s.to_string()).unwrap_or_else(|| rf_l10n::__(ctx, "Next Page &raquo;", "default"));
    if !mq.is_single() && next_page <= max_page {
        let attr = apply_filters_str(ctx, "next_posts_link_attributes", "", &[]);
        return Some(format!("<a href=\"{}\" {attr}>{}</a>", next_posts(ctx, max_page), amp_encode_label(&label)));
    }
    None
}

/// `next_posts_link( $label, $max_page )` (returns what PHP echoes).
pub fn next_posts_link(ctx: &Ctx, label: Option<&str>, max_page: i64) -> String {
    get_next_posts_link(ctx, label, max_page).unwrap_or_default()
}

/// `get_previous_posts_page_link()`.
pub fn get_previous_posts_page_link(ctx: &Ctx) -> Option<String> {
    if main_query(ctx).is_single() {
        return None;
    }
    let previous_page = (global_paged(ctx) - 1).max(1);
    Some(get_pagenum_link(ctx, previous_page, true))
}

/// `previous_posts( false )`.
pub fn previous_posts(ctx: &Ctx) -> String {
    get_previous_posts_page_link(ctx).map(|l| esc_url(ctx, &l)).unwrap_or_default()
}

/// `get_previous_posts_link( $label )`.
pub fn get_previous_posts_link(ctx: &Ctx, label: Option<&str>) -> Option<String> {
    let label = label.map(|s| s.to_string()).unwrap_or_else(|| rf_l10n::__(ctx, "&laquo; Previous Page", "default"));
    if !main_query(ctx).is_single() && global_paged(ctx) > 1 {
        let attr = apply_filters_str(ctx, "previous_posts_link_attributes", "", &[]);
        return Some(format!("<a href=\"{}\" {attr}>{}</a>", previous_posts(ctx), amp_encode_label(&label)));
    }
    None
}

/// `previous_posts_link( $label )` (returns what PHP echoes).
pub fn previous_posts_link(ctx: &Ctx, label: Option<&str>) -> String {
    get_previous_posts_link(ctx, label).unwrap_or_default()
}

fn arg_s(args: &Value, k: &str) -> String {
    args.get(k).map(to_php_string).unwrap_or_default()
}

/// `get_posts_nav_link( $args )`.
pub fn get_posts_nav_link(ctx: &Ctx, args: &Value) -> String {
    let mq = main_query(ctx);
    if mq.is_singular() {
        return String::new();
    }
    let defaults = json!({
        "sep": " &#8212; ",
        "prelabel": rf_l10n::__(ctx, "&laquo; Previous Page", "default"),
        "nxtlabel": rf_l10n::__(ctx, "Next Page &raquo;", "default"),
    });
    let args = wp_parse_args(args, &defaults);
    let max = mq.max_num_pages() as i64;
    let paged = get_query_var_int(ctx, "paged");
    let sep = if paged < 2 || paged >= max { String::new() } else { arg_s(&args, "sep") };
    let mut out = String::new();
    if max > 1 {
        out.push_str(&get_previous_posts_link(ctx, Some(&arg_s(&args, "prelabel"))).unwrap_or_default());
        out.push_str(&amp_encode_label(&sep));
        out.push_str(&get_next_posts_link(ctx, Some(&arg_s(&args, "nxtlabel")), 0).unwrap_or_default());
    }
    out
}

/// `posts_nav_link( $sep, $prelabel, $nxtlabel )` (returns what PHP echoes).
pub fn posts_nav_link(ctx: &Ctx, sep: &str, prelabel: &str, nxtlabel: &str) -> String {
    let mut m = Map::new();
    for (k, v) in [("sep", sep), ("prelabel", prelabel), ("nxtlabel", nxtlabel)] {
        if truthy(&json!(v)) {
            m.insert(k.into(), json!(v));
        }
    }
    get_posts_nav_link(ctx, &Value::Object(m))
}

fn aria_from_srt(args: &Value) -> Value {
    let mut a = match args {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    if a.get("screen_reader_text").is_some_and(truthy) && !a.get("aria_label").is_some_and(truthy) {
        let v = a["screen_reader_text"].clone();
        a.insert("aria_label".into(), v);
    }
    Value::Object(a)
}

/// `get_the_post_navigation( $args )`.
pub fn get_the_post_navigation(ctx: &Ctx, args: &Value) -> String {
    let args = wp_parse_args(
        &aria_from_srt(args),
        &json!({
            "prev_text": "%title",
            "next_text": "%title",
            "in_same_term": false,
            "excluded_terms": "",
            "taxonomy": "category",
            "screen_reader_text": rf_l10n::__(ctx, "Post navigation", "default"),
            "aria_label": rf_l10n::__(ctx, "Posts", "default"),
            "class": "post-navigation",
        }),
    );
    let in_same = args.get("in_same_term").is_some_and(truthy);
    let excl = args.get("excluded_terms").cloned().unwrap_or(json!(""));
    let tax = arg_s(&args, "taxonomy");
    let previous =
        get_previous_post_link(ctx, "<div class=\"nav-previous\">%link</div>", &arg_s(&args, "prev_text"), in_same, &excl, &tax);
    let next = get_next_post_link(ctx, "<div class=\"nav-next\">%link</div>", &arg_s(&args, "next_text"), in_same, &excl, &tax);
    if previous.is_empty() && next.is_empty() {
        return String::new();
    }
    _navigation_markup(
        ctx,
        &format!("{previous}{next}"),
        &arg_s(&args, "class"),
        &arg_s(&args, "screen_reader_text"),
        &arg_s(&args, "aria_label"),
    )
}

/// `the_post_navigation( $args )` (returns what PHP echoes).
pub fn the_post_navigation(ctx: &Ctx, args: &Value) -> String {
    get_the_post_navigation(ctx, args)
}

/// `get_the_posts_navigation( $args )`.
pub fn get_the_posts_navigation(ctx: &Ctx, args: &Value) -> String {
    if main_query(ctx).max_num_pages() <= 1 {
        return String::new();
    }
    let args = wp_parse_args(
        &aria_from_srt(args),
        &json!({
            "prev_text": rf_l10n::__(ctx, "Older posts", "default"),
            "next_text": rf_l10n::__(ctx, "Newer posts", "default"),
            "screen_reader_text": rf_l10n::__(ctx, "Posts navigation", "default"),
            "aria_label": rf_l10n::__(ctx, "Posts", "default"),
            "class": "posts-navigation",
        }),
    );
    let next_link = get_previous_posts_link(ctx, Some(&arg_s(&args, "next_text")));
    let prev_link = get_next_posts_link(ctx, Some(&arg_s(&args, "prev_text")), 0);
    let mut nav = String::new();
    if let Some(p) = prev_link.filter(|s| !s.is_empty()) {
        nav.push_str(&format!("<div class=\"nav-previous\">{p}</div>"));
    }
    if let Some(n) = next_link.filter(|s| !s.is_empty()) {
        nav.push_str(&format!("<div class=\"nav-next\">{n}</div>"));
    }
    _navigation_markup(ctx, &nav, &arg_s(&args, "class"), &arg_s(&args, "screen_reader_text"), &arg_s(&args, "aria_label"))
}

/// `the_posts_navigation( $args )` (returns what PHP echoes).
pub fn the_posts_navigation(ctx: &Ctx, args: &Value) -> String {
    get_the_posts_navigation(ctx, args)
}

/// `get_the_posts_pagination( $args )`.
pub fn get_the_posts_pagination(ctx: &Ctx, args: &Value) -> String {
    if main_query(ctx).max_num_pages() <= 1 {
        return String::new();
    }
    let args = wp_parse_args(
        &aria_from_srt(args),
        &json!({
            "mid_size": 1,
            "prev_text": rf_l10n::_x(ctx, "Previous", "previous set of posts", "default"),
            "next_text": rf_l10n::_x(ctx, "Next", "next set of posts", "default"),
            "screen_reader_text": rf_l10n::__(ctx, "Posts pagination", "default"),
            "aria_label": rf_l10n::__(ctx, "Posts pagination", "default"),
            "class": "pagination",
        }),
    );
    let mut args = apply_filters(ctx, "the_posts_pagination_args", args, &[]);
    if let Value::Object(m) = &mut args
        && m.get("type").is_some_and(|t| t == "array") {
            m.insert("type".into(), json!("plain"));
        }
    let links = paginate_links(ctx, &args);
    if !truthy(&links) {
        return String::new();
    }
    _navigation_markup(
        ctx,
        &to_php_string(&links),
        &arg_s(&args, "class"),
        &arg_s(&args, "screen_reader_text"),
        &arg_s(&args, "aria_label"),
    )
}

/// `the_posts_pagination( $args )` (returns what PHP echoes).
pub fn the_posts_pagination(ctx: &Ctx, args: &Value) -> String {
    get_the_posts_pagination(ctx, args)
}

/// `_navigation_markup( $links, $css_class, $screen_reader_text, $aria_label )`.
pub fn _navigation_markup(ctx: &Ctx, links: &str, css_class: &str, screen_reader_text: &str, aria_label: &str) -> String {
    let srt = if screen_reader_text.is_empty() {
        rf_l10n::__(ctx, "Posts navigation", "default")
    } else {
        screen_reader_text.to_string()
    };
    let aria = if aria_label.is_empty() { srt.clone() } else { aria_label.to_string() };
    let template = "\n\t<nav class=\"navigation %1$s\" aria-label=\"%4$s\">\n\t\t<h2 class=\"screen-reader-text\">%2$s</h2>\n\t\t<div class=\"nav-links\">%3$s</div>\n\t</nav>";
    let template = apply_filters_str(ctx, "navigation_markup_template", template, &[json!(css_class)]);
    let a = [
        rf_formatting::sanitize::sanitize_html_class(ctx, css_class, ""),
        esc_html(ctx, &srt),
        links.to_string(),
        esc_attr(ctx, &aria),
    ];
    php_sprintf_strs(&template, &a)
}

/// PHP `sprintf()` restricted to `%s` / `%n$s` / `%%` conversions with string arguments.
pub(crate) fn php_sprintf_strs(fmt: &str, args: &[String]) -> String {
    let b = fmt.as_bytes();
    let mut out = String::with_capacity(fmt.len());
    let mut i = 0;
    let mut next = 0usize;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&fmt[last..i]);
        let mut j = i + 1;
        if j < b.len() && b[j] == b'%' {
            out.push('%');
            i = j + 1;
            last = i;
            continue;
        }
        let num_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let mut idx = None;
        if j < b.len() && b[j] == b'$' && j > num_start {
            idx = fmt[num_start..j].parse::<usize>().ok().map(|n| n.saturating_sub(1));
            j += 1;
        } else {
            j = num_start;
        }
        if j < b.len() && (b[j] == b's' || b[j] == b'd') {
            let k = idx.unwrap_or_else(|| {
                let k = next;
                next += 1;
                k
            });
            let a = args.get(k).cloned().unwrap_or_default();
            if b[j] == b'd' {
                out.push_str(&rf_core::php::intval(&a).to_string());
            } else {
                out.push_str(&a);
            }
            i = j + 1;
        } else {
            out.push('%');
            i += 1;
        }
        last = i;
    }
    out.push_str(&fmt[last..]);
    out
}

/// `get_comment_pages_count()` with no arguments: `$wp_query->max_num_comment_pages`, else
/// counted from `$wp_query->comments`.
pub fn get_comment_pages_count_main(ctx: &Ctx) -> i64 {
    let mq = main_query(ctx);
    let max = mq.max_num_comment_pages();
    if max > 0 {
        return max as i64;
    }
    rf_models::comments::get_comment_pages_count(ctx, &mq.comments(), None, None)
}

/// `get_comments_pagenum_link( $pagenum, $max_page )` for the global post.
pub fn get_comments_pagenum_link(ctx: &Ctx, pagenum: i64, max_page: i64) -> String {
    let mut result = get_permalink(ctx, PostArg::Current, false).unwrap_or_default();
    let (using, base) = rw(ctx, |r| (r.using_permalinks(), r.comments_pagination_base.clone()));
    let page_s = pagenum.to_string();
    let paged_link = |result: &str| {
        if using {
            user_trailingslashit(ctx, &format!("{}{base}-{pagenum}", trailingslashit(result)), "commentpaged")
        } else {
            add_query_arg(&[("cpage", Some(page_s.as_str()))], result)
        }
    };
    if rf_core::options::get_option_str(ctx, "default_comments_page") == "newest" {
        if pagenum != max_page {
            result = paged_link(&result);
        }
    } else if pagenum > 1 {
        result = paged_link(&result);
    }
    result.push_str("#comments");
    apply_filters_str(ctx, "get_comments_pagenum_link", result, &[])
}

/// `get_next_comments_link( $label, $max_page, $page )`.
pub fn get_next_comments_link(ctx: &Ctx, label: &str, max_page: i64, page: Option<i64>) -> Option<String> {
    let mq = main_query(ctx);
    if !mq.is_singular() {
        return None;
    }
    let page = page.unwrap_or_else(|| get_query_var_int(ctx, "cpage"));
    let page = if page == 0 { 1 } else { page };
    let next_page = page + 1;
    let mut max_page = max_page;
    if max_page == 0 {
        max_page = mq.max_num_comment_pages() as i64;
    }
    if max_page == 0 {
        max_page = get_comment_pages_count_main(ctx);
    }
    if next_page > max_page {
        return None;
    }
    let label = if label.is_empty() { rf_l10n::__(ctx, "Newer Comments &raquo;", "default") } else { label.to_string() };
    let attr = apply_filters_str(ctx, "next_comments_link_attributes", "", &[]);
    Some(format!(
        "<a href=\"{}\" {attr}>{}</a>",
        esc_url(ctx, &get_comments_pagenum_link(ctx, next_page, max_page)),
        amp_encode_label(&label)
    ))
}

/// `next_comments_link( $label, $max_page )` (returns what PHP echoes).
pub fn next_comments_link(ctx: &Ctx, label: &str, max_page: i64) -> String {
    get_next_comments_link(ctx, label, max_page, None).unwrap_or_default()
}

/// `get_previous_comments_link( $label, $page )`.
pub fn get_previous_comments_link(ctx: &Ctx, label: &str, page: Option<i64>) -> Option<String> {
    if !main_query(ctx).is_singular() {
        return None;
    }
    let page = page.unwrap_or_else(|| get_query_var_int(ctx, "cpage"));
    if page <= 1 {
        return None;
    }
    let label = if label.is_empty() { rf_l10n::__(ctx, "&laquo; Older Comments", "default") } else { label.to_string() };
    let attr = apply_filters_str(ctx, "previous_comments_link_attributes", "", &[]);
    Some(format!(
        "<a href=\"{}\" {attr}>{}</a>",
        esc_url(ctx, &get_comments_pagenum_link(ctx, page - 1, 0)),
        amp_encode_label(&label)
    ))
}

/// `previous_comments_link( $label )` (returns what PHP echoes).
pub fn previous_comments_link(ctx: &Ctx, label: &str) -> String {
    get_previous_comments_link(ctx, label, None).unwrap_or_default()
}

/// `paginate_comments_links( $args )`: returns the links (`null` → `Value::Null`, `'array'`
/// type → array). PHP echoes unless `echo` is false; callers echo the string themselves.
pub fn paginate_comments_links(ctx: &Ctx, args: &Value) -> Value {
    if !main_query(ctx).is_singular() {
        return Value::Null;
    }
    let page = get_query_var(ctx, "cpage");
    let page = if truthy(&page) { page } else { json!(1) };
    let max_page = get_comment_pages_count_main(ctx);
    let uri = crate::wp::server_vars(ctx).request_uri;
    let mut base = add_query_arg(&[("cpage", Some("%#%"))], &uri);
    let (using, cpb) = rw(ctx, |r| (r.using_permalinks(), r.comments_pagination_base.clone()));
    if using {
        let pl = get_permalink(ctx, PostArg::Current, false).unwrap_or_default();
        base = user_trailingslashit(ctx, &format!("{}{cpb}-%#%", trailingslashit(&pl)), "commentpaged");
    }
    let defaults = json!({
        "base": base,
        "format": "",
        "total": max_page,
        "current": page,
        "echo": true,
        "type": "plain",
        "add_fragment": "#comments",
    });
    let args = wp_parse_args(args, &defaults);
    paginate_links(ctx, &args)
}

/// `get_the_comments_navigation( $args )`.
pub fn get_the_comments_navigation(ctx: &Ctx, args: &Value) -> String {
    if get_comment_pages_count_main(ctx) <= 1 {
        return String::new();
    }
    let args = wp_parse_args(
        &aria_from_srt(args),
        &json!({
            "prev_text": rf_l10n::__(ctx, "Older comments", "default"),
            "next_text": rf_l10n::__(ctx, "Newer comments", "default"),
            "screen_reader_text": rf_l10n::__(ctx, "Comments navigation", "default"),
            "aria_label": rf_l10n::__(ctx, "Comments", "default"),
            "class": "comment-navigation",
        }),
    );
    let prev = get_previous_comments_link(ctx, &arg_s(&args, "prev_text"), None);
    let next = get_next_comments_link(ctx, &arg_s(&args, "next_text"), 0, None);
    let mut nav = String::new();
    if let Some(p) = prev {
        nav.push_str(&format!("<div class=\"nav-previous\">{p}</div>"));
    }
    if let Some(n) = next {
        nav.push_str(&format!("<div class=\"nav-next\">{n}</div>"));
    }
    _navigation_markup(ctx, &nav, &arg_s(&args, "class"), &arg_s(&args, "screen_reader_text"), &arg_s(&args, "aria_label"))
}

/// `the_comments_navigation( $args )` (returns what PHP echoes).
pub fn the_comments_navigation(ctx: &Ctx, args: &Value) -> String {
    get_the_comments_navigation(ctx, args)
}

/// `get_the_comments_pagination( $args )`.
pub fn get_the_comments_pagination(ctx: &Ctx, args: &Value) -> String {
    let mut args = wp_parse_args(
        &aria_from_srt(args),
        &json!({
            "screen_reader_text": rf_l10n::__(ctx, "Comments pagination", "default"),
            "aria_label": rf_l10n::__(ctx, "Comments pagination", "default"),
            "class": "comments-pagination",
        }),
    );
    if let Value::Object(m) = &mut args {
        m.insert("echo".into(), json!(false));
        if m.get("type").is_some_and(|t| t == "array") {
            m.insert("type".into(), json!("plain"));
        }
    }
    let links = paginate_comments_links(ctx, &args);
    if !truthy(&links) {
        return String::new();
    }
    _navigation_markup(
        ctx,
        &to_php_string(&links),
        &arg_s(&args, "class"),
        &arg_s(&args, "screen_reader_text"),
        &arg_s(&args, "aria_label"),
    )
}

/// `the_comments_pagination( $args )` (returns what PHP echoes).
pub fn the_comments_pagination(ctx: &Ctx, args: &Value) -> String {
    get_the_comments_pagination(ctx, args)
}

/// `html_entity_decode()` for the entities `esc_url()` produces.
fn decode_url_entities(s: &str) -> String {
    s.replace("&#038;", "&")
        .replace("&#38;", "&")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `paginate_links( $args )`: `Value::Null` (fewer than 2 pages), a string, or (type
/// `'array'`) an array of link strings.
pub fn paginate_links(ctx: &Ctx, args: &Value) -> Value {
    let pagenum_link = decode_url_entities(&get_pagenum_link(ctx, 1, true));
    let url_parts: Vec<&str> = pagenum_link.split('?').collect();
    let mq = main_query(ctx);
    let total = mq.max_num_pages() as i64;
    let current = {
        let p = get_query_var_int(ctx, "paged");
        if p != 0 { p } else { 1 }
    };
    let (using, using_index, slashes, pagination_base) =
        rw(ctx, |r| (r.using_permalinks(), r.using_index_permalinks(), r.use_trailing_slashes, r.pagination_base.clone()));
    let mut base = if using && !slashes { untrailingslashit(url_parts[0]) } else { trailingslashit(url_parts[0]) };
    base.push_str("%_%");
    let mut format = if using_index && base.find("index.php").is_none_or(|p| p == 0) { "index.php/".to_string() } else { String::new() };
    format.push_str(&if using {
        user_trailingslashit(ctx, &format!("{pagination_base}/%#%"), "paged")
    } else {
        "?paged=%#%".to_string()
    });
    if using && !slashes {
        format = format!("/{}", format.trim_start_matches('/'));
    }
    let defaults = json!({
        "base": base,
        "format": format,
        "total": total,
        "current": current,
        "aria_current": "page",
        "show_all": false,
        "prev_next": true,
        "prev_text": rf_l10n::__(ctx, "&laquo; Previous", "default"),
        "next_text": rf_l10n::__(ctx, "Next &raquo;", "default"),
        "end_size": 1,
        "mid_size": 2,
        "type": "plain",
        "add_args": [],
        "add_fragment": "",
        "before_page_number": "",
        "after_page_number": "",
    });
    let mut args = wp_parse_args(args, &defaults);
    let a = |args: &Value, k: &str| args.get(k).cloned().unwrap_or(Value::Null);
    if !matches!(a(&args, "add_args"), Value::Array(_) | Value::Object(_)) {
        args["add_args"] = json!([]);
    }
    if url_parts.len() > 1 {
        let f = str_replace_arr(&to_php_string(&a(&args, "base")), &["%_%".to_string()], &[to_php_string(&a(&args, "format"))]);
        let format_query = f.split('?').nth(1).unwrap_or("").to_string();
        let format_args = rf_formatting::text::wp_parse_str(ctx, &format_query);
        let url_query_args = rf_formatting::text::wp_parse_str(ctx, url_parts[1]);
        let mut uq = match url_query_args {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if let Value::Object(fa) = &format_args {
            for k in fa.keys() {
                uq.shift_remove(k);
            }
        }
        let enc = rf_formatting::text::urlencode_deep(&Value::Object(uq));
        let mut merged: Map<String, Value> = match a(&args, "add_args") {
            Value::Object(m) => m,
            Value::Array(v) => v.into_iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
            _ => Map::new(),
        };
        if let Value::Object(e) = enc {
            for (k, v) in e {
                merged.insert(k, v);
            }
        }
        args["add_args"] = Value::Object(merged);
    }
    let total = value_intval(&a(&args, "total"));
    if total < 2 {
        return Value::Null;
    }
    let current = value_intval(&a(&args, "current"));
    let end_size = value_intval(&a(&args, "end_size")).max(1);
    let mut mid_size = value_intval(&a(&args, "mid_size"));
    if mid_size < 0 {
        mid_size = 2;
    }
    let add_args: Vec<(String, Value)> = match a(&args, "add_args") {
        Value::Object(m) => m.into_iter().collect(),
        Value::Array(v) => v.into_iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
        _ => Vec::new(),
    };
    let base = to_php_string(&a(&args, "base"));
    let fmt = to_php_string(&a(&args, "format"));
    let fragment = to_php_string(&a(&args, "add_fragment"));
    let before = to_php_string(&a(&args, "before_page_number"));
    let after = to_php_string(&a(&args, "after_page_number"));
    let show_all = truthy(&a(&args, "show_all"));
    let prev_next = truthy(&a(&args, "prev_next"));
    let make_link = |pct: &str, n: i64| -> String {
        let mut link = base.replace("%_%", pct).replace("%#%", &n.to_string());
        if !add_args.is_empty() {
            let pairs: Vec<(&str, Option<Value>)> = add_args.iter().map(|(k, v)| (k.as_str(), Some(v.clone()))).collect();
            link = rf_core::util::add_query_arg_values(&pairs, &link);
        }
        link.push_str(&fragment);
        esc_url(ctx, &apply_filters_str(ctx, "paginate_links", link, &[]))
    };
    let mut page_links: Vec<String> = Vec::new();
    let mut dots = false;
    if prev_next && current != 0 && 1 < current {
        let l = make_link(if current == 2 { "" } else { &fmt }, current - 1);
        page_links.push(format!("<a class=\"prev page-numbers\" href=\"{l}\">{}</a>", to_php_string(&a(&args, "prev_text"))));
    }
    for n in 1..=total {
        if n == current {
            page_links.push(format!(
                "<span aria-current=\"{}\" class=\"page-numbers current\">{before}{}{after}</span>",
                esc_attr(ctx, &to_php_string(&a(&args, "aria_current"))),
                rf_l10n::number_format_i18n(ctx, n as f64, 0)
            ));
            dots = true;
        } else if show_all
            || (n <= end_size || (current != 0 && n >= current - mid_size && n <= current + mid_size) || n > total - end_size)
        {
            let l = make_link(if n == 1 { "" } else { &fmt }, n);
            page_links.push(format!(
                "<a class=\"page-numbers\" href=\"{l}\">{before}{}{after}</a>",
                rf_l10n::number_format_i18n(ctx, n as f64, 0)
            ));
            dots = true;
        } else if dots && !show_all {
            page_links.push(format!("<span class=\"page-numbers dots\">{}</span>", rf_l10n::__(ctx, "&hellip;", "default")));
            dots = false;
        }
    }
    if prev_next && current != 0 && current < total {
        let l = make_link(&fmt, current + 1);
        page_links.push(format!("<a class=\"next page-numbers\" href=\"{l}\">{}</a>", to_php_string(&a(&args, "next_text"))));
    }
    let r = match to_php_string(&a(&args, "type")).as_str() {
        "array" => return json!(page_links),
        "list" => format!("<ul class='page-numbers'>\n\t<li>{}</li>\n</ul>\n", page_links.join("</li>\n\t<li>")),
        _ => page_links.join("\n"),
    };
    apply_filters(ctx, "paginate_links_output", json!(r), &[args])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprintf_positional() {
        let t = "\n\t<nav class=\"navigation %1$s\" aria-label=\"%4$s\">%2$s|%3$s 100%%";
        let out = php_sprintf_strs(t, &["a".into(), "b".into(), "c".into(), "d".into()]);
        assert_eq!(out, "\n\t<nav class=\"navigation a\" aria-label=\"d\">b|c 100%");
        assert_eq!(php_sprintf_strs("%s-%s", &["x".into(), "y".into()]), "x-y");
    }

    #[test]
    fn excluded_terms_parse() {
        assert_eq!(excluded_terms_value(&json!("1, 2,3")), json!([1, 2, 3]));
        assert_eq!(excluded_terms_value(&json!("4 and 5")), json!([4, 5]));
        assert_eq!(excluded_terms_value(&json!("")), json!(""));
    }
}
