//! Fallback `WP_Query` used by the post-like controllers.
//!
//! rf-query (same wave) owns the real `WP_Query`; until the integrator wires it into
//! [`crate::bridges::RestBridges::posts_query`], this module ports the subset of
//! `WP_Query::get_posts()` (class-wp-query.php), `WP_Tax_Query` and `WP_Date_Query` the
//! REST controllers use, producing the same WHERE / ORDER BY / LIMIT semantics.

use crate::util::{array_values, int, is_array, to_array_values};
use rf_core::db::{DbParams, DbValue, esc_like};
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::Post;
use rf_models::capabilities::current_user_can;

/// Result of a posts query.
#[derive(Debug, Clone, Default)]
pub struct QueryResult {
    /// `$query->posts` (empty for `fields => ids`, see [`QueryResult::ids`]).
    pub posts: Vec<Post>,
    /// Post IDs in result order.
    pub ids: Vec<u64>,
    /// `$query->found_posts`.
    pub found_posts: u64,
    /// The effective `posts_per_page` (`-1` = no paging).
    pub posts_per_page: i64,
}

/// Run a query: the bridge if one is installed, else [`wp_query`].
pub fn query(ctx: &Ctx, args: &Map<String, Value>) -> RfResult<QueryResult> {
    let bridge = ctx
        .reg::<crate::bridges::RestBridges>()
        .and_then(|b| b.posts_query.clone());
    if let Some(cb) = bridge {
        let r = cb(ctx, &Value::Object(args.clone()))?;
        let ppp = posts_per_page(ctx, args);
        return Ok(QueryResult {
            ids: r.posts.iter().map(|p| p.id).collect(),
            posts: r.posts,
            found_posts: r.found_posts,
            posts_per_page: ppp,
        });
    }
    wp_query(ctx, args)
}

fn posts_per_page(ctx: &Ctx, q: &Map<String, Value>) -> i64 {
    let mut ppp = q
        .get("posts_per_page")
        .filter(|v| truthy(v))
        .map(int)
        .unwrap_or_else(|| rf_core::options::get_option_i64(ctx, "posts_per_page"));
    if ppp < -1 {
        ppp = ppp.abs();
    } else if ppp == 0 {
        ppp = 1;
    }
    ppp
}

fn ids_of(v: Option<&Value>) -> Vec<u64> {
    match v {
        Some(v) if truthy(v) => to_array_values(v).iter().map(crate::util::absint).collect(),
        _ => vec![],
    }
}

fn sorted_unique(mut v: Vec<u64>) -> Vec<u64> {
    v.sort_unstable();
    v.dedup();
    v
}

fn join_ids(v: &[u64]) -> String {
    v.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

/// `WP_Query::get_posts()` (subset; see module docs).
pub fn wp_query(ctx: &Ctx, q: &Map<String, Value>) -> RfResult<QueryResult> {
    let db = ctx.db();
    let posts = db.posts();
    let mut params: Vec<DbValue> = Vec::new();
    let mut where_ = String::new();
    let mut join = String::new();
    let mut groupby = String::new();
    let ppp = posts_per_page(ctx, q);
    let nopaging = q.get("nopaging").map(truthy).unwrap_or(ppp == -1);
    let fields_ids = q.get("fields").and_then(Value::as_str) == Some("ids");

    // menu_order
    if let Some(mo) = q
        .get("menu_order")
        .filter(|v| crate::util::is_scalar(v) && !to_php_string(v).is_empty())
    {
        where_.push_str(&format!(
            " AND {posts}.menu_order = {}",
            crate::util::absint(mo)
        ));
    }
    // date_query
    if let Some(dq) = q.get("date_query").filter(|v| truthy(v)) {
        where_.push_str(&date_query_sql(ctx, dq, &posts));
    }
    // title
    if let Some(t) = q.get("title").filter(|v| truthy(v)) {
        where_.push_str(&format!(" AND {posts}.post_title = ?"));
        params.push(DbValue::from(to_php_string(t)));
    }
    // name / post_name__in
    if let Some(n) = q.get("name").filter(|v| truthy(v)) {
        where_.push_str(&format!(" AND {posts}.post_name = ?"));
        params.push(DbValue::from(
            rf_formatting::sanitize::sanitize_title_for_query(ctx, &to_php_string(n)),
        ));
    } else if let Some(names) = q.get("post_name__in").filter(|v| is_array(v) && truthy(v)) {
        let mut list: Vec<String> = array_values(names)
            .iter()
            .map(|n| rf_formatting::sanitize::sanitize_title_for_query(ctx, &to_php_string(n)))
            .collect();
        list.sort();
        list.dedup();
        where_.push_str(&format!(
            " AND {posts}.post_name IN ({})",
            rf_core::db::placeholders(list.len())
        ));
        params.extend(list.into_iter().map(DbValue::from));
    }
    // p / post__in / post__not_in
    let post_in = ids_of(q.get("post__in"));
    if let Some(p) = q.get("p").filter(|v| truthy(v)) {
        where_.push_str(&format!(" AND {posts}.ID = {}", int(p)));
    } else if !post_in.is_empty() {
        where_.push_str(&format!(
            " AND {posts}.ID IN ({})",
            join_ids(&sorted_unique(post_in.clone()))
        ));
    } else {
        let not_in = ids_of(q.get("post__not_in"));
        if !not_in.is_empty() {
            let mut s = not_in;
            s.sort_unstable();
            where_.push_str(&format!(" AND {posts}.ID NOT IN ({})", join_ids(&s)));
        }
    }
    // post_parent
    let parent_in = ids_of(q.get("post_parent__in"));
    if let Some(pp) = q.get("post_parent").filter(|v| crate::util::is_numeric(v)) {
        where_.push_str(&format!(" AND {posts}.post_parent = {} ", int(pp)));
    } else if !parent_in.is_empty() {
        where_.push_str(&format!(
            " AND {posts}.post_parent IN ({})",
            join_ids(&sorted_unique(parent_in.clone()))
        ));
    } else {
        let not_in = ids_of(q.get("post_parent__not_in"));
        if !not_in.is_empty() {
            let mut s = not_in;
            s.sort_unstable();
            where_.push_str(&format!(
                " AND {posts}.post_parent NOT IN ({})",
                join_ids(&s)
            ));
        }
    }
    // search
    let s = q.get("s").map(to_php_string).unwrap_or_default();
    let mut search_state = None;
    if !s.is_empty() {
        let (sql, sp, state) = parse_search(ctx, q, &s, &posts);
        where_.push_str(&sql);
        params.extend(sp);
        search_state = Some(state);
    }
    // tax_query
    if let Some(tq) = q.get("tax_query").filter(|v| truthy(v)) {
        let mut tax = TaxQuery::default();
        let (j, w) = tax.get_sql(ctx, tq, &posts)?;
        join.push_str(&j);
        where_.push_str(&w);
        if tax.has_queries {
            groupby = format!("{posts}.ID");
        }
    }
    // authors
    let author_not_in = ids_of(q.get("author__not_in"));
    let author_in = ids_of(q.get("author__in"));
    if !author_not_in.is_empty() {
        let mut a = author_not_in;
        a.sort_unstable();
        where_.push_str(&format!(
            " AND {posts}.post_author NOT IN ({}) ",
            join_ids(&a)
        ));
    } else if !author_in.is_empty() {
        where_.push_str(&format!(
            " AND {posts}.post_author IN ({}) ",
            join_ids(&sorted_unique(author_in))
        ));
    }
    // post_mime_type
    if let Some(mt) = q.get("post_mime_type").filter(|v| truthy(v)) {
        where_.push_str(&wp_post_mime_type_where(
            &to_array_values(mt)
                .iter()
                .map(to_php_string)
                .collect::<Vec<_>>(),
            &posts,
        ));
    }
    // order
    let orderby_v = q.get("orderby").cloned().unwrap_or(Value::Null);
    let rand = orderby_v.as_str() == Some("rand");
    let mut order = if rand {
        String::new()
    } else {
        parse_order(q.get("order"))
    };
    if let Some(o) = orderby_v.as_str()
        && ["post__in", "post_name__in", "post_parent__in"].contains(&o)
    {
        order.clear();
    }
    let mut orderby = if !truthy(&orderby_v) {
        format!("{posts}.post_date {order}")
    } else if orderby_v.as_str() == Some("none") {
        String::new()
    } else if let Value::Object(m) = &orderby_v {
        m.iter()
            .filter_map(|(k, o)| {
                parse_orderby(ctx, k, q, &posts).map(|c| format!("{c} {}", parse_order(Some(o))))
            })
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        let ob = to_php_string(&orderby_v);
        let parts: Vec<String> = ob
            .split(' ')
            .filter_map(|o| parse_orderby(ctx, o, q, &posts))
            .collect();
        let mut s = parts.join(&format!(" {order}, "));
        if s.is_empty() {
            s = format!("{posts}.post_date {order}");
        } else if !order.is_empty() {
            s.push_str(&format!(" {order}"));
        }
        s
    };
    if let Some(state) = &search_state {
        let mut search_orderby = String::new();
        if (!state.orderby_title.is_empty() && !truthy(&orderby_v))
            || orderby_v.as_str() == Some("relevance")
        {
            search_orderby = parse_search_order(state, &s, &posts);
        }
        if has_filter(ctx, "posts_search_orderby") {
            search_orderby = to_php_string(&apply_filters(
                ctx,
                "posts_search_orderby",
                json!(search_orderby),
                &[],
            ));
        }
        if !search_orderby.is_empty() {
            orderby = if orderby.is_empty() {
                search_orderby
            } else {
                format!("{search_orderby}, {orderby}")
            };
        }
    }
    // post_password / has_password
    if let Some(pw) = q.get("post_password") {
        where_.push_str(&format!(" AND {posts}.post_password = ?"));
        params.push(DbValue::from(to_php_string(pw)));
    } else if let Some(hp) = q.get("has_password").filter(|v| !v.is_null()) {
        where_.push_str(&format!(
            " AND {posts}.post_password {} ''",
            if truthy(hp) { "!=" } else { "=" }
        ));
    }
    for col in ["comment_status", "ping_status"] {
        if let Some(v) = q.get(col).filter(|v| truthy(v)) {
            where_.push_str(&format!(" AND {posts}.{col} = ? "));
            params.push(DbValue::from(to_php_string(v)));
        }
    }
    // post type + status
    let pt_v = q.get("post_type").cloned().unwrap_or(json!(""));
    let pt_list: Vec<String> = to_array_values(&pt_v)
        .iter()
        .map(to_php_string)
        .filter(|s| !s.is_empty())
        .collect();
    let any = pt_v.as_str() == Some("any");
    let (post_type_where, single_pt) = if any {
        let types = rf_models::post_types::get_post_types(
            ctx,
            &json!({"exclude_from_search": false}),
            "and",
        );
        if types.is_empty() {
            (" AND 1=0 ".to_string(), None)
        } else {
            (
                format!(
                    " AND {posts}.post_type IN ('{}')",
                    types
                        .iter()
                        .map(|t| t.replace('\'', ""))
                        .collect::<Vec<_>>()
                        .join("', '")
                ),
                None,
            )
        }
    } else if pt_list.len() > 1 {
        let mut l = pt_list.clone();
        l.sort();
        (
            format!(
                " AND {posts}.post_type IN ('{}')",
                l.iter()
                    .map(|t| t.replace('\'', ""))
                    .collect::<Vec<_>>()
                    .join("', '")
            ),
            None,
        )
    } else {
        let t = pt_list.first().cloned().unwrap_or_else(|| "post".into());
        (
            format!(" AND {posts}.post_type = '{}'", t.replace('\'', "")),
            Some(t),
        )
    };
    let pto = single_pt
        .as_deref()
        .and_then(|t| rf_models::post_types::get_post_type_object(ctx, t));
    let (edit_others_cap, read_private_cap) = match pto {
        Some(p) => (
            p.cap_of("edit_others_posts").to_string(),
            p.cap_of("read_private_posts").to_string(),
        ),
        None => {
            let c = single_pt
                .clone()
                .unwrap_or_else(|| "multiple_post_type".into());
            (format!("edit_others_{c}s"), format!("read_private_{c}s"))
        }
    };
    let user_id = ctx.current_user_id();
    let status_v = q.get("post_status").cloned().unwrap_or(Value::Null);
    where_.push_str(&post_type_where);
    if any && post_type_where.contains("1=0") {
        // skip post status
    } else if truthy(&status_v) {
        let mut q_status: Vec<String> = match &status_v {
            Value::String(s) => s.split(',').map(str::to_string).collect(),
            v => array_values(v).iter().map(to_php_string).collect(),
        };
        q_status.sort();
        let perm = q.get("perm").map(to_php_string).unwrap_or_default();
        let mut r_status = Vec::new();
        let mut p_status = Vec::new();
        let mut e_status = Vec::new();
        if q_status.iter().any(|s| s == "any") {
            for st in rf_models::post_types::get_post_stati(
                ctx,
                &json!({"exclude_from_search": true}),
                "and",
            ) {
                if !q_status.contains(&st) {
                    e_status.push(format!("{posts}.post_status <> '{}'", st.replace('\'', "")));
                }
            }
        } else {
            for st in rf_models::post_types::get_post_stati(ctx, &json!({}), "and") {
                if q_status.contains(&st) {
                    let c = format!("{posts}.post_status = '{}'", st.replace('\'', ""));
                    if st == "private" {
                        p_status.push(c)
                    } else {
                        r_status.push(c)
                    }
                }
            }
        }
        if perm != "readable" {
            r_status.append(&mut p_status);
        }
        let mut statuswheres = Vec::new();
        if !e_status.is_empty() {
            statuswheres.push(format!("({})", e_status.join(" AND ")));
        }
        if !r_status.is_empty() {
            if perm == "editable" && !current_user_can(ctx, &edit_others_cap, &[]) {
                statuswheres.push(format!(
                    "({posts}.post_author = {user_id} AND ({}))",
                    r_status.join(" OR ")
                ));
            } else {
                statuswheres.push(format!("({})", r_status.join(" OR ")));
            }
        }
        if !p_status.is_empty() {
            if perm == "readable" && !current_user_can(ctx, &read_private_cap, &[]) {
                statuswheres.push(format!(
                    "({posts}.post_author = {user_id} AND ({}))",
                    p_status.join(" OR ")
                ));
            } else {
                statuswheres.push(format!("({})", p_status.join(" OR ")));
            }
        }
        let w: Vec<String> = statuswheres.into_iter().map(|s| format!("({s})")).collect();
        if !w.is_empty() {
            where_.push_str(&format!(" AND ({})", w.join(" OR ")));
        }
    } else {
        let mut types: Vec<String> = if any {
            rf_models::post_types::get_post_types(
                ctx,
                &json!({"exclude_from_search": false}),
                "and",
            )
        } else if pt_list.is_empty() {
            vec!["post".into()]
        } else {
            pt_list.clone()
        };
        types.sort();
        let mut clauses = Vec::new();
        for t in types {
            let mut tw = format!("({posts}.post_type = '{}' AND (", t.replace('\'', ""));
            let public: Vec<String> =
                rf_models::post_types::get_post_stati(ctx, &json!({"public": true}), "and")
                    .into_iter()
                    .map(|s| format!("{posts}.post_status = '{s}'"))
                    .collect();
            tw.push_str(&public.join(" OR "));
            if ctx.is_admin() {
                for s in rf_models::post_types::get_post_stati(
                    ctx,
                    &json!({"protected": true, "show_in_admin_all_list": true}),
                    "and",
                ) {
                    tw.push_str(&format!(" OR {posts}.post_status = '{s}'"));
                }
            }
            if ctx.is_user_logged_in()
                && let Some(o) = rf_models::post_types::get_post_type_object(ctx, &t)
            {
                let rpc = o.cap_of("read_private_posts").to_string();
                for s in
                    rf_models::post_types::get_post_stati(ctx, &json!({"private": true}), "and")
                {
                    if current_user_can(ctx, &rpc, &[]) {
                        tw.push_str(&format!(" \nOR {posts}.post_status = '{s}'"));
                    } else {
                        tw.push_str(&format!(" \nOR ({posts}.post_author = {user_id} AND {posts}.post_status = '{s}')"));
                    }
                }
            }
            tw.push_str("))");
            clauses.push(tw);
        }
        if !clauses.is_empty() {
            where_.push_str(&format!(" AND ({})", clauses.join(" OR ")));
        }
    }
    // Filters on the pieces.
    if has_filter(ctx, "posts_where") {
        where_ = to_php_string(&apply_filters(ctx, "posts_where", json!(where_), &[]));
    }
    if has_filter(ctx, "posts_join") {
        join = to_php_string(&apply_filters(ctx, "posts_join", json!(join), &[]));
    }
    // Limits
    let mut page = q.get("paged").map(crate::util::absint).unwrap_or(0);
    if page == 0 {
        page = 1;
    }
    let mut limits = String::new();
    if !nopaging {
        let start = match q.get("offset").filter(|v| crate::util::is_numeric(v)) {
            Some(o) => crate::util::absint(o),
            None => (page - 1) * ppp.max(0) as u64,
        };
        limits = format!("LIMIT {start}, {ppp}");
    }
    let no_found_rows = q.get("no_found_rows").is_some_and(truthy);
    let found_rows = if !no_found_rows && !limits.is_empty() {
        "SQL_CALC_FOUND_ROWS"
    } else {
        ""
    };
    let groupby = if groupby.is_empty() {
        String::new()
    } else {
        format!("GROUP BY {groupby}")
    };
    let orderby_sql = if orderby.is_empty() {
        String::new()
    } else {
        format!("ORDER BY {orderby}")
    };
    let sql = format!(
        "SELECT {found_rows} {posts}.ID FROM {posts} {join} WHERE 1=1 {where_} {groupby} {orderby_sql} {limits}"
    );
    let p = if params.is_empty() {
        DbParams::Empty
    } else {
        DbParams::Positional(params)
    };
    // `$wpdb` does not throw: a failing query (e.g. the `ORDER BY  DESC` WordPress builds for
    // an exact relevance search) yields no posts.
    let (rows, found) = match db.get_results_with_found_rows(&sql, p) {
        Ok(r) => r,
        Err(rf_core::RfError::Db(e)) => {
            tracing::warn!(error = %e, sql = %sql, "WP_Query database error");
            (vec![], 0)
        }
        Err(e) => return Err(e),
    };
    let mut ids: Vec<u64> = rows.iter().map(|r| r.u64("ID")).collect();
    let mut found_posts = if ids.is_empty() || no_found_rows {
        0
    } else if !limits.is_empty() {
        found
    } else {
        ids.len() as u64
    };
    if has_filter(ctx, "found_posts") {
        found_posts =
            crate::util::absint(&apply_filters(ctx, "found_posts", json!(found_posts), &[]));
    }
    // Sticky posts (only for "home"-like queries, i.e. REST post queries with ignore_sticky_posts=false).
    let sticky = rf_core::options::get_option(ctx, "sticky_posts");
    let ignore_sticky = q.get("ignore_sticky_posts").is_some_and(truthy);
    if page <= 1 && is_array(&sticky) && truthy(&sticky) && !ignore_sticky && post_in.is_empty() {
        let mut sticky_ids: Vec<u64> = array_values(&sticky)
            .iter()
            .map(crate::util::absint)
            .collect();
        let mut offset = 0usize;
        let mut i = 0usize;
        while i < ids.len() {
            if let Some(pos) = sticky_ids.iter().position(|s| *s == ids[i]) {
                let id = ids.remove(i);
                ids.insert(offset, id);
                offset += 1;
                sticky_ids.remove(pos);
            }
            i += 1;
        }
        let not_in = ids_of(q.get("post__not_in"));
        sticky_ids.retain(|s| !not_in.contains(s));
        if !sticky_ids.is_empty() {
            let mut sq = Map::new();
            sq.insert("post__in".into(), json!(sticky_ids));
            sq.insert("post_type".into(), pt_v.clone());
            sq.insert("post_status".into(), json!("publish"));
            sq.insert("posts_per_page".into(), json!(sticky_ids.len()));
            sq.insert("ignore_sticky_posts".into(), json!(true));
            sq.insert("no_found_rows".into(), json!(true));
            sq.insert("orderby".into(), json!("date"));
            for id in wp_query(ctx, &sq)?.ids {
                ids.insert(offset, id);
                offset += 1;
            }
        }
    }
    let mut out = Vec::new();
    if !fields_ids {
        for id in &ids {
            if let Some(p) = rf_models::posts::get_post(ctx, *id)? {
                out.push(p);
            }
        }
    }
    Ok(QueryResult {
        posts: out,
        ids,
        found_posts,
        posts_per_page: if nopaging { -1 } else { ppp },
    })
}

fn parse_order(o: Option<&Value>) -> String {
    match o.and_then(Value::as_str) {
        Some(s) if !s.is_empty() => {
            if s.eq_ignore_ascii_case("ASC") {
                "ASC".into()
            } else {
                "DESC".into()
            }
        }
        _ => "DESC".into(),
    }
}

/// `WP_Query::parse_orderby()` (no meta query support).
fn parse_orderby(ctx: &Ctx, orderby: &str, q: &Map<String, Value>, posts: &str) -> Option<String> {
    let allowed = [
        "post_name",
        "post_author",
        "post_date",
        "post_title",
        "post_modified",
        "post_parent",
        "post_type",
        "name",
        "author",
        "date",
        "title",
        "modified",
        "parent",
        "type",
        "ID",
        "menu_order",
        "comment_count",
        "rand",
        "post__in",
        "post_parent__in",
        "post_name__in",
    ];
    if !allowed.contains(&orderby) {
        return None;
    }
    Some(match orderby {
        "post_name" | "post_author" | "post_date" | "post_title" | "post_modified"
        | "post_parent" | "post_type" | "ID" | "menu_order" | "comment_count" => {
            format!("{posts}.{orderby}")
        }
        "rand" => "RAND()".into(),
        "post__in" => {
            let ids = ids_of(q.get("post__in"));
            if ids.is_empty() {
                String::new()
            } else {
                format!("FIELD({posts}.ID,{})", join_ids(&ids))
            }
        }
        "post_parent__in" => {
            let ids = ids_of(q.get("post_parent__in"));
            if ids.is_empty() {
                String::new()
            } else {
                format!(
                    "FIELD( {posts}.post_parent,{} )",
                    ids.iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        "post_name__in" => {
            let names: Vec<String> = q
                .get("post_name__in")
                .map(array_values)
                .unwrap_or_default()
                .iter()
                .map(|n| {
                    rf_formatting::sanitize::sanitize_title_for_query(ctx, &to_php_string(n))
                        .replace('\'', "")
                })
                .collect();
            if names.is_empty() {
                String::new()
            } else {
                format!("FIELD( {posts}.post_name,'{}' )", names.join("','"))
            }
        }
        other => format!(
            "{posts}.post_{}",
            rf_formatting::sanitize::sanitize_key(ctx, other)
        ),
    })
    .filter(|s| !s.is_empty())
}

struct SearchState {
    terms_count: usize,
    orderby_title: Vec<String>,
}

fn sql_quote(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        match c {
            '\'' => o.push_str("\\'"),
            '\\' => o.push_str("\\\\"),
            '\0' => o.push_str("\\0"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\x1a' => o.push_str("\\Z"),
            '"' => o.push_str("\\\""),
            c => o.push(c),
        }
    }
    o.push('\'');
    o
}

/// `WP_Query::parse_search()`.
fn parse_search(
    ctx: &Ctx,
    q: &Map<String, Value>,
    s: &str,
    posts: &str,
) -> (String, Vec<DbValue>, SearchState) {
    let s = s.replace(['\r', '\n'], "");
    let mut terms_count = 1;
    let terms: Vec<String> = if q.get("sentence").is_some_and(truthy) {
        vec![s.clone()]
    } else {
        static RE: once_cell::sync::Lazy<fancy_regex::Regex> = once_cell::sync::Lazy::new(|| {
            fancy_regex::Regex::new(r#"".*?("|$)|((?<=[\t ",+])|^)[^\t ",+]+"#).unwrap()
        });
        let matches: Vec<String> = RE
            .find_iter(&s)
            .filter_map(Result::ok)
            .map(|m| m.as_str().to_string())
            .collect();
        if matches.is_empty() {
            vec![s.clone()]
        } else {
            terms_count = matches.len();
            let checked = parse_search_terms(ctx, &matches);
            if checked.is_empty() || checked.len() > 9 {
                vec![s.clone()]
            } else {
                checked
            }
        }
    };
    let exact = q.get("exact").is_some_and(truthy);
    let n = if exact { "" } else { "%" };
    let default_cols = ["post_title", "post_excerpt", "post_content"];
    let mut cols: Vec<String> = match q.get("search_columns").filter(|v| truthy(v)) {
        Some(v) => to_array_values(v).iter().map(to_php_string).collect(),
        None => default_cols.iter().map(|s| s.to_string()).collect(),
    };
    if has_filter(ctx, "post_search_columns") {
        cols = to_array_values(&apply_filters(
            ctx,
            "post_search_columns",
            json!(cols),
            &[json!(s)],
        ))
        .iter()
        .map(to_php_string)
        .collect();
    }
    let mut cols: Vec<String> = cols
        .into_iter()
        .filter(|c| default_cols.contains(&c.as_str()))
        .collect();
    if cols.is_empty() {
        cols = default_cols.iter().map(|s| s.to_string()).collect();
    }
    let prefix = if has_filter(ctx, "wp_query_search_exclusion_prefix") {
        to_php_string(&apply_filters(
            ctx,
            "wp_query_search_exclusion_prefix",
            json!("-"),
            &[],
        ))
    } else {
        "-".to_string()
    };
    let mut search = String::new();
    let mut searchand = "";
    let mut orderby_title = Vec::new();
    for term in terms {
        let exclude = !prefix.is_empty() && term.starts_with(&prefix);
        let (like_op, andor, term) = if exclude {
            ("NOT LIKE", "AND", term[1..].to_string())
        } else {
            ("LIKE", "OR", term)
        };
        if !n.is_empty() && !exclude {
            orderby_title.push(format!(
                "{posts}.post_title LIKE {}",
                sql_quote(&format!("%{}%", esc_like(&term)))
            ));
        }
        let like = sql_quote(&format!("{n}{}{n}", esc_like(&term)));
        let parts: Vec<String> = cols
            .iter()
            .map(|c| format!("({posts}.{c} {like_op} {like})"))
            .collect();
        search.push_str(&format!(
            "{searchand}({})",
            parts.join(&format!(" {andor} "))
        ));
        searchand = " AND ";
    }
    if !search.is_empty() {
        search = format!(" AND ({search}) ");
        if !ctx.is_user_logged_in() {
            search.push_str(&format!(" AND ({posts}.post_password = '') "));
        }
    }
    if has_filter(ctx, "posts_search") {
        search = to_php_string(&apply_filters(ctx, "posts_search", json!(search), &[]));
    }
    (
        search,
        vec![],
        SearchState {
            terms_count,
            orderby_title,
        },
    )
}

/// `WP_Query::parse_search_terms()`.
fn parse_search_terms(ctx: &Ctx, terms: &[String]) -> Vec<String> {
    let words = rf_l10n::_x(
        ctx,
        "about,an,are,as,at,be,by,com,for,from,how,in,is,it,of,on,or,that,the,this,to,was,what,when,where,who,will,with,www",
        "Comma-separated list of search stopwords in your language",
        "default",
    );
    let mut stopwords: Vec<String> = words
        .split(',')
        .map(|w| w.trim_matches(|c| "\r\n\t ".contains(c)).to_string())
        .filter(|w| !w.is_empty())
        .collect();
    if has_filter(ctx, "wp_search_stopwords") {
        stopwords = array_values(&apply_filters(
            ctx,
            "wp_search_stopwords",
            json!(stopwords),
            &[],
        ))
        .iter()
        .map(to_php_string)
        .collect();
    }
    let mut out = Vec::new();
    for t in terms {
        let quoted = t.len() >= 2 && t.starts_with('"') && t.ends_with('"');
        let term = if quoted {
            t.trim_matches(|c| c == '"' || c == '\'')
        } else {
            t.trim_matches(|c| c == '"' || c == '\'' || c == ' ')
        };
        if term.is_empty()
            || (term.len() == 1 && term.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        {
            continue;
        }
        if stopwords.contains(&term.to_lowercase()) {
            continue;
        }
        out.push(term.to_string());
    }
    out
}

/// `WP_Query::parse_search_order()`.
fn parse_search_order(state: &SearchState, s: &str, posts: &str) -> String {
    if state.terms_count > 1 {
        let num_terms = state.orderby_title.len();
        static NEG: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?:\s|^)\-").unwrap());
        let like = if NEG.is_match(s) {
            String::new()
        } else {
            sql_quote(&format!("%{}%", esc_like(s)))
        };
        let mut o = String::new();
        if !like.is_empty() {
            o.push_str(&format!("WHEN {posts}.post_title LIKE {like} THEN 1 "));
        }
        if num_terms < 7 {
            o.push_str(&format!(
                "WHEN {} THEN 2 ",
                state.orderby_title.join(" AND ")
            ));
            if num_terms > 1 {
                o.push_str(&format!(
                    "WHEN {} THEN 3 ",
                    state.orderby_title.join(" OR ")
                ));
            }
        }
        if !like.is_empty() {
            o.push_str(&format!("WHEN {posts}.post_excerpt LIKE {like} THEN 4 "));
            o.push_str(&format!("WHEN {posts}.post_content LIKE {like} THEN 5 "));
        }
        if o.is_empty() {
            o
        } else {
            format!("(CASE {o}ELSE 6 END)")
        }
    } else {
        format!(
            "{} DESC",
            state.orderby_title.first().cloned().unwrap_or_default()
        )
    }
}

/// `wp_post_mime_type_where()`.
pub fn wp_post_mime_type_where(types: &[String], table: &str) -> String {
    fn keep(s: &str, extra: &str) -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || "-*.".contains(*c) || extra.contains(*c))
            .collect()
    }
    static STARS: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"\*+").unwrap());
    let mut clauses = Vec::new();
    for t in types {
        let mime: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        let pattern = match mime.find('/') {
            Some(pos) => {
                let group = keep(&mime[..pos], "");
                let sub = keep(&mime[pos + 1..], "+");
                let sub = if sub.is_empty() {
                    "*".to_string()
                } else {
                    sub.replace('/', "")
                };
                format!("{group}/{sub}")
            }
            None => {
                let mut p = keep(&mime, "");
                if !p.contains('*') {
                    p.push_str("/*");
                }
                p
            }
        };
        let pattern = STARS.replace_all(&pattern, "%").to_string();
        if ["", "%", "%/%"].contains(&mime.as_str()) {
            return String::new();
        }
        let col = if table.is_empty() {
            "post_mime_type".to_string()
        } else {
            format!("{table}.post_mime_type")
        };
        if pattern.contains('%') {
            clauses.push(format!("{col} LIKE '{pattern}'"));
        } else {
            clauses.push(format!("{col} = '{pattern}'"));
        }
    }
    if clauses.is_empty() {
        return String::new();
    }
    format!(" AND ({}) ", clauses.join(" OR "))
}

/// `WP_Date_Query::get_sql()` for the `before` / `after` + `column` clauses REST uses.
fn date_query_sql(ctx: &Ctx, dq: &Value, posts: &str) -> String {
    let relation = dq
        .get("relation")
        .and_then(Value::as_str)
        .map(|r| {
            if r.eq_ignore_ascii_case("OR") {
                "OR"
            } else {
                "AND"
            }
        })
        .unwrap_or("AND");
    let default_column = dq
        .get("column")
        .and_then(Value::as_str)
        .unwrap_or("post_date")
        .to_string();
    let mut chunks = Vec::new();
    for clause in to_array_values(dq) {
        let Value::Object(c) = &clause else { continue };
        let column = c
            .get("column")
            .and_then(Value::as_str)
            .unwrap_or(&default_column);
        let column = match column {
            "post_date" | "post_date_gmt" | "post_modified" | "post_modified_gmt"
            | "comment_date" | "comment_date_gmt" | "user_registered" => {
                format!("{posts}.{column}")
            }
            _ => format!("{posts}.post_date"),
        };
        let inclusive = c.get("inclusive").is_some_and(truthy);
        let mut parts = Vec::new();
        if let Some(a) = c.get("after").filter(|v| truthy(v)) {
            parts.push(format!(
                "{column} {} '{}'",
                if inclusive { ">=" } else { ">" },
                build_mysql_datetime(ctx, &to_php_string(a), !inclusive)
            ));
        }
        if let Some(b) = c.get("before").filter(|v| truthy(v)) {
            parts.push(format!(
                "{column} {} '{}'",
                if inclusive { "<=" } else { "<" },
                build_mysql_datetime(ctx, &to_php_string(b), inclusive)
            ));
        }
        if !parts.is_empty() {
            chunks.push(parts.join(" AND "));
        }
    }
    if chunks.is_empty() {
        return String::new();
    }
    format!(
        " AND ( \n  {}\n)",
        chunks.join(&format!(" \n  {relation} \n  "))
    )
}

/// `WP_Date_Query::build_mysql_datetime()`.
pub fn build_mysql_datetime(ctx: &Ctx, datetime: &str, default_to_max: bool) -> String {
    static RES: once_cell::sync::Lazy<Vec<regex::Regex>> = once_cell::sync::Lazy::new(|| {
        [
            r"^(\d{4})$",
            r"^(\d{4})\-(\d{2})$",
            r"^(\d{4})\-(\d{2})\-(\d{2})$",
            r"^(\d{4})\-(\d{2})\-(\d{2}) (\d{2}):(\d{2})$",
            r"^(\d{4})\-(\d{2})\-(\d{2}) (\d{2}):(\d{2}):(\d{2})$",
        ]
        .iter()
        .map(|r| regex::Regex::new(r).unwrap())
        .collect()
    });
    for re in RES.iter() {
        if let Some(c) = re.captures(datetime) {
            let g = |i: usize| c.get(i).map(|m| m.as_str().parse::<u32>().unwrap_or(0));
            let year = g(1).unwrap_or(0) as i32;
            let month = g(2).unwrap_or(if default_to_max { 12 } else { 1 });
            let day = g(3).unwrap_or_else(|| {
                if default_to_max {
                    chrono::NaiveDate::from_ymd_opt(year, month + 1, 1)
                        .or_else(|| chrono::NaiveDate::from_ymd_opt(year + 1, 1, 1))
                        .and_then(|d| d.pred_opt())
                        .map(|d| chrono::Datelike::day(&d))
                        .unwrap_or(31)
                } else {
                    1
                }
            });
            let hour = g(4).unwrap_or(if default_to_max { 23 } else { 0 });
            let minute = g(5).unwrap_or(if default_to_max { 59 } else { 0 });
            let second = g(6).unwrap_or(if default_to_max { 59 } else { 0 });
            return format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}");
        }
    }
    // date_create( $datetime, wp_timezone() ) then format in the site timezone.
    let has_tz = datetime.ends_with('Z') || datetime.ends_with('z') || {
        let tail = datetime
            .get(datetime.len().saturating_sub(6)..)
            .unwrap_or("");
        (tail.starts_with('+') || tail.starts_with('-')) && tail.contains(':')
    };
    if has_tz && let Ok(dt) = chrono::DateTime::parse_from_rfc3339(datetime) {
        let utc = dt
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        return rf_l10n::get_date_from_gmt(ctx, &utc, "Y-m-d H:i:s");
    }
    let norm = datetime.replace('T', " ");
    for f in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(d) = chrono::NaiveDateTime::parse_from_str(&norm, f) {
            return d.format("%Y-%m-%d %H:%M:%S").to_string();
        }
    }
    match rf_l10n::strtotime(datetime, ctx.time()) {
        Some(ts) => crate::api::gmdate_mysql(ts),
        None => "1970-01-01 00:00:00".into(),
    }
}

/// `WP_Tax_Query` (SQL generation).
#[derive(Default)]
struct TaxQuery {
    aliases: Vec<String>,
    has_queries: bool,
}

struct Clause {
    taxonomy: String,
    terms: Vec<Value>,
    field: String,
    operator: String,
    include_children: bool,
    alias: Option<String>,
}

fn is_first_order(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.is_empty()
                || ["terms", "taxonomy", "include_children", "field", "operator"]
                    .iter()
                    .any(|k| m.contains_key(*k))
        }
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

impl TaxQuery {
    fn get_sql(&mut self, ctx: &Ctx, tq: &Value, posts: &str) -> RfResult<(String, String)> {
        let (join, where_) = self.sql_for_query(ctx, tq, 0, posts)?;
        Ok((
            join,
            if where_.is_empty() {
                where_
            } else {
                format!(" AND {where_}")
            },
        ))
    }

    fn sql_for_query(
        &mut self,
        ctx: &Ctx,
        query: &Value,
        depth: usize,
        posts: &str,
    ) -> RfResult<(String, String)> {
        let Value::Object(m) = query else {
            return Ok((String::new(), String::new()));
        };
        let indent = "  ".repeat(depth);
        let relation = m
            .get("relation")
            .map(|r| {
                if to_php_string(r).eq_ignore_ascii_case("OR") {
                    "OR"
                } else {
                    "AND"
                }
            })
            .unwrap_or("AND");
        let mut joins: Vec<String> = Vec::new();
        let mut wheres: Vec<String> = Vec::new();
        let mut siblings_alias: Option<String> = None;
        for (k, clause) in m {
            if k == "relation" || !(clause.is_object() || clause.is_array()) {
                continue;
            }
            if is_first_order(clause) {
                self.has_queries = true;
                let mut c = Clause {
                    taxonomy: clause
                        .get("taxonomy")
                        .map(to_php_string)
                        .unwrap_or_default(),
                    terms: clause.get("terms").map(to_array_values).unwrap_or_default(),
                    field: clause
                        .get("field")
                        .map(to_php_string)
                        .unwrap_or_else(|| "term_id".into()),
                    operator: clause
                        .get("operator")
                        .map(to_php_string)
                        .unwrap_or_else(|| "IN".into())
                        .to_uppercase(),
                    include_children: clause.get("include_children").map(truthy).unwrap_or(true),
                    alias: None,
                };
                let (j, w) =
                    self.sql_for_clause(ctx, &mut c, relation, &mut siblings_alias, posts)?;
                wheres.push(w);
                if !j.is_empty() {
                    joins.push(j);
                }
            } else {
                let (j, w) = self.sql_for_query(ctx, clause, depth + 1, posts)?;
                wheres.push(w);
                if !j.is_empty() {
                    joins.push(j);
                }
            }
        }
        let wheres: Vec<String> = wheres.into_iter().filter(|w| !w.is_empty()).collect();
        let mut uj: Vec<String> = Vec::new();
        for j in joins {
            if !uj.contains(&j) {
                uj.push(j);
            }
        }
        let join = uj.join(" ");
        let where_ = if wheres.is_empty() {
            String::new()
        } else {
            format!(
                "( \n  {indent}{}\n{indent})",
                wheres.join(&format!(" \n  {indent}{relation} \n  {indent}"))
            )
        };
        Ok((join, where_))
    }

    fn sql_for_clause(
        &mut self,
        ctx: &Ctx,
        c: &mut Clause,
        parent_relation: &str,
        sibling_alias: &mut Option<String>,
        posts: &str,
    ) -> RfResult<(String, String)> {
        let db = ctx.db();
        let tr = db.term_relationships();
        let tt = db.term_taxonomy();
        // clean_query
        let ok = if c.taxonomy.is_empty() {
            if c.field != "term_taxonomy_id" {
                false
            } else {
                c.include_children = false;
                true
            }
        } else {
            rf_models::taxonomies::taxonomy_exists(ctx, &c.taxonomy)
        };
        if !ok {
            return Ok((String::new(), "0 = 1".into()));
        }
        let mut ids: Vec<u64>;
        let mut strs: Vec<String> = Vec::new();
        if c.field == "slug" || c.field == "name" {
            for t in &c.terms {
                let s = to_php_string(t);
                if !strs.contains(&s) {
                    strs.push(s);
                }
            }
            ids = vec![];
        } else {
            ids = crate::util::wp_parse_id_list(&Value::Array(c.terms.clone()));
        }
        if !c.taxonomy.is_empty()
            && rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &c.taxonomy)
            && c.include_children
        {
            match self.transform(ctx, c, &ids, &strs, "term_id")? {
                Some(t) => ids = t,
                None => return Ok((String::new(), "0 = 1".into())),
            }
            strs.clear();
            c.field = "term_id".into();
            let mut children = Vec::new();
            for t in &ids {
                if let Ok(ch) = rf_models::terms::get_term_children(ctx, *t, &c.taxonomy)? {
                    children.extend(ch);
                }
                children.push(*t);
            }
            ids = children;
        }
        let terms = match self.transform(ctx, c, &ids, &strs, "term_taxonomy_id")? {
            Some(t) => t,
            None => return Ok((String::new(), "0 = 1".into())),
        };
        let terms_s = join_ids(&terms);
        let mut join = String::new();
        let where_ = match c.operator.as_str() {
            "IN" => {
                if terms.is_empty() {
                    return Ok((String::new(), "0 = 1".into()));
                }
                let alias = match (parent_relation, sibling_alias.clone()) {
                    ("OR", Some(a)) => a,
                    _ => {
                        let i = self.aliases.len();
                        let alias = if i > 0 { format!("tt{i}") } else { tr.clone() };
                        self.aliases.push(alias.clone());
                        join = format!(
                            " LEFT JOIN {tr}{} ON ({posts}.ID = {alias}.object_id)",
                            if i > 0 {
                                format!(" AS {alias}")
                            } else {
                                String::new()
                            }
                        );
                        if sibling_alias.is_none() {
                            *sibling_alias = Some(alias.clone());
                        }
                        alias
                    }
                };
                c.alias = Some(alias.clone());
                format!("{alias}.term_taxonomy_id IN ({terms_s})")
            }
            "NOT IN" => {
                if terms.is_empty() {
                    return Ok((String::new(), String::new()));
                }
                format!(
                    "{posts}.ID NOT IN (\n\t\t\t\tSELECT object_id\n\t\t\t\tFROM {tr}\n\t\t\t\tWHERE term_taxonomy_id IN ({terms_s})\n\t\t\t)"
                )
            }
            "AND" => {
                if terms.is_empty() {
                    return Ok((String::new(), String::new()));
                }
                format!(
                    "(\n\t\t\t\tSELECT COUNT(1)\n\t\t\t\tFROM {tr}\n\t\t\t\tWHERE term_taxonomy_id IN ({terms_s})\n\t\t\t\tAND object_id = {posts}.ID\n\t\t\t) = {}",
                    terms.len()
                )
            }
            op @ ("NOT EXISTS" | "EXISTS") => format!(
                "{op} (\n\t\t\t\t\tSELECT 1\n\t\t\t\t\tFROM {tr}\n\t\t\t\t\tINNER JOIN {tt}\n\t\t\t\t\tON {tt}.term_taxonomy_id = {tr}.term_taxonomy_id\n\t\t\t\t\tWHERE {tt}.taxonomy = {}\n\t\t\t\t\tAND {tr}.object_id = {posts}.ID\n\t\t\t\t)",
                sql_quote(&c.taxonomy)
            ),
            _ => String::new(),
        };
        Ok((join, where_))
    }

    /// `WP_Tax_Query::transform_query()`: `None` = WP_Error (no results).
    fn transform(
        &self,
        ctx: &Ctx,
        c: &Clause,
        ids: &[u64],
        strs: &[String],
        resulting: &str,
    ) -> RfResult<Option<Vec<u64>>> {
        let is_str = c.field == "slug" || c.field == "name";
        if (is_str && strs.is_empty()) || (!is_str && ids.is_empty()) {
            return Ok(Some(vec![]));
        }
        if c.field == resulting {
            return Ok(Some(ids.to_vec()));
        }
        let ids: Vec<u64> = ids.iter().copied().filter(|i| *i != 0).collect();
        let strs: Vec<String> = strs
            .iter()
            .filter(|s| !s.is_empty() && *s != "0")
            .cloned()
            .collect();
        if (is_str && strs.is_empty()) || (!is_str && ids.is_empty()) {
            return Ok(Some(vec![]));
        }
        let db = ctx.db();
        let (t, tt) = (db.terms(), db.term_taxonomy());
        let col = if resulting == "term_id" {
            "t.term_id"
        } else {
            "tt.term_taxonomy_id"
        };
        let mut params: Vec<DbValue> = vec![DbValue::from(c.taxonomy.clone())];
        let cond = match c.field.as_str() {
            "slug" => {
                let sl: Vec<String> = strs
                    .iter()
                    .map(|s| rf_formatting::sanitize::sanitize_title(ctx, s, "", "save"))
                    .collect();
                params.extend(sl.iter().cloned().map(DbValue::from));
                format!("t.slug IN ({})", rf_core::db::placeholders(sl.len()))
            }
            "name" => {
                params.extend(strs.iter().cloned().map(DbValue::from));
                format!("t.name IN ({})", rf_core::db::placeholders(strs.len()))
            }
            "term_taxonomy_id" => format!("tt.term_taxonomy_id IN ({})", join_ids(&ids)),
            _ => format!("t.term_id IN ({})", join_ids(&ids)),
        };
        let tax_cond = if c.taxonomy.is_empty() {
            "? = ?".to_string()
        } else {
            "tt.taxonomy = ?".to_string()
        };
        if c.taxonomy.is_empty() {
            params.insert(0, DbValue::from(""));
        }
        let sql = format!(
            "SELECT {col} AS r FROM {t} AS t INNER JOIN {tt} AS tt ON t.term_id = tt.term_id WHERE {tax_cond} AND {cond}"
        );
        let found: Vec<u64> = match db.get_col(&sql, DbParams::Positional(params)) {
            Ok(v) => v,
            Err(rf_core::RfError::Db(e)) => {
                tracing::warn!(error = %e, "WP_Tax_Query database error");
                vec![]
            }
            Err(e) => return Err(e),
        }
        .iter()
            .filter_map(|s| s.parse().ok())
            .collect();
        let requested = if is_str { strs.len() } else { ids.len() };
        if c.operator == "AND" && found.len() < requested {
            return Ok(None);
        }
        Ok(Some(found))
    }
}

/// `fields => ids` convenience.
pub fn query_ids(ctx: &Ctx, args: &Map<String, Value>) -> RfResult<(Vec<u64>, u64)> {
    let mut a = args.clone();
    a.insert("fields".into(), json!("ids"));
    let r = query(ctx, &a)?;
    Ok((r.ids, r.found_posts))
}
