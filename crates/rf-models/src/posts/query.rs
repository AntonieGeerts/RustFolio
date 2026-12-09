//! Post lists: `get_posts()`, `get_children()`, `get_pages()`, `get_page_by_path()`,
//! `get_page_children()`, `get_page_hierarchy()`, `get_page_uri()`,
//! `get_post_ancestors()`, `get_all_page_ids()`.
//!
//! [`PostQuery`] is a direct-SQL subset of `WP_Query` producing the same WHERE / ORDER BY
//! / LIMIT clauses WordPress generates for these args (`post_type` incl. `any`,
//! `post_status` incl. `any`, `post__in`, `post__not_in`, `post_parent`,
//! `post_parent__in`, `post_parent__not_in`, `author`, `author__in`, `author__not_in`,
//! `name`, `post_name__in`, `post_mime_type`, `meta_key` / `meta_value`, `cat` /
//! `category`, `orderby` (string list or field → order map), `order`, `posts_per_page`,
//! `offset`, `paged`, `nopaging`), plus `tax_query` (a `WP_Tax_Query` port: nested
//! relations, `field` term_id/slug/name/term_taxonomy_id, operators IN / NOT IN / AND /
//! EXISTS / NOT EXISTS, `include_children`), `tag` / `tag_id`, and the search `s`
//! (`WP_Query::parse_search()` incl. stopwords, exclusion prefix, `sentence`, `exact`,
//! `search_columns`, relevance ordering). The full `WP_Query` (meta/date queries, `posts_*`
//! filters, sticky handling) lives in rf-query, which installs its `get_posts()` in
//! [`super::ContentBridges::get_posts`]; [`get_posts`] then routes through it.

use super::formatting::{sanitize_key_raw, sanitize_title_for_query, wp_parse_id_list, wp_parse_list};
use super::{get_post, update_post_cache};
use crate::post_types::{get_post_stati, get_post_types};
use crate::types::Post;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// SQL-escape a string literal (`esc_sql` / `$wpdb->_real_escape` for utf8mb4).
pub fn esc_sql(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            '"' => o.push_str("\\\""),
            '\0' => o.push_str("\\0"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\x1a' => o.push_str("\\Z"),
            _ => o.push(c),
        }
    }
    o
}

fn get(args: &Map<String, Value>, k: &str) -> Value {
    args.get(k).cloned().unwrap_or(Value::Null)
}

fn non_empty(v: &Value) -> bool {
    truthy(v)
}

/// A `WP_Query`-args driven post query (see module docs for the supported subset).
#[derive(Debug, Clone, Default)]
pub struct PostQuery {
    pub args: Map<String, Value>,
    /// The generated SQL (`$wp_query->request`).
    pub request: String,
}

impl PostQuery {
    pub fn new(args: Value) -> Self {
        PostQuery { args: args.as_object().cloned().unwrap_or_default(), request: String::new() }
    }

    fn post_status_where(&self, ctx: &Ctx, posts: &str) -> String {
        let q = get(&self.args, "post_status");
        if !non_empty(&q) {
            // Default (no explicit status): public statuses (+ private for the author
            // is handled by rf-query's full WP_Query).
            let mut parts: Vec<String> = Vec::new();
            for s in crate::post_types::get_post_stati_objects(ctx, &json!({"public": true}), "and") {
                parts.push(format!("{posts}.post_status = '{}'", s.name));
            }
            return if parts.is_empty() { String::new() } else { format!(" AND (({}))", parts.join(" OR ")) };
        }
        let list: Vec<String> = match &q {
            Value::Array(a) => a.iter().map(to_php_string).collect(),
            other => {
                let s: String =
                    to_php_string(other).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ',' | '-')).collect();
                s.split(',').map(str::to_string).collect()
            }
        };
        let mut wheres: Vec<String> = Vec::new();
        if list.iter().any(|s| s == "any") {
            let mut e: Vec<String> = Vec::new();
            for st in get_post_stati(ctx, &json!({"exclude_from_search": true}), "and") {
                if !list.contains(&st) {
                    e.push(format!("{posts}.post_status <> '{st}'"));
                }
            }
            if !e.is_empty() {
                wheres.push(format!("({})", e.join(" AND ")));
            }
        } else {
            let mut r: Vec<String> = Vec::new();
            for st in get_post_stati(ctx, &Value::Null, "and") {
                if list.contains(&st) {
                    r.push(format!("{posts}.post_status = '{st}'"));
                }
            }
            if !r.is_empty() {
                wheres.push(format!("({})", r.join(" OR ")));
            }
        }
        if wheres.is_empty() { String::new() } else { format!(" AND ({})", wheres.join(" OR ")) }
    }

    /// `WP_Query::parse_order()`.
    fn parse_order(v: &Value) -> &'static str {
        match v {
            Value::String(s) if !s.is_empty() && s != "0"
                && s.to_uppercase() == "ASC" => {
                    "ASC"
                }
            _ => "DESC",
        }
    }

    /// `WP_Query::parse_orderby()` for the supported subset (`None` = PHP false / '').
    fn parse_orderby(&self, ctx: &Ctx, orderby: &str, posts: &str, postmeta: &str, meta_key: &str) -> Option<String> {
        const ALLOWED: &[&str] = &[
            "post_name", "post_author", "post_date", "post_title", "post_modified", "post_parent", "post_type", "name",
            "author", "date", "title", "modified", "parent", "type", "ID", "menu_order", "comment_count", "rand",
            "post__in", "post_parent__in", "post_name__in",
        ];
        static RAND_SEED: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)RAND\(([0-9]+)\)").unwrap());
        let mut orderby = orderby.to_string();
        let mut rand_with_seed = false;
        if let Some(c) = RAND_SEED.captures(&orderby) {
            orderby = format!("RAND({})", rf_core::php::intval(&c[1]));
            rand_with_seed = true;
        }
        let has_meta = !meta_key.is_empty();
        let allowed = rand_with_seed
            || ALLOWED.contains(&orderby.as_str())
            || (has_meta && (orderby == meta_key || orderby == "meta_value" || orderby == "meta_value_num"));
        if !allowed {
            return None;
        }
        let a = &self.args;
        let clause = match orderby.as_str() {
            "post_name" | "post_author" | "post_date" | "post_title" | "post_modified" | "post_parent" | "post_type"
            | "ID" | "menu_order" | "comment_count" => format!("{posts}.{orderby}"),
            "rand" => "RAND()".to_string(),
            o if has_meta && (o == meta_key || o == "meta_value") => format!("{postmeta}.meta_value"),
            "meta_value_num" if has_meta => format!("{postmeta}.meta_value+0"),
            "post__in" => {
                let ids: Vec<String> = wp_parse_list(&get(a, "post__in")).iter().map(|v| rf_core::php::absint(v).to_string()).collect();
                if ids.is_empty() {
                    return None;
                }
                format!("FIELD({posts}.ID,{})", ids.join(","))
            }
            "post_parent__in" => {
                let ids: Vec<String> =
                    wp_parse_list(&get(a, "post_parent__in")).iter().map(|v| rf_core::php::absint(v).to_string()).collect();
                if ids.is_empty() {
                    return None;
                }
                format!("FIELD( {posts}.post_parent,{} )", ids.join(", "))
            }
            "post_name__in" => {
                let names: Vec<String> = wp_parse_list(&get(a, "post_name__in"))
                    .iter()
                    .map(|v| sanitize_title_for_query(ctx, &to_php_string(v)))
                    .collect();
                if names.is_empty() {
                    return None;
                }
                format!("FIELD( {posts}.post_name,'{}' )", names.join("','"))
            }
            _ if rand_with_seed => orderby.clone(),
            _ => format!("{posts}.post_{}", sanitize_key_raw(&orderby)),
        };
        Some(clause)
    }

    /// The ORDER BY clause, built exactly like `WP_Query::get_posts()`.
    fn orderby_clause(&self, ctx: &Ctx, posts: &str, postmeta: &str, meta_key: &str) -> String {
        let a = &self.args;
        let ob = get(a, "orderby");
        let rand = ob == json!("rand");
        let mut order: &str = match a.get("order") {
            None | Some(Value::Null) => {
                if rand {
                    ""
                } else {
                    "DESC"
                }
            }
            Some(v) => {
                if rand {
                    ""
                } else {
                    Self::parse_order(v)
                }
            }
        };
        if matches!(&ob, Value::String(s) if ["post__in", "post_name__in", "post_parent__in"].contains(&s.as_str())) {
            order = "";
        }
        if !truthy(&ob) {
            return if matches!(ob, Value::Array(_) | Value::Bool(false)) || matches!(&ob, Value::Object(m) if m.is_empty()) {
                String::new()
            } else {
                format!("{posts}.post_date {order}")
            };
        }
        if ob == json!("none") {
            return String::new();
        }
        let mut parts: Vec<String> = Vec::new();
        match &ob {
            Value::Object(m) => {
                for (k, dir) in m {
                    let key = rf_core::util::urldecode(k);
                    if let Some(p) = self.parse_orderby(ctx, &key, posts, postmeta, meta_key) {
                        parts.push(format!("{p} {}", Self::parse_order(dir)));
                    }
                }
                parts.join(", ")
            }
            Value::Array(list) => {
                // A PHP list: keys are 0..n, values are the order.
                for (i, dir) in list.iter().enumerate() {
                    if let Some(p) = self.parse_orderby(ctx, &i.to_string(), posts, postmeta, meta_key) {
                        parts.push(format!("{p} {}", Self::parse_order(dir)));
                    }
                }
                parts.join(", ")
            }
            other => {
                let s = rf_core::util::urldecode(&to_php_string(other));
                for f in s.split(' ') {
                    if let Some(p) = self.parse_orderby(ctx, f, posts, postmeta, meta_key) {
                        parts.push(p);
                    }
                }
                let mut out = parts.join(&format!(" {order}, "));
                if out.is_empty() {
                    out = format!("{posts}.post_date {order}");
                } else if !order.is_empty() {
                    out.push(' ');
                    out.push_str(order);
                }
                out
            }
        }
    }

    /// Build the SQL (`WP_Query::get_posts()` subset). `fields`: the SELECT list.
    pub fn build_sql(&mut self, ctx: &Ctx, fields: &str) -> String {
        let db = ctx.db();
        let posts = db.posts();
        let postmeta = db.postmeta();
        let a = &self.args;
        let mut join = String::new();
        let mut wh = String::new();
        let mut groupby = false;
        let ids_sql = |ids: &[u64]| ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        let absint_list = |v: &Value| -> Vec<u64> { wp_parse_list(v).iter().map(rf_core::php::absint).collect() };
        let unique_sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids.dedup();
            ids
        };

        // name / post_name__in.
        let name = to_php_string(&get(a, "name"));
        let post_name_in = get(a, "post_name__in");
        if !name.is_empty() {
            let n = sanitize_title_for_query(ctx, &name);
            wh.push_str(&format!(" AND {posts}.post_name = '{}'", esc_sql(&n)));
        } else if matches!(post_name_in, Value::Array(ref l) if !l.is_empty()) {
            let mut names: Vec<String> =
                wp_parse_list(&post_name_in).iter().map(|v| sanitize_title_for_query(ctx, &to_php_string(v))).collect();
            names.sort();
            names.dedup();
            let names: Vec<String> = names.iter().map(|n| esc_sql(n)).collect();
            wh.push_str(&format!(" AND {posts}.post_name IN ('{}')", names.join("','")));
        }
        // p / post__in / post__not_in.
        let p = value_intval(&get(a, "p"));
        let page_id = value_intval(&get(a, "page_id"));
        if p != 0 {
            wh.push_str(&format!(" AND {posts}.ID = {p}"));
        } else if non_empty(&get(a, "post__in")) {
            let l = unique_sorted(absint_list(&get(a, "post__in")));
            wh.push_str(&format!(" AND {posts}.ID IN ({})", ids_sql(&l)));
        } else if non_empty(&get(a, "post__not_in")) {
            let mut l = absint_list(&get(a, "post__not_in"));
            l.sort_unstable();
            wh.push_str(&format!(" AND {posts}.ID NOT IN ({})", ids_sql(&l)));
        }
        // post_parent / post_parent__in / post_parent__not_in.
        let parent = get(a, "post_parent");
        if !parent.is_null() && rf_core::php::is_numeric(&to_php_string(&parent)) {
            wh.push_str(&format!(" AND {posts}.post_parent = {} ", value_intval(&parent)));
        } else if non_empty(&get(a, "post_parent__in")) {
            let l = unique_sorted(absint_list(&get(a, "post_parent__in")));
            wh.push_str(&format!(" AND {posts}.post_parent IN ({})", ids_sql(&l)));
        } else if non_empty(&get(a, "post_parent__not_in")) {
            let mut l = absint_list(&get(a, "post_parent__not_in"));
            l.sort_unstable();
            wh.push_str(&format!(" AND {posts}.post_parent NOT IN ({})", ids_sql(&l)));
        }
        if page_id != 0 {
            wh.push_str(&format!(" AND {posts}.ID = {page_id}"));
        }
        // Category (tax query on `category`, children included).
        let cat = {
            let c = get(a, "cat");
            if non_empty(&c) { c } else { get(a, "category") }
        };
        if non_empty(&cat) && p == 0 && page_id == 0 && name.is_empty() {
            let (mut cat_in, mut cat_not_in) = (Vec::new(), Vec::new());
            for v in wp_parse_list(&cat) {
                let n = value_intval(&v);
                if n > 0 {
                    cat_in.push(n);
                } else if n < 0 {
                    cat_not_in.push(-n);
                }
            }
            let tr = db.term_relationships();
            let mut clauses: Vec<String> = Vec::new();
            if !cat_in.is_empty() {
                let tt = category_tt_ids_with_children(ctx, &cat_in);
                join.push_str(&format!(" LEFT JOIN {tr} ON ({posts}.ID = {tr}.object_id)"));
                clauses.push(if tt.is_empty() { "0 = 1".to_string() } else { format!("{tr}.term_taxonomy_id IN ({})", ids_sql(&tt)) });
            }
            if !cat_not_in.is_empty() {
                let tt = category_tt_ids_with_children(ctx, &cat_not_in);
                if !tt.is_empty() {
                    clauses.push(format!(
                        "{posts}.ID NOT IN ( SELECT object_id FROM {tr} WHERE term_taxonomy_id IN ({}) )",
                        ids_sql(&tt)
                    ));
                }
            }
            if !clauses.is_empty() {
                wh.push_str(&format!(" AND ( {} )", clauses.join(" AND ")));
                groupby = true;
            }
        }
        // tax_query / tag / tag_id (WP_Tax_Query).
        let tax_queries = self.tax_queries();
        if !tax_queries.is_empty() {
            let mut tq = TaxQuerySql { aliases: Vec::new(), posts: posts.clone(), tr: db.term_relationships(), tt: db.term_taxonomy() };
            let rel = to_php_string(&get(a, "tax_query").get("relation").cloned().unwrap_or(Value::Null)).to_uppercase();
            let (j, w) = tq.query_sql(ctx, &tax_queries, if rel == "OR" { "OR" } else { "AND" });
            join.push_str(&j);
            if !w.is_empty() {
                wh.push_str(&format!(" AND {w}"));
            }
            groupby = true;
        }
        // Search.
        let mut search_orderby_title: Vec<String> = Vec::new();
        let mut search_terms_count = 1usize;
        if non_empty(&get(a, "s")) {
            let (sql, titles, n) = self.parse_search(ctx, &posts);
            wh.push_str(&sql);
            search_orderby_title = titles;
            search_terms_count = n;
        }
        // Authors.
        let mut author_in: Vec<u64> = absint_list(&get(a, "author__in"));
        let mut author_not_in: Vec<u64> = absint_list(&get(a, "author__not_in"));
        let author = get(a, "author");
        if non_empty(&author) && to_php_string(&author) != "0" {
            static SPLIT: once_cell::sync::Lazy<regex::Regex> =
                once_cell::sync::Lazy::new(|| regex::Regex::new(r"[,\s]+").unwrap());
            let s = rf_core::util::urldecode(&to_php_string(&author));
            let mut authors: Vec<i64> = SPLIT.split(&s).map(rf_core::php::intval).collect();
            authors.sort_unstable();
            authors.dedup();
            for n in authors {
                if n > 0 {
                    author_in.push(n as u64);
                } else {
                    author_not_in.push(n.unsigned_abs());
                }
            }
        }
        if !author_not_in.is_empty() {
            let l = unique_sorted(author_not_in.clone());
            wh.push_str(&format!(" AND {posts}.post_author NOT IN ({}) ", ids_sql(&l)));
        } else if !author_in.is_empty() {
            let l = unique_sorted(author_in.clone());
            wh.push_str(&format!(" AND {posts}.post_author IN ({}) ", ids_sql(&l)));
        }
        // Mime type.
        let mime = get(a, "post_mime_type");
        if !mime.is_null() && !to_php_string(&mime).is_empty() {
            let list: Vec<String> = match &mime {
                Value::Array(v) => v.iter().map(to_php_string).collect(),
                other => vec![to_php_string(other)],
            };
            wh.push_str(&super::counts::wp_post_mime_type_where(&list, &posts));
        }
        // Meta key / value.
        let meta_key = to_php_string(&get(a, "meta_key"));
        let meta_value = get(a, "meta_value");
        if !meta_key.is_empty() {
            join.push_str(&format!(" INNER JOIN {postmeta} ON ( {posts}.ID = {postmeta}.post_id )"));
            if !(meta_value.is_null() || to_php_string(&meta_value).is_empty()) {
                wh.push_str(&format!(
                    " AND ( ( {postmeta}.meta_key = '{}' AND {postmeta}.meta_value = '{}' ) )",
                    esc_sql(&meta_key),
                    esc_sql(&to_php_string(&meta_value))
                ));
            } else {
                wh.push_str(&format!(" AND ( {postmeta}.meta_key = '{}' )", esc_sql(&meta_key)));
            }
            groupby = true;
        }
        // Post type.
        let pt = get(a, "post_type");
        let pt_list: Vec<String> = match &pt {
            Value::Array(v) => v.iter().map(|x| sanitize_key_raw(&to_php_string(x))).collect(),
            Value::Null => vec!["post".into()],
            other => {
                let s = to_php_string(other);
                if s.is_empty() { vec!["post".into()] } else { vec![s] }
            }
        };
        if pt_list.len() == 1 && pt_list[0] == "any" {
            let types = get_post_types(ctx, &json!({"exclude_from_search": false}), "and");
            if types.is_empty() {
                wh.push_str(" AND 1=0 ");
            } else {
                let l: Vec<String> = types.iter().map(|t| format!("'{}'", esc_sql(t))).collect();
                wh.push_str(&format!(" AND {posts}.post_type IN ({})", l.join(", ")));
            }
        } else if pt_list.len() > 1 {
            let mut sorted = pt_list.clone();
            sorted.sort();
            let l: Vec<String> = sorted.iter().map(|t| format!("'{}'", esc_sql(t))).collect();
            wh.push_str(&format!(" AND {posts}.post_type IN ({})", l.join(", ")));
        } else {
            wh.push_str(&format!(" AND {posts}.post_type = '{}'", esc_sql(&sanitize_key_raw(&pt_list[0]))));
        }
        wh.push_str(&self.post_status_where(ctx, &posts));

        let mut orderby = self.orderby_clause(ctx, &posts, &postmeta, &meta_key);
        if non_empty(&get(a, "s")) {
            let ob = get(a, "orderby");
            if (!search_orderby_title.is_empty() && !truthy(&ob)) || ob == json!("relevance") {
                let so = self.parse_search_order(&posts, &search_orderby_title, search_terms_count);
                if !so.is_empty() {
                    orderby = if orderby.is_empty() { so } else { format!("{so}, {orderby}") };
                }
            }
        }
        // Limits.
        // Singular queries (`name`, `p`, `page_id`, `pagename`, `attachment_id`) are not paged.
        let is_singular = ["name", "p", "page_id", "pagename", "attachment_id", "attachment"]
            .iter()
            .any(|k| non_empty(&get(a, k)));
        let nopaging = truthy(&get(a, "nopaging")) || is_singular;
        let ppp = {
            let v = get(a, "posts_per_page");
            if v.is_null() || to_php_string(&v).is_empty() {
                rf_core::options::get_option_i64(ctx, "posts_per_page")
            } else {
                value_intval(&v)
            }
        };
        let mut limits = String::new();
        if !nopaging && ppp != -1 {
            let ppp = if ppp < -1 { ppp.abs() } else if ppp == 0 { 1 } else { ppp };
            let off_v = get(a, "offset");
            let offset = if !off_v.is_null() && !to_php_string(&off_v).is_empty() && rf_core::php::is_numeric(&to_php_string(&off_v)) {
                value_intval(&off_v).max(0)
            } else {
                let paged = value_intval(&get(a, "paged")).max(1);
                (paged - 1) * ppp
            };
            limits = format!("LIMIT {offset}, {ppp}");
        }
        let gb = if groupby { format!("GROUP BY {posts}.ID") } else { String::new() };
        let ob = if orderby.is_empty() { String::new() } else { format!("ORDER BY {orderby}") };
        let sql = format!("SELECT {fields} FROM {posts}{join} WHERE 1=1{wh} {gb} {ob} {limits}");
        let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
        self.request = sql.clone();
        sql
    }

    /// The first-order and nested `tax_query` clauses (plus `tag` / `tag_id`), as values.
    fn tax_queries(&self) -> Vec<Value> {
        let a = &self.args;
        let mut out: Vec<Value> = Vec::new();
        if let Some(tq) = a.get("tax_query").filter(|v| truthy(v)) {
            let items: Vec<(String, Value)> = match tq {
                Value::Array(v) => v.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
                Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                _ => Vec::new(),
            };
            for (k, v) in items {
                if k == "relation" || !(v.is_object() || v.is_array()) {
                    continue;
                }
                out.push(v);
            }
        }
        let tag_id = value_intval(&get(a, "tag_id"));
        if tag_id > 0 {
            out.push(json!({"taxonomy": "post_tag", "terms": [tag_id], "field": "term_id"}));
        }
        let tag = to_php_string(&get(a, "tag"));
        if !tag.is_empty() {
            let tag = sanitize_tag_list(&tag);
            if tag.contains(',') {
                let t: Vec<&str> = tag.split(',').filter(|s| !s.is_empty()).collect();
                out.push(json!({"taxonomy": "post_tag", "terms": t, "field": "slug"}));
            } else if tag.contains('+') {
                for t in tag.split('+').filter(|s| !s.is_empty()) {
                    out.push(json!({"taxonomy": "post_tag", "terms": [t], "field": "slug"}));
                }
            } else {
                out.push(json!({"taxonomy": "post_tag", "terms": [tag], "field": "slug"}));
            }
        }
        out
    }

    /// `WP_Query::parse_search( $q )` → (SQL, `search_orderby_title`, `search_terms_count`).
    fn parse_search(&self, ctx: &Ctx, posts: &str) -> (String, Vec<String>, usize) {
        let a = &self.args;
        let s = to_php_string(&get(a, "s")).replace(['\r', '\n'], "");
        let mut count = 1usize;
        let terms: Vec<String> = if non_empty(&get(a, "sentence")) {
            vec![s.clone()]
        } else {
            let matches = tokenize_search(&s);
            if matches.is_empty() {
                vec![s.clone()]
            } else {
                count = matches.len();
                let t = parse_search_terms(ctx, &matches);
                if t.is_empty() || t.len() > 9 { vec![s.clone()] } else { t }
            }
        };
        let n = if non_empty(&get(a, "exact")) { "" } else { "%" };
        let default_cols = ["post_title", "post_excerpt", "post_content"];
        let sc = get(a, "search_columns");
        let mut cols: Vec<Value> = if truthy(&sc) {
            match sc {
                Value::Array(v) => v,
                other => vec![other],
            }
        } else {
            default_cols.iter().map(|c| json!(c)).collect()
        };
        if rf_core::hooks::has_filter(ctx, "post_search_columns") {
            let r = apply_filters(ctx, "post_search_columns", Value::Array(cols.clone()), &[json!(s), Value::Object(self.args.clone())]);
            cols = match r {
                Value::Array(v) => v,
                Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
                _ => Vec::new(),
            };
        }
        let mut cols: Vec<String> = cols.iter().map(to_php_string).filter(|c| default_cols.contains(&c.as_str())).collect();
        if cols.is_empty() {
            cols = default_cols.iter().map(|c| c.to_string()).collect();
        }
        let prefix = to_php_string(&apply_filters(ctx, "wp_query_search_exclusion_prefix", json!("-"), &[]));
        let mut search = String::new();
        let mut searchand = "";
        let mut titles: Vec<String> = Vec::new();
        for term in &terms {
            let exclude = !prefix.is_empty() && prefix != "0" && term.starts_with(&prefix);
            let (like_op, andor_op, term) = if exclude {
                ("NOT LIKE", "AND", term.chars().skip(1).collect::<String>())
            } else {
                ("LIKE", "OR", term.clone())
            };
            if !n.is_empty() && !exclude {
                titles.push(format!("{posts}.post_title LIKE '{}'", esc_sql(&format!("%{}%", rf_core::db::esc_like(&term)))));
            }
            let like = esc_sql(&format!("{n}{}{n}", rf_core::db::esc_like(&term)));
            let parts: Vec<String> = cols.iter().map(|c| format!("({posts}.{c} {like_op} '{like}')")).collect();
            search.push_str(&format!("{searchand}({})", parts.join(&format!(" {andor_op} "))));
            searchand = " AND ";
        }
        if !search.is_empty() {
            search = format!(" AND ({search}) ");
            if !crate::users::is_user_logged_in(ctx) {
                search.push_str(&format!(" AND ({posts}.post_password = '') "));
            }
        }
        (search, titles, count)
    }

    /// `WP_Query::parse_search_order( $q )`.
    fn parse_search_order(&self, posts: &str, titles: &[String], terms_count: usize) -> String {
        if terms_count > 1 {
            let s = to_php_string(&get(&self.args, "s"));
            static NEG: once_cell::sync::Lazy<regex::Regex> =
                once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?:\s|^)-").unwrap());
            let like = if NEG.is_match(&s) { String::new() } else { esc_sql(&format!("%{}%", rf_core::db::esc_like(&s))) };
            let mut ob = String::new();
            if !like.is_empty() {
                ob.push_str(&format!("WHEN {posts}.post_title LIKE '{like}' THEN 1 "));
            }
            if titles.len() < 7 {
                ob.push_str(&format!("WHEN {} THEN 2 ", titles.join(" AND ")));
                if titles.len() > 1 {
                    ob.push_str(&format!("WHEN {} THEN 3 ", titles.join(" OR ")));
                }
            }
            if !like.is_empty() {
                ob.push_str(&format!("WHEN {posts}.post_excerpt LIKE '{like}' THEN 4 "));
                ob.push_str(&format!("WHEN {posts}.post_content LIKE '{like}' THEN 5 "));
            }
            if ob.is_empty() { ob } else { format!("(CASE {ob}ELSE 6 END)") }
        } else {
            format!("{} DESC", titles.first().cloned().unwrap_or_default())
        }
    }

    /// Run the query and return full posts (also primes the post cache).
    pub fn get_posts(&mut self, ctx: &Ctx) -> RfResult<Vec<Post>> {
        let posts_t = ctx.db().posts();
        let sql = self.build_sql(ctx, &format!("{posts_t}.*"));
        let rows = ctx.db().get_results(&sql, ())?;
        let posts: Vec<Post> = rows.iter().map(Post::from_row).collect();
        update_post_cache(ctx, &posts);
        Ok(posts)
    }

    /// Run the query returning only ids (`fields => 'ids'`).
    pub fn get_ids(&mut self, ctx: &Ctx) -> RfResult<Vec<u64>> {
        let posts_t = ctx.db().posts();
        let sql = self.build_sql(ctx, &format!("{posts_t}.ID"));
        Ok(ctx.db().get_col(&sql, ())?.iter().map(|s| rf_core::php::intval(s) as u64).collect())
    }
}

/// term_taxonomy ids of category terms `ids` and all their descendants.
fn category_tt_ids_with_children(ctx: &Ctx, ids: &[i64]) -> Vec<u64> {
    let db = ctx.db();
    let tt = db.term_taxonomy();
    let rows = match db.get_results(&format!("SELECT term_id, term_taxonomy_id, parent FROM {tt} WHERE taxonomy = 'category'"), ()) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let mut terms: Vec<u64> = ids.iter().map(|i| *i as u64).collect();
    let mut i = 0;
    while i < terms.len() {
        let t = terms[i];
        for r in &rows {
            if r.u64("parent") == t && !terms.contains(&r.u64("term_id")) {
                terms.push(r.u64("term_id"));
            }
        }
        i += 1;
    }
    let mut out = Vec::new();
    for t in &terms {
        for r in &rows {
            if r.u64("term_id") == *t {
                out.push(r.u64("term_taxonomy_id"));
            }
        }
    }
    out
}

/// `get_posts( $args )` — defaults: 5 published `post`s by date DESC.
///
/// Routes through the full `WP_Query` when rf-query installed
/// [`super::ContentBridges::get_posts`] (so `pre_get_posts`, `posts_*` filters and
/// `suppress_filters` behave like WordPress); otherwise runs [`get_posts_direct`].
pub fn get_posts(ctx: &Ctx, args: &Value) -> RfResult<Vec<Post>> {
    if let Some(f) = ctx.reg::<super::ContentBridges>().and_then(|b| b.get_posts.clone()) {
        return f(ctx, args);
    }
    get_posts_direct(ctx, args)
}

/// `get_posts( $args )` through [`PostQuery`] (direct SQL, no `WP_Query` filters).
pub fn get_posts_direct(ctx: &Ctx, args: &Value) -> RfResult<Vec<Post>> {
    let parsed = get_posts_args(args);
    let mut q = PostQuery::new(parsed);
    q.get_posts(ctx)
}

/// The `WP_Query` args `get_posts()` builds from its own args.
pub fn get_posts_args(args: &Value) -> Value {
    let defaults = json!({
        "numberposts": 5, "category": 0, "orderby": "date", "order": "DESC", "include": [],
        "exclude": [], "meta_key": "", "meta_value": "", "post_type": "post", "suppress_filters": true
    });
    let mut p = rf_core::util::wp_parse_args(args, &defaults).as_object().cloned().unwrap_or_default();
    if !p.get("post_status").is_some_and(truthy) {
        let st = if p.get("post_type").map(to_php_string).as_deref() == Some("attachment") { "inherit" } else { "publish" };
        p.insert("post_status".into(), json!(st));
    }
    if p.get("numberposts").is_some_and(truthy) && !p.get("posts_per_page").is_some_and(truthy) {
        let n = p["numberposts"].clone();
        p.insert("posts_per_page".into(), n);
    }
    if p.get("category").is_some_and(truthy) {
        let c = p["category"].clone();
        p.insert("cat".into(), c);
    }
    if p.get("include").is_some_and(truthy) {
        let inc = wp_parse_id_list(&p["include"]);
        p.insert("posts_per_page".into(), json!(inc.len()));
        p.insert("post__in".into(), json!(inc));
    } else if p.get("exclude").is_some_and(truthy) {
        let exc = wp_parse_id_list(&p["exclude"]);
        p.insert("post__not_in".into(), json!(exc));
    }
    p.insert("ignore_sticky_posts".into(), json!(true));
    p.insert("no_found_rows".into(), json!(true));
    Value::Object(p)
}

/// `wp_get_recent_posts( $args, ARRAY_A )`.
pub fn wp_get_recent_posts(ctx: &Ctx, args: &Value) -> RfResult<Vec<Post>> {
    let defaults = json!({
        "numberposts": 10, "offset": 0, "category": 0, "orderby": "post_date", "order": "DESC",
        "include": "", "exclude": "", "meta_key": "", "meta_value": "", "post_type": "post",
        "post_status": "draft, publish, future, pending, private", "suppress_filters": true
    });
    let parsed = rf_core::util::wp_parse_args(args, &defaults);
    get_posts(ctx, &parsed)
}

/// `get_children( $args )` — keyed by post ID, in query order.
pub fn get_children(ctx: &Ctx, args: &Value) -> RfResult<IndexMap<u64, Post>> {
    let args = match args {
        Value::Number(_) | Value::String(_) if rf_core::php::is_numeric(&to_php_string(args)) => {
            json!({"post_parent": value_intval(args)})
        }
        other => other.clone(),
    };
    let defaults = json!({"numberposts": -1, "post_type": "any", "post_status": "any", "post_parent": 0});
    let parsed = rf_core::util::wp_parse_args(&args, &defaults);
    let children = get_posts(ctx, &parsed)?;
    let mut out = IndexMap::new();
    for c in children {
        out.insert(c.id, c);
    }
    Ok(out)
}

/// `get_page_children( $page_id, $pages )` — descendants of `page_id` among `pages`,
/// in depth-first order.
pub fn get_page_children(page_id: u64, pages: &[Post]) -> Vec<Post> {
    let mut children: IndexMap<u64, Vec<&Post>> = IndexMap::new();
    for p in pages {
        children.entry(p.post_parent).or_default().push(p);
    }
    let mut list = Vec::new();
    if let Some(kids) = children.get(&page_id) {
        let mut to_look: Vec<&Post> = kids.iter().rev().copied().collect();
        while let Some(p) = to_look.pop() {
            list.push(p.clone());
            if let Some(grand) = children.get(&p.id) {
                for c in grand.iter().rev() {
                    to_look.push(c);
                }
            }
        }
    }
    list
}

/// `get_page_hierarchy( $pages, $page_id )` → page ID → post_name, depth first.
pub fn get_page_hierarchy(pages: &[Post], page_id: u64) -> IndexMap<u64, String> {
    let mut children: IndexMap<u64, Vec<&Post>> = IndexMap::new();
    for p in pages {
        children.entry(p.post_parent).or_default().push(p);
    }
    let mut result = IndexMap::new();
    fn walk(id: u64, children: &IndexMap<u64, Vec<&Post>>, result: &mut IndexMap<u64, String>, depth: usize) {
        if depth > 1000 {
            return;
        }
        if let Some(kids) = children.get(&id) {
            for c in kids {
                result.insert(c.id, c.post_name.clone());
                walk(c.id, children, result, depth + 1);
            }
        }
    }
    walk(page_id, &children, &mut result, 0);
    result
}

/// `get_post_ancestors( $post )` — parent ids from the direct parent upwards.
pub fn get_post_ancestors(ctx: &Ctx, post_id: u64) -> RfResult<Vec<u64>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(Vec::new()) };
    if post.post_parent == 0 || post.post_parent == post.id {
        return Ok(Vec::new());
    }
    let mut ancestors = vec![post.post_parent];
    let mut id = post.post_parent;
    while let Some(anc) = get_post(ctx, id)? {
        if anc.post_parent == 0 || anc.post_parent == post.id || ancestors.contains(&anc.post_parent) {
            break;
        }
        id = anc.post_parent;
        ancestors.push(id);
    }
    Ok(ancestors)
}

/// `get_page_uri( $page )` — `parent-slug/child-slug`. `None` if the page doesn't exist.
pub fn get_page_uri(ctx: &Ctx, page_id: u64) -> RfResult<Option<String>> {
    let Some(page) = get_post(ctx, page_id)? else { return Ok(None) };
    let mut uri = page.post_name.clone();
    for parent in get_post_ancestors(ctx, page.id)? {
        if let Some(p) = get_post(ctx, parent)?
            && !p.post_name.is_empty() {
                uri = format!("{}/{uri}", p.post_name);
            }
    }
    Ok(Some(apply_filters_str(ctx, "get_page_uri", uri, &[page.to_value()])))
}

/// `get_all_page_ids()`.
pub fn get_all_page_ids(ctx: &Ctx) -> RfResult<Vec<u64>> {
    if let Some(Value::Array(a)) = ctx.cache.borrow_mut().get("all_page_ids", "posts") {
        return Ok(a.iter().map(rf_core::php::absint).collect());
    }
    let ids = ctx.db().get_col(&format!("SELECT ID FROM {} WHERE post_type = 'page'", ctx.db().posts()), ())?;
    let ids: Vec<u64> = ids.iter().map(|s| rf_core::php::intval(s) as u64).collect();
    ctx.cache.borrow_mut().add("all_page_ids", json!(ids.iter().map(u64::to_string).collect::<Vec<_>>()), "posts");
    Ok(ids)
}

/// `get_page_by_path( $page_path, OBJECT, $post_type )`. `post_types`: one type (attachments
/// are also searched, like WordPress) or several (exactly those).
pub fn get_page_by_path(ctx: &Ctx, page_path: &str, post_types: &[&str]) -> RfResult<Option<Post>> {
    let single = post_types.len() == 1;
    let path = rf_core::util::rawurlencode(&rf_core::util::urldecode(page_path)).replace("%2F", "/").replace("%20", " ");
    let parts: Vec<String> = path.trim_matches('/').split('/').map(|p| sanitize_title_for_query(ctx, p)).collect();
    let in_string = parts.iter().map(|p| format!("'{}'", esc_sql(p))).collect::<Vec<_>>().join(",");
    let mut types: Vec<String> = post_types.iter().map(|s| s.to_string()).collect();
    if single {
        types.push("attachment".into());
    }
    let type_in = types.iter().map(|p| format!("'{}'", esc_sql(p))).collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT ID, post_name, post_parent, post_type FROM {} WHERE post_name IN ({in_string}) AND post_type IN ({type_in})",
        ctx.db().posts()
    );
    let rows = ctx.db().get_results(&sql, ())?;
    // OBJECT_K: keyed by ID (later duplicates overwrite earlier ones, order of first insert kept).
    let mut pages: IndexMap<u64, (String, u64, String)> = IndexMap::new();
    for r in rows {
        pages.insert(r.u64("ID"), (r.s("post_name").to_string(), r.u64("post_parent"), r.s("post_type").to_string()));
    }
    let revparts: Vec<&String> = parts.iter().rev().collect();
    let mut found = 0u64;
    for (id, (name, parent, ptype)) in &pages {
        if Some(&name) != revparts.first() {
            continue;
        }
        let mut count = 0usize;
        let mut p_parent = *parent;
        let mut p_name = name.clone();
        while p_parent != 0 {
            let Some((pn, pp, _)) = pages.get(&p_parent) else { break };
            count += 1;
            if revparts.get(count).map(|s| s.as_str()) != Some(pn.as_str()) {
                break;
            }
            p_parent = *pp;
            p_name = pn.clone();
        }
        if p_parent == 0 && revparts.len() == count + 1 && revparts.get(count).map(|s| s.as_str()) == Some(p_name.as_str()) {
            found = *id;
            if single && ptype == post_types[0] {
                break;
            }
        }
    }
    if found > 0 { get_post(ctx, found) } else { Ok(None) }
}

/// `get_pages( $args )`. `None` = PHP `false` (non-hierarchical post type / invalid status).
pub fn get_pages(ctx: &Ctx, args: &Value) -> RfResult<Option<Vec<Post>>> {
    let defaults = json!({
        "child_of": 0, "sort_order": "ASC", "sort_column": "post_title", "hierarchical": 1, "exclude": [],
        "include": [], "meta_key": "", "meta_value": "", "authors": "", "parent": -1, "exclude_tree": [],
        "number": "", "offset": 0, "post_type": "page", "post_status": "publish"
    });
    let parsed = rf_core::util::wp_parse_args(args, &defaults);
    let pa = parsed.as_object().cloned().unwrap_or_default();
    let number = value_intval(&pa["number"]);
    let offset = value_intval(&pa["offset"]);
    let mut child_of = value_intval(&pa["child_of"]).max(0) as u64;
    let mut hierarchical = truthy(&pa["hierarchical"]);
    let exclude = pa["exclude"].clone();
    let mut parent = pa["parent"].clone();
    let post_type = to_php_string(&pa["post_type"]);
    let hier_types = get_post_types(ctx, &json!({"hierarchical": true}), "and");
    if !hier_types.contains(&post_type) {
        return Ok(None);
    }
    // PHP `$parent > 0`: an array is always greater than an int.
    if (parent.is_array() || parent.is_object() || value_intval(&parent) > 0) && child_of == 0 {
        hierarchical = false;
    }
    let post_status: Vec<String> = match &pa["post_status"] {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        other => to_php_string(other).split(',').map(str::to_string).collect(),
    };
    let all_stati = get_post_stati(ctx, &Value::Null, "and");
    if post_status.iter().any(|s| !all_stati.contains(s)) {
        return Ok(None);
    }
    let mut q = Map::new();
    q.insert("orderby".into(), json!("post_title"));
    q.insert("order".into(), json!("ASC"));
    q.insert("post__not_in".into(), json!(wp_parse_id_list(&exclude)));
    q.insert("meta_key".into(), pa["meta_key"].clone());
    q.insert("meta_value".into(), pa["meta_value"].clone());
    q.insert("posts_per_page".into(), json!(-1));
    q.insert("offset".into(), json!(offset));
    q.insert("post_type".into(), json!(post_type));
    q.insert("post_status".into(), json!(post_status));
    if truthy(&pa["include"]) {
        child_of = 0;
        parent = json!(-1);
        q.shift_remove("post__not_in");
        q.shift_remove("meta_key");
        q.shift_remove("meta_value");
        hierarchical = false;
        q.insert("post__in".into(), json!(wp_parse_id_list(&pa["include"])));
    }
    if truthy(&pa["authors"]) {
        let mut author_in: Vec<u64> = Vec::new();
        for a in wp_parse_list(&pa["authors"]) {
            let n = value_intval(&a);
            if n == 0 {
                let login = to_php_string(&a);
                let id = ctx
                    .db()
                    .get_var(&format!("SELECT ID FROM {} WHERE user_login = ? LIMIT 1", ctx.db().users()), (login,))?;
                match id {
                    Some(id) if rf_core::php::intval(&id) > 0 => author_in.push(rf_core::php::intval(&id) as u64),
                    _ => continue,
                }
            } else {
                author_in.push(n as u64);
            }
        }
        if !author_in.is_empty() {
            q.insert("author__in".into(), json!(author_in));
        }
    }
    match &parent {
        Value::Array(a) => {
            let ids: Vec<u64> = a.iter().map(rf_core::php::absint).collect();
            if !ids.is_empty() {
                q.insert("post_parent__in".into(), json!(ids));
            }
        }
        other => {
            if value_intval(other) >= 0 {
                q.insert("post_parent".into(), json!(value_intval(other)));
            }
        }
    }
    let orderby: Vec<String> = wp_parse_list(&pa["sort_column"])
        .iter()
        .map(|f| {
            let f = to_php_string(f).trim().to_string();
            if f == "post_modified_gmt" || f == "modified_gmt" { f.replace("_gmt", "") } else { f }
        })
        .collect();
    if !orderby.is_empty() {
        let m: Map<String, Value> = orderby.iter().map(|f| (f.clone(), pa["sort_order"].clone())).collect();
        q.insert("orderby".into(), Value::Object(m));
    }
    let order = to_php_string(&pa["sort_order"]);
    if !order.is_empty() {
        q.insert("order".into(), json!(order));
    }
    if number != 0 {
        q.insert("posts_per_page".into(), json!(number));
    }
    let q = apply_filters(ctx, "get_pages_query_args", Value::Object(q), std::slice::from_ref(&parsed));
    let mut query = PostQuery::new(q);
    let mut pages = query.get_posts(ctx)?;
    if child_of > 0 || hierarchical {
        pages = get_page_children(child_of, &pages);
    }
    if truthy(&pa["exclude_tree"]) {
        let mut ex = wp_parse_id_list(&pa["exclude_tree"]);
        let base = ex.clone();
        for id in base {
            for c in get_page_children(id, &pages) {
                ex.push(c.id);
            }
        }
        pages.retain(|p| !ex.contains(&p.id));
    }
    if rf_core::hooks::has_filter(ctx, "get_pages") {
        let v = apply_filters(
            ctx,
            "get_pages",
            Value::Array(pages.iter().map(Post::to_value).collect()),
            &[parsed],
        );
        if let Value::Array(a) = v {
            pages = a.iter().filter_map(super::post_from_value).collect();
        }
    }
    Ok(Some(pages))
}

/// `sanitize_text_field`-like cleanup WordPress applies to the `tag` query var
/// (`str_replace( ' ', '+', $q['tag'] )` then `sanitize_title_for_query` per slug).
fn sanitize_tag_list(tag: &str) -> String {
    tag.trim().replace(' ', "+")
}

/// The matches of `preg_match_all( '/".*?("|$)|((?<=[\t ",+])|^)[^\t ",+]+/', $s )`.
pub fn tokenize_search(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let is_delim = |c: u8| matches!(c, b'\t' | b' ' | b'"' | b',' | b'+');
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            let mut j = i + 1;
            while j < b.len() && b[j] != b'"' && b[j] != b'\n' {
                j += 1;
            }
            if j < b.len() && b[j] == b'"' {
                out.push(String::from_utf8_lossy(&b[i..=j]).into_owned());
                i = j + 1;
                continue;
            }
            if j == b.len() {
                out.push(String::from_utf8_lossy(&b[i..j]).into_owned());
                i = j;
                continue;
            }
        }
        if (i == 0 || is_delim(b[i - 1])) && !is_delim(b[i]) {
            let mut j = i;
            while j < b.len() && !is_delim(b[j]) {
                j += 1;
            }
            out.push(String::from_utf8_lossy(&b[i..j]).into_owned());
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// `WP_Query::get_search_stopwords()` (translated through the gettext filters).
pub fn get_search_stopwords(ctx: &Ctx) -> Vec<String> {
    let words = rf_core::l10n::_x(
        ctx,
        "about,an,are,as,at,be,by,com,for,from,how,in,is,it,of,on,or,that,the,this,to,was,what,when,where,who,will,with,www",
        "Comma-separated list of search stopwords in your language",
        "default",
    );
    let stopwords: Vec<Value> = words
        .split(',')
        .map(|w| w.trim_matches(['\r', '\n', '\t', ' ']))
        .filter(|w| !w.is_empty())
        .map(|w| json!(w))
        .collect();
    match apply_filters(ctx, "wp_search_stopwords", Value::Array(stopwords), &[]) {
        Value::Array(v) => v.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `WP_Query::parse_search_terms( $terms )`.
pub fn parse_search_terms(ctx: &Ctx, terms: &[String]) -> Vec<String> {
    let stopwords = get_search_stopwords(ctx);
    let mut checked = Vec::new();
    for term in terms {
        let quoted = term.len() >= 3 && term.starts_with('"') && term.ends_with('"');
        let t = if quoted { term.trim_matches(['"', '\'']) } else { term.trim_matches(['"', '\'', ' ']) };
        if t.is_empty() || t == "0" || (t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic() || c == '-')) {
            continue;
        }
        if stopwords.iter().any(|s| *s == t.to_lowercase()) {
            continue;
        }
        checked.push(t.to_string());
    }
    checked
}

/// `WP_Tax_Query::get_sql()` state (table aliases for `IN` clauses).
struct TaxQuerySql {
    aliases: Vec<String>,
    posts: String,
    tr: String,
    tt: String,
}

/// A `WP_Tax_Query` first-order clause (`is_first_order_clause()`).
fn is_first_order_tax_clause(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.is_empty() || ["terms", "taxonomy", "include_children", "field", "operator"].iter().any(|k| m.contains_key(*k))
        }
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

impl TaxQuerySql {
    /// `get_sql_for_query()` over `clauses` joined by `relation` → (join, where).
    fn query_sql(&mut self, ctx: &Ctx, clauses: &[Value], relation: &str) -> (String, String) {
        let mut join = String::new();
        let mut wheres: Vec<String> = Vec::new();
        // find_compatible_table_alias(): `IN` siblings under `OR` share one join alias.
        let mut sibling_alias: Option<String> = None;
        for c in clauses {
            if is_first_order_tax_clause(c) {
                let (j, w) = self.clause_sql(ctx, c, relation, &mut sibling_alias);
                join.push_str(&j);
                if !w.is_empty() {
                    wheres.push(w);
                }
            } else {
                let rel = c.get("relation").map(to_php_string).unwrap_or_default().to_uppercase();
                let rel = if rel == "OR" { "OR" } else { "AND" };
                let sub: Vec<Value> = match c {
                    Value::Object(m) => m.iter().filter(|(k, v)| *k != "relation" && (v.is_object() || v.is_array())).map(|(_, v)| v.clone()).collect(),
                    Value::Array(a) => a.iter().filter(|v| v.is_object() || v.is_array()).cloned().collect(),
                    _ => Vec::new(),
                };
                let (j, w) = self.query_sql(ctx, &sub, rel);
                join.push_str(&j);
                if !w.is_empty() {
                    wheres.push(w);
                }
            }
        }
        let where_ = if wheres.is_empty() { String::new() } else { format!("( \n\t{}\n)", wheres.join(&format!(" \n\t{relation} "))) };
        (join, where_)
    }

    /// `get_sql_for_clause()` for one first-order clause.
    fn clause_sql(&mut self, ctx: &Ctx, clause: &Value, parent_relation: &str, sibling_alias: &mut Option<String>) -> (String, String) {
        let no_results = (String::new(), "0 = 1".to_string());
        let taxonomy = clause.get("taxonomy").map(to_php_string).unwrap_or_default();
        let operator = clause.get("operator").map(|v| to_php_string(v).to_uppercase()).filter(|s| !s.is_empty()).unwrap_or_else(|| "IN".into());
        if !["IN", "NOT IN", "AND", "EXISTS", "NOT EXISTS"].contains(&operator.as_str()) {
            return no_results;
        }
        let exists_op = operator == "EXISTS" || operator == "NOT EXISTS";
        if taxonomy.is_empty() {
            if !exists_op {
                return no_results;
            }
        } else if !crate::taxonomies::taxonomy_exists(ctx, &taxonomy) {
            return no_results;
        }
        if exists_op {
            let w = format!(
                "{operator} (\n\t\t\t\tSELECT 1\n\t\t\t\tFROM {tr}\n\t\t\t\tINNER JOIN {tt}\n\t\t\t\tON {tt}.term_taxonomy_id = {tr}.term_taxonomy_id\n\t\t\t\tWHERE {tt}.taxonomy = '{}'\n\t\t\t\tAND {tr}.object_id = {posts}.ID\n\t\t\t)",
                esc_sql(&taxonomy),
                tr = self.tr,
                tt = self.tt,
                posts = self.posts
            );
            return (String::new(), w);
        }
        let Some(tt_ids) = clause_term_taxonomy_ids(ctx, clause, &taxonomy, &operator) else {
            return no_results;
        };
        let list = tt_ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        match operator.as_str() {
            "IN" => {
                if tt_ids.is_empty() {
                    return no_results;
                }
                let (alias, join) = if let Some(a) = sibling_alias.as_ref().filter(|_| parent_relation == "OR") {
                    (a.clone(), String::new())
                } else {
                    let i = self.aliases.len();
                    let alias = if i > 0 { format!("tt{i}") } else { self.tr.clone() };
                    self.aliases.push(alias.clone());
                    let mut j = format!(" LEFT JOIN {}", self.tr);
                    if i > 0 {
                        j.push_str(&format!(" AS {alias}"));
                    }
                    j.push_str(&format!(" ON ({}.ID = {alias}.object_id)", self.posts));
                    if parent_relation == "OR" {
                        *sibling_alias = Some(alias.clone());
                    }
                    (alias, j)
                };
                (join, format!("{alias}.term_taxonomy_id IN ({list})"))
            }
            "NOT IN" => {
                if tt_ids.is_empty() {
                    return (String::new(), String::new());
                }
                (
                    String::new(),
                    format!(
                        "{}.ID NOT IN (\n\t\t\t\tSELECT object_id\n\t\t\t\tFROM {}\n\t\t\t\tWHERE term_taxonomy_id IN ({list})\n\t\t\t)",
                        self.posts, self.tr
                    ),
                )
            }
            _ => {
                if tt_ids.is_empty() {
                    return (String::new(), String::new());
                }
                (
                    String::new(),
                    format!(
                        "(\n\t\t\t\tSELECT COUNT(1)\n\t\t\t\tFROM {}\n\t\t\t\tWHERE term_taxonomy_id IN ({list})\n\t\t\t\tAND object_id = {}.ID\n\t\t\t) = {}",
                        self.tr,
                        self.posts,
                        tt_ids.len()
                    ),
                )
            }
        }
    }
}

/// `WP_Tax_Query::clean_query()` + `transform_query( 'term_taxonomy_id' )`: the clause's
/// terms as term_taxonomy ids (children included for hierarchical taxonomies unless
/// `include_children` is false). `None` = the clause produces no results (WP_Error).
fn clause_term_taxonomy_ids(ctx: &Ctx, clause: &Value, taxonomy: &str, operator: &str) -> Option<Vec<u64>> {
    let mut terms: Vec<Value> = match clause.get("terms") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => {
            let s = to_php_string(other);
            if s.contains(',') { s.split(',').map(|x| json!(x.trim())).collect() } else { vec![other.clone()] }
        }
    };
    let mut field = clause.get("field").map(to_php_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "term_id".into());
    let include_children = clause.get("include_children").is_none_or(truthy);
    terms.retain(truthy);
    if terms.is_empty() {
        return Some(Vec::new());
    }
    let hierarchical = crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy);
    if hierarchical && include_children {
        let ids = transform_terms(ctx, &terms, taxonomy, &field, operator, "term_id")?;
        let mut children: Vec<Value> = Vec::new();
        for id in ids {
            if let Ok(Ok(kids)) = crate::terms::get_term_children(ctx, id, taxonomy) {
                children.extend(kids.into_iter().map(|k| json!(k)));
            }
            children.push(json!(id));
        }
        terms = children;
        field = "term_id".into();
    }
    transform_terms(ctx, &terms, taxonomy, &field, operator, "term_taxonomy_id")
}

/// `WP_Tax_Query::transform_query( $query, $resulting_field )` (`term_id` or
/// `term_taxonomy_id`).
fn transform_terms(ctx: &Ctx, terms: &[Value], taxonomy: &str, field: &str, operator: &str, resulting: &str) -> Option<Vec<u64>> {
    let terms: Vec<Value> = terms.iter().filter(|t| truthy(t)).cloned().collect();
    if terms.is_empty() {
        return Some(Vec::new());
    }
    if field == resulting {
        return Some(terms.iter().map(rf_core::php::absint).collect());
    }
    let mut args = json!({"get": "all", "number": 0, "taxonomy": taxonomy, "update_term_meta_cache": false, "orderby": "none"});
    match field {
        "slug" => args["slug"] = Value::Array(terms.clone()),
        "name" => args["name"] = Value::Array(terms.clone()),
        "term_taxonomy_id" => args["term_taxonomy_id"] = Value::Array(terms.clone()),
        _ => args["include"] = json!(wp_parse_id_list(&Value::Array(terms.clone()))),
    }
    if !crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        args["number"] = json!(terms.len());
    }
    let list = match crate::terms::query::get_terms(ctx, &args) {
        Ok(Ok(crate::terms::query::TermsResult::Terms(t))) => t,
        Ok(Ok(_)) => Vec::new(),
        _ => return None,
    };
    if operator == "AND" && list.len() < terms.len() {
        return None;
    }
    Some(list.iter().map(|t| if resulting == "term_id" { t.term_id } else { t.term_taxonomy_id }).collect())
}
