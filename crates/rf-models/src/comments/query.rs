//! `WP_Comment_Query` (wp-includes/class-wp-comment-query.php, WordPress 7.1.5).
//!
//! By-reference hooks are emulated with filters over a state object:
//! `parse_comment_query` / `pre_get_comments` receive `{"query_vars": {...}}` and may
//! return a modified copy; `comments_pre_query`, `comments_clauses`, `the_comments` and
//! `found_comments_query` receive the query state (`{"query_vars", "request"}`) as their
//! last argument.

use super::{Comment, comment_from_value, comment_to_value, get_comment};
use crate::users::date_query::DateQuery;
use crate::users::meta_query::{MetaQuery, MetaSql};
use crate::users::util::{
    empty, esc_sql, q, vs, wp_cache_get_last_changed, wp_cache_get_salted, wp_cache_set_salted, wp_parse_id_list,
    wp_parse_list,
};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{absint, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// A comment with its threaded children (`hierarchical => 'threaded'`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadedComment {
    pub comment: Comment,
    pub children: Vec<ThreadedComment>,
}

impl ThreadedComment {
    /// The comment as a PHP-like object with a `children` map (comment_ID → child).
    pub fn to_value(&self) -> Value {
        let mut v = comment_to_value(&self.comment);
        let mut ch = Map::new();
        for c in &self.children {
            ch.insert(c.comment.comment_id.to_string(), c.to_value());
        }
        if let Value::Object(m) = &mut v {
            m.insert("children".into(), Value::Object(ch));
        }
        v
    }
}

/// The return value of `WP_Comment_Query::get_comments()` / `get_comments()`.
#[derive(Debug, Clone, PartialEq)]
pub enum CommentsResult {
    /// Array of `WP_Comment` objects (default `fields`).
    Comments(Vec<Comment>),
    /// `fields => 'ids'`.
    Ids(Vec<u64>),
    /// `count => true`.
    Count(u64),
    /// `hierarchical => 'threaded'`: top-level comments with nested children.
    Threaded(Vec<ThreadedComment>),
    /// A non-null `comments_pre_query` return value that is not a list of comments.
    Raw(Value),
}

impl CommentsResult {
    /// Flat list of comments (threaded results are flattened depth-first).
    pub fn comments(&self) -> Vec<Comment> {
        fn flat(out: &mut Vec<Comment>, t: &[ThreadedComment]) {
            for c in t {
                out.push(c.comment.clone());
                flat(out, &c.children);
            }
        }
        match self {
            CommentsResult::Comments(c) => c.clone(),
            CommentsResult::Threaded(t) => {
                let mut out = Vec::new();
                flat(&mut out, t);
                out
            }
            _ => Vec::new(),
        }
    }
    /// Comment IDs of the result (for `Comments`, `Ids` and `Threaded`).
    pub fn ids(&self) -> Vec<u64> {
        match self {
            CommentsResult::Ids(i) => i.clone(),
            _ => self.comments().iter().map(|c| c.comment_id).collect(),
        }
    }
    /// The count (`count => true`), or the number of items.
    pub fn count(&self) -> u64 {
        match self {
            CommentsResult::Count(n) => *n,
            CommentsResult::Ids(i) => i.len() as u64,
            CommentsResult::Comments(c) => c.len() as u64,
            CommentsResult::Threaded(t) => t.len() as u64,
            CommentsResult::Raw(v) => match v {
                Value::Array(a) => a.len() as u64,
                other => value_intval(other).max(0) as u64,
            },
        }
    }
    /// PHP-like value (array of comment objects / ints / an int).
    pub fn to_value(&self) -> Value {
        match self {
            CommentsResult::Comments(c) => Value::Array(c.iter().map(comment_to_value).collect()),
            CommentsResult::Ids(i) => json!(i),
            CommentsResult::Count(n) => json!(n),
            CommentsResult::Threaded(t) => {
                let mut m = Map::new();
                for c in t {
                    m.insert(c.comment.comment_id.to_string(), c.to_value());
                }
                Value::Object(m)
            }
            CommentsResult::Raw(v) => v.clone(),
        }
    }
}

/// `WP_Comment_Query`.
#[derive(Debug, Clone, Default)]
pub struct CommentQuery {
    /// Parsed query variables.
    pub query_vars: Map<String, Value>,
    /// `$query_var_defaults`.
    pub query_var_defaults: Map<String, Value>,
    /// `$meta_query`.
    pub meta_query: MetaQuery,
    /// `$meta_query_clauses`.
    pub meta_query_clauses: Option<MetaSql>,
    /// `$date_query`.
    pub date_query: Option<DateQuery>,
    /// `$sql_clauses['where']`.
    pub where_clauses: IndexMap<String, String>,
    /// `$filtered_where_clause`.
    pub filtered_where_clause: String,
    /// `$request`: the last SQL query.
    pub request: String,
    /// `$comments`.
    pub comments: Option<CommentsResult>,
    /// `$found_comments`.
    pub found_comments: u64,
    /// `$max_num_pages`.
    pub max_num_pages: u64,
    /// `FOUND_ROWS()` read on the connection that ran the `SQL_CALC_FOUND_ROWS` query
    /// (the pool may hand a later `SELECT FOUND_ROWS()` another connection).
    found_rows_same_conn: Option<u64>,
}

fn defaults() -> Map<String, Value> {
    let e = || json!("");
    let pairs: Vec<(&str, Value)> = vec![
        ("author_email", e()), ("author_url", e()), ("author__in", e()), ("author__not_in", e()),
        ("include_unapproved", e()), ("fields", e()), ("ID", e()), ("comment__in", e()), ("comment__not_in", e()),
        ("karma", e()), ("number", e()), ("offset", e()), ("no_found_rows", json!(true)), ("orderby", e()),
        ("order", json!("DESC")), ("paged", json!(1)), ("parent", e()), ("parent__in", e()), ("parent__not_in", e()),
        ("post_author__in", e()), ("post_author__not_in", e()), ("post_ID", e()), ("post_id", json!(0)),
        ("post__in", e()), ("post__not_in", e()), ("post_author", e()), ("post_name", e()), ("post_parent", e()),
        ("post_status", e()), ("post_type", e()), ("status", json!("all")), ("type", e()), ("type__in", e()),
        ("type__not_in", e()), ("user_id", e()), ("search", e()), ("count", json!(false)), ("meta_key", e()),
        ("meta_value", e()), ("meta_query", e()), ("date_query", Value::Null), ("hierarchical", json!(false)),
        ("cache_domain", json!("core")), ("update_comment_meta_cache", json!(true)),
        ("update_comment_post_cache", json!(false)),
    ];
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// PHP `(array) $v`.
fn to_array(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

fn is_str(v: &Value, s: &str) -> bool {
    matches!(v, Value::String(x) if x == s)
}

impl CommentQuery {
    /// `new WP_Comment_Query()` without a query.
    pub fn new() -> CommentQuery {
        CommentQuery { query_var_defaults: defaults(), ..Default::default() }
    }

    /// `new WP_Comment_Query( $query )`: runs the query when `$query` is not empty.
    pub fn new_with(ctx: &Ctx, query: &Value) -> RfResult<CommentQuery> {
        let mut q = CommentQuery::new();
        if truthy(query) {
            q.query(ctx, query)?;
        }
        Ok(q)
    }

    fn state(&self) -> Value {
        json!({"query_vars": Value::Object(self.query_vars.clone()), "request": self.request})
    }

    fn qv(&self, k: &str) -> Value {
        self.query_vars.get(k).cloned().unwrap_or(Value::Null)
    }

    /// `WP_Comment_Query::parse_query( $query )`.
    pub fn parse_query(&mut self, ctx: &Ctx, query: Option<&Value>) {
        let query = match query {
            Some(q) if truthy(q) => q.clone(),
            _ => Value::Object(self.query_vars.clone()),
        };
        if self.query_var_defaults.is_empty() {
            self.query_var_defaults = defaults();
        }
        if let Value::Object(m) = rf_core::util::wp_parse_args(&query, &Value::Object(self.query_var_defaults.clone())) {
            self.query_vars = m;
        }
        if has_filter(ctx, "parse_comment_query") {
            let v = apply_filters(ctx, "parse_comment_query", self.state(), &[]);
            if let Some(Value::Object(m)) = v.get("query_vars") {
                self.query_vars = m.clone();
            }
        }
    }

    /// `WP_Comment_Query::query( $query )`.
    pub fn query(&mut self, ctx: &Ctx, query: &Value) -> RfResult<CommentsResult> {
        if let Value::Object(m) = rf_core::util::wp_parse_args(query, &json!({})) {
            self.query_vars = m;
        }
        self.get_comments(ctx)
    }

    /// `WP_Comment_Query::get_comments()`.
    pub fn get_comments(&mut self, ctx: &Ctx) -> RfResult<CommentsResult> {
        self.parse_query(ctx, None);
        self.meta_query = MetaQuery::new(&Value::Null);
        self.meta_query.parse_query_vars(&Value::Object(self.query_vars.clone()));
        if has_filter(ctx, "pre_get_comments") {
            let v = apply_filters(ctx, "pre_get_comments", self.state(), &[]);
            if let Some(Value::Object(m)) = v.get("query_vars") {
                self.query_vars = m.clone();
            }
        }
        self.meta_query.parse_query_vars(&Value::Object(self.query_vars.clone()));
        if !self.meta_query.queries.is_empty() {
            let comments = ctx.db().comments();
            self.meta_query_clauses = self.meta_query.get_sql(ctx, "comment", &comments, "comment_ID");
        }
        let count = truthy(&self.qv("count"));
        let pre = apply_filters(ctx, "comments_pre_query", Value::Null, &[self.state()]);
        if !pre.is_null() {
            let r = match &pre {
                Value::Array(a) if !count => {
                    let list: Vec<Comment> = a.iter().filter_map(comment_from_value).collect();
                    if list.len() == a.len() && !a.is_empty() {
                        CommentsResult::Comments(list)
                    } else if a.iter().all(|v| v.is_number() || v.is_string()) {
                        CommentsResult::Ids(a.iter().map(absint).collect())
                    } else {
                        CommentsResult::Raw(pre.clone())
                    }
                }
                Value::Number(n) if count => CommentsResult::Count(n.as_u64().unwrap_or(0)),
                _ => CommentsResult::Raw(pre.clone()),
            };
            if matches!(pre, Value::Array(_)) && !count {
                self.comments = Some(r.clone());
            }
            return Ok(r);
        }

        let mut args = Map::new();
        for k in self.query_var_defaults.keys() {
            if let Some(v) = self.query_vars.get(k) {
                args.insert(k.clone(), v.clone());
            }
        }
        for k in ["fields", "update_comment_meta_cache", "update_comment_post_cache"] {
            args.shift_remove(k);
        }
        let key = rf_core::util::md5_hex(rf_core::php::serialize(&Value::Object(args)).as_bytes());
        let last_changed = vec![wp_cache_get_last_changed(ctx, "comment")];
        let cache_key = format!("get_comments:{key}");
        let comment_ids: Value = match wp_cache_get_salted(ctx, &cache_key, "comment-queries", &last_changed) {
            Some(cv) => {
                self.found_comments = absint(cv.get("found_comments").unwrap_or(&json!(0)));
                cv.get("comment_ids").cloned().unwrap_or(json!([]))
            }
            None => {
                let ids = self.get_comment_ids(ctx)?;
                if truthy(&ids) {
                    self.set_found_comments(ctx)?;
                }
                wp_cache_set_salted(
                    ctx,
                    &cache_key,
                    json!({"comment_ids": ids.clone(), "found_comments": self.found_comments}),
                    "comment-queries",
                    &last_changed,
                );
                ids
            }
        };
        let number = absint(&self.qv("number"));
        if self.found_comments > 0 && number > 0 {
            self.max_num_pages = self.found_comments.div_ceil(number);
        }
        if count {
            return Ok(CommentsResult::Count(value_intval(&comment_ids).max(0) as u64));
        }
        let comment_ids: Vec<u64> = to_array(&comment_ids).iter().map(|v| value_intval(v).max(0) as u64).collect();
        if is_str(&self.qv("fields"), "ids") {
            let r = CommentsResult::Ids(comment_ids);
            self.comments = Some(r.clone());
            return Ok(r);
        }
        super::_prime_comment_caches(ctx, &comment_ids, false)?;
        let mut list: Vec<Comment> = Vec::new();
        for id in &comment_ids {
            if let Some(c) = get_comment(ctx, *id)? {
                list.push(c);
            }
        }
        if truthy(&self.qv("update_comment_post_cache")) {
            let pids: Vec<u64> = list.iter().map(|c| c.comment_post_id).collect();
            crate::posts::_prime_post_caches(ctx, &pids, false)?;
        }
        if has_filter(ctx, "the_comments") {
            let v = apply_filters(
                ctx,
                "the_comments",
                Value::Array(list.iter().map(comment_to_value).collect()),
                &[self.state()],
            );
            list = to_array(&v).iter().filter_map(comment_from_value).collect();
        }
        // array_map( 'get_comment', $_comments ) — runs the `get_comment` filter.
        if has_filter(ctx, "get_comment") {
            list = list.into_iter().filter_map(|c| super::filter_comment_object(ctx, c)).collect();
        }
        let hier = self.qv("hierarchical");
        let r = if truthy(&hier) {
            self.fill_descendants(ctx, list)?
        } else {
            CommentsResult::Comments(list)
        };
        self.comments = Some(r.clone());
        Ok(r)
    }

    /// `WP_Comment_Query::get_comment_ids()`: an int (count) or a list of ids.
    pub fn get_comment_ids(&mut self, ctx: &Ctx) -> RfResult<Value> {
        let db = ctx.db();
        let comments = db.comments();
        let posts = db.posts();
        let mut approved_clauses: Vec<String> = Vec::new();
        let mut statuses = wp_parse_list(&self.qv("status"));
        if statuses.is_empty() {
            statuses = vec!["all".into()];
        }
        if !statuses.iter().any(|s| s == "any") {
            let mut status_clauses = Vec::new();
            for status in &statuses {
                status_clauses.push(match status.as_str() {
                    "hold" => "comment_approved = '0'".to_string(),
                    "approve" => "comment_approved = '1'".to_string(),
                    "all" | "" => "( comment_approved = '0' OR comment_approved = '1' )".to_string(),
                    s => format!("comment_approved = {}", q(s)),
                });
            }
            approved_clauses.push(format!("( {} )", status_clauses.join(" OR ")));
        }
        if !empty(&self.qv("include_unapproved")) {
            let get_unapproved = ctx.req.get.get("unapproved").map(truthy).unwrap_or(false)
                && ctx.req.get.get("moderation-hash").map(truthy).unwrap_or(false);
            for ident in wp_parse_list(&self.qv("include_unapproved")) {
                if rf_core::php::is_numeric(&ident) {
                    approved_clauses.push(format!(
                        "( user_id = {} AND comment_approved = '0' )",
                        rf_core::php::intval(&ident)
                    ));
                } else if get_unapproved {
                    let uid = value_intval(ctx.req.get.get("unapproved").unwrap_or(&Value::Null));
                    approved_clauses.push(format!(
                        "( comment_author_email = {} AND comment_approved = '0' AND {comments}.comment_ID = {uid} )",
                        q(&ident)
                    ));
                } else {
                    approved_clauses.push(format!("( comment_author_email = {} AND comment_approved = '0' )", q(&ident)));
                }
            }
        }
        if !approved_clauses.is_empty() {
            let c = if approved_clauses.len() == 1 {
                approved_clauses.remove(0)
            } else {
                format!("( {} )", approved_clauses.join(" OR "))
            };
            self.where_clauses.insert("approved".into(), c);
        }

        let order = if vs(&self.qv("order")).to_uppercase() == "ASC" { "ASC" } else { "DESC" };
        let ob = self.qv("orderby");
        let is_none = is_str(&ob, "none") || matches!(&ob, Value::Array(a) if a.is_empty()) || ob == Value::Bool(false);
        let orderby = if is_none {
            String::new()
        } else if truthy(&ob) {
            static SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"[,\s]").unwrap());
            let pairs: Vec<(Option<String>, Value)> = match &ob {
                Value::Array(a) => a.iter().map(|v| (None, v.clone())).collect(),
                Value::Object(m) => m
                    .iter()
                    .map(|(k, v)| (if k.parse::<i64>().is_ok() { None } else { Some(k.clone()) }, v.clone()))
                    .collect(),
                other => SPLIT.split(&to_php_string(other)).map(|s| (None, json!(s))).collect(),
            };
            let mut orderby_array: Vec<String> = Vec::new();
            let mut found_id = false;
            for (k, v) in pairs {
                if !truthy(&v) {
                    continue;
                }
                let (_orderby, _order) = match k {
                    None => (vs(&v), json!(order)),
                    Some(k) => (k, v.clone()),
                };
                if !found_id && (_orderby == "comment_ID" || _orderby == "comment__in") {
                    found_id = true;
                }
                let Some(parsed) = self.parse_orderby(ctx, &_orderby) else { continue };
                if _orderby == "comment__in" {
                    orderby_array.push(parsed);
                    continue;
                }
                orderby_array.push(format!("{parsed} {}", Self::parse_order(&_order)));
            }
            if orderby_array.is_empty() {
                orderby_array.push(format!("{comments}.comment_date_gmt {order}"));
            }
            if !found_id {
                static DATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"comment_date(?:_gmt)*\ (ASC|DESC)").unwrap());
                let mut id_order = String::new();
                for c in &orderby_array {
                    if let Some(m) = DATE.captures(c) {
                        id_order = m[1].to_string();
                        break;
                    }
                }
                if id_order.is_empty()
                    && let Some(c) = orderby_array.first() {
                        // PHP: str_contains( 'ASC', $orderby_clause ) — haystack/needle swapped.
                        id_order = if "ASC".contains(c.as_str()) { "ASC".into() } else { "DESC".into() };
                    }
                if id_order.is_empty() {
                    id_order = "DESC".into();
                }
                orderby_array.push(format!("{comments}.comment_ID {id_order}"));
            }
            orderby_array.join(", ")
        } else {
            format!("{comments}.comment_date_gmt {order}")
        };

        let number = absint(&self.qv("number")) as i64;
        let offset = absint(&self.qv("offset")) as i64;
        let paged = absint(&self.qv("paged")) as i64;
        let mut limits = String::new();
        if number != 0 {
            limits = if offset != 0 {
                format!("LIMIT {offset},{number}")
            } else {
                format!("LIMIT {},{number}", number * (paged - 1))
            };
        }
        let count = truthy(&self.qv("count"));
        let mut fields = if count { "COUNT(*)".to_string() } else { format!("{comments}.comment_ID") };

        let post_id = absint(&self.qv("post_id"));
        if post_id != 0 {
            self.where_clauses.insert("post_id".into(), format!("comment_post_ID = {post_id}"));
        }
        let id_list = |v: &Value| wp_parse_id_list(v).iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        for (key, sql) in [
            ("comment__in", format!("{comments}.comment_ID IN ( ")),
            ("comment__not_in", format!("{comments}.comment_ID NOT IN ( ")),
            ("parent__in", "comment_parent IN ( ".to_string()),
            ("parent__not_in", "comment_parent NOT IN ( ".to_string()),
            ("post__in", "comment_post_ID IN ( ".to_string()),
            ("post__not_in", "comment_post_ID NOT IN ( ".to_string()),
        ] {
            let v = self.qv(key);
            if !empty(&v) {
                self.where_clauses.insert(key.into(), format!("{sql}{} )", id_list(&v)));
            }
        }
        if !is_str(&self.qv("author_email"), "") {
            self.where_clauses.insert("author_email".into(), format!("comment_author_email = {}", q(&vs(&self.qv("author_email")))));
        }
        if !is_str(&self.qv("author_url"), "") {
            self.where_clauses.insert("author_url".into(), format!("comment_author_url = {}", q(&vs(&self.qv("author_url")))));
        }
        if !is_str(&self.qv("karma"), "") {
            self.where_clauses.insert("karma".into(), format!("comment_karma = {}", value_intval(&self.qv("karma"))));
        }

        let mut raw_in: Vec<Value> = to_array(&self.qv("type"));
        raw_in.extend(to_array(&self.qv("type__in")));
        let mut raw_not_in: Vec<Value> = to_array(&self.qv("type__not_in"));
        let has = |l: &[Value], s: &str| l.iter().any(|v| is_str(v, s));
        if !has(&raw_in, "all") && !has(&raw_in, "note") && !has(&raw_not_in, "note") {
            raw_not_in.push(json!("note"));
        }
        for (operator, raw) in [("IN", raw_in), ("NOT IN", raw_not_in)] {
            let mut seen: Vec<String> = Vec::new();
            let mut types: Vec<String> = Vec::new();
            for t in raw {
                let t = to_php_string(&t);
                if seen.contains(&t) {
                    continue;
                }
                seen.push(t.clone());
                match t.as_str() {
                    "" | "all" => {}
                    "comment" | "comments" => {
                        types.push("''".into());
                        types.push("'comment'".into());
                    }
                    "pings" => {
                        types.push("'pingback'".into());
                        types.push("'trackback'".into());
                    }
                    other => types.push(q(other)),
                }
            }
            if !types.is_empty() {
                let key = format!("comment_type__{}", operator.to_lowercase().replace(' ', "_"));
                self.where_clauses.insert(key, format!("comment_type {operator} ({})", types.join(", ")));
            }
        }

        let mut parent = self.qv("parent");
        if truthy(&self.qv("hierarchical")) && !truthy(&parent) {
            parent = json!(0);
        }
        if !is_str(&parent, "") {
            self.where_clauses.insert("parent".into(), format!("comment_parent = {}", value_intval(&parent)));
        }
        match self.qv("user_id") {
            Value::Array(a) => {
                let l: Vec<String> = a.iter().map(|v| absint(v).to_string()).collect();
                self.where_clauses.insert("user_id".into(), format!("user_id IN ({})", l.join(",")));
            }
            Value::String(s) if s.is_empty() => {}
            other => {
                self.where_clauses.insert("user_id".into(), format!("user_id = {}", value_intval(&other)));
            }
        }
        let search = self.qv("search");
        if !search.is_null() && !to_php_string(&search).is_empty() {
            let s = Self::get_search_sql(
                &to_php_string(&search),
                &["comment_author", "comment_author_email", "comment_author_url", "comment_author_IP", "comment_content"],
            );
            static AND: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*AND\s*").unwrap());
            self.where_clauses.insert("search".into(), AND.replace(&s, "").into_owned());
        }

        let mut join_posts = false;
        for field in ["post_author", "post_name", "post_parent"] {
            let v = self.qv(field);
            if !truthy(&v) {
                continue;
            }
            join_posts = true;
            let vals: Vec<String> = to_array(&v).iter().map(|x| q(&to_php_string(x))).collect();
            self.where_clauses.insert(field.into(), format!(" {posts}.{field} IN ({})", vals.join(",")));
        }
        for field in ["post_status", "post_type"] {
            let v = self.qv(field);
            if empty(&v) {
                continue;
            }
            let vals: Vec<String> = match &v {
                Value::Array(a) => a.iter().map(to_php_string).collect(),
                Value::Object(m) => m.values().map(to_php_string).collect(),
                other => to_php_string(other).split(',').map(str::to_string).collect(),
            };
            if vals.iter().any(|s| s == "any") || vals.is_empty() {
                continue;
            }
            join_posts = true;
            let vals: Vec<String> = vals.iter().map(|s| q(s)).collect();
            self.where_clauses.insert(field.into(), format!(" {posts}.{field} IN ({})", vals.join(",")));
        }
        for (key, sql, posts_join) in [
            ("author__in", "user_id IN ( ", false),
            ("author__not_in", "user_id NOT IN ( ", false),
            ("post_author__in", "post_author IN ( ", true),
            ("post_author__not_in", "post_author NOT IN ( ", true),
        ] {
            let v = self.qv(key);
            if !empty(&v) {
                if posts_join {
                    join_posts = true;
                }
                self.where_clauses.insert(key.into(), format!("{sql}{} )", id_list(&v)));
            }
        }

        let mut join = String::new();
        let mut groupby = String::new();
        if join_posts {
            join.push_str(&format!("JOIN {posts} ON {posts}.ID = {comments}.comment_post_ID"));
        }
        if let Some(mc) = &self.meta_query_clauses {
            join.push_str(&mc.join);
            static AND: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*AND\s*").unwrap());
            self.where_clauses.insert("meta_query".into(), AND.replace(&mc.where_, "").into_owned());
            if !count {
                groupby = format!("{comments}.comment_ID");
            }
        }
        let dq = self.qv("date_query");
        if truthy(&dq) && (dq.is_array() || dq.is_object()) {
            let d = DateQuery::new(ctx, &dq, "comment_date");
            let sql = d.get_sql(ctx);
            static AND: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*AND\s*").unwrap());
            self.where_clauses.insert("date_query".into(), AND.replace(&sql, "").into_owned());
            self.date_query = Some(d);
        }

        let mut where_ = self.where_clauses.values().cloned().collect::<Vec<_>>().join(" AND ");
        let mut orderby = orderby;
        if has_filter(ctx, "comments_clauses") {
            let clauses = apply_filters(
                ctx,
                "comments_clauses",
                json!({"fields": fields, "join": join, "where": where_, "orderby": orderby, "limits": limits, "groupby": groupby}),
                &[self.state()],
            );
            let g = |k: &str| clauses.get(k).map(to_php_string).unwrap_or_default();
            fields = g("fields");
            join = g("join");
            where_ = g("where");
            orderby = g("orderby");
            limits = g("limits");
            groupby = g("groupby");
        }
        self.filtered_where_clause = where_.clone();
        if !where_.is_empty() {
            where_ = format!("WHERE {where_}");
        }
        if !groupby.is_empty() {
            groupby = format!("GROUP BY {groupby}");
        }
        if !orderby.is_empty() {
            orderby = format!("ORDER BY {orderby}");
        }
        let found_rows = if truthy(&self.qv("no_found_rows")) { "" } else { "SQL_CALC_FOUND_ROWS" };
        let select = format!("SELECT {found_rows} {fields}");
        let from = format!("FROM {comments} {join}");
        self.request = format!(
            "{select}\n\t\t\t {from}\n\t\t\t {where_}\n\t\t\t {groupby}\n\t\t\t {orderby}\n\t\t\t {limits}"
        );
        if count {
            let n = db.get_var(&self.request, ())?.map(|s| rf_core::php::intval(&s)).unwrap_or(0);
            Ok(json!(n))
        } else {
            let rows = if found_rows.is_empty() {
                self.found_rows_same_conn = None;
                db.get_results(&self.request, ())?
            } else {
                let (rows, found) = db.get_results_with_found_rows(&self.request, ())?;
                self.found_rows_same_conn = Some(found);
                rows
            };
            let ids: Vec<i64> = rows.iter().filter_map(|r| r.first()).map(rf_core::php::intval).collect();
            Ok(json!(ids))
        }
    }

    fn set_found_comments(&mut self, ctx: &Ctx) -> RfResult<()> {
        if truthy(&self.qv("number")) && !truthy(&self.qv("no_found_rows")) {
            let sql = rf_core::hooks::apply_filters_str(ctx, "found_comments_query", "SELECT FOUND_ROWS()", &[self.state()]);
            self.found_comments = match self.found_rows_same_conn.take() {
                Some(found) if sql == "SELECT FOUND_ROWS()" => found,
                _ => ctx.db().get_var(&sql, ())?.map(|s| rf_core::php::intval(&s).max(0) as u64).unwrap_or(0),
            };
        }
        Ok(())
    }

    /// `WP_Comment_Query::fill_descendants( $comments )`.
    fn fill_descendants(&mut self, ctx: &Ctx, comments: Vec<Comment>) -> RfResult<CommentsResult> {
        let mut levels: Vec<Vec<u64>> = vec![comments.iter().map(|c| c.comment_id).collect()];
        let mut sliced = Map::new();
        for k in self.query_var_defaults.keys() {
            if let Some(v) = self.query_vars.get(k) {
                sliced.insert(k.clone(), v.clone());
            }
        }
        let key = rf_core::util::md5_hex(rf_core::php::serialize(&Value::Object(sliced)).as_bytes());
        let last_changed = vec![wp_cache_get_last_changed(ctx, "comment")];
        let mut level = 0;
        loop {
            let mut child_ids: Vec<u64> = Vec::new();
            let mut uncached: Vec<u64> = Vec::new();
            for pid in &levels[level] {
                let ck = format!("get_comment_child_ids:{pid}:{key}");
                match wp_cache_get_salted(ctx, &ck, "comment-queries", &last_changed) {
                    Some(v) => child_ids.extend(to_array(&v).iter().map(absint)),
                    None => uncached.push(*pid),
                }
            }
            if !uncached.is_empty() {
                let mut pargs = self.query_vars.clone();
                for k in ["parent", "parent__in", "parent__not_in"] {
                    pargs.insert(k.into(), json!(""));
                }
                pargs.insert("parent__in".into(), json!(uncached));
                pargs.insert("no_found_rows".into(), json!(true));
                pargs.insert("hierarchical".into(), json!(false));
                pargs.insert("offset".into(), json!(0));
                pargs.insert("number".into(), json!(0));
                let level_comments = get_comments(ctx, &Value::Object(pargs))?;
                let mut parent_map: IndexMap<u64, Vec<u64>> = uncached.iter().map(|p| (*p, Vec::new())).collect();
                for lc in level_comments.comments() {
                    parent_map.entry(lc.comment_parent).or_default().push(lc.comment_id);
                    child_ids.push(lc.comment_id);
                }
                for (pid, children) in parent_map {
                    wp_cache_set_salted(
                        ctx,
                        &format!("get_comment_child_ids:{pid}:{key}"),
                        json!(children),
                        "comment-queries",
                        &last_changed,
                    );
                }
            }
            level += 1;
            let done = child_ids.is_empty();
            levels.push(child_ids);
            if done {
                break;
            }
        }
        let descendant_ids: Vec<u64> = levels.iter().skip(1).flatten().copied().collect();
        super::_prime_comment_caches(ctx, &descendant_ids, truthy(&self.qv("update_comment_meta_cache")))?;
        let mut all = comments;
        for id in descendant_ids {
            if let Some(c) = get_comment(ctx, id)? {
                all.push(c);
            }
        }
        if is_str(&self.qv("hierarchical"), "threaded") {
            // Build the tree: a comment whose parent is not yet referenced becomes top level.
            let mut top: Vec<u64> = Vec::new();
            let mut nodes: IndexMap<u64, (Comment, Vec<u64>)> = IndexMap::new();
            for c in &all {
                let c = get_comment(ctx, c.comment_id)?.unwrap_or_else(|| c.clone());
                if nodes.contains_key(&c.comment_parent) {
                    let pid = c.comment_parent;
                    if let Some(p) = nodes.get_mut(&pid)
                        && !p.1.contains(&c.comment_id) {
                            p.1.push(c.comment_id);
                        }
                } else if !top.contains(&c.comment_id) {
                    top.push(c.comment_id);
                }
                nodes.insert(c.comment_id, (c, Vec::new()));
            }
            fn build(id: u64, nodes: &IndexMap<u64, (Comment, Vec<u64>)>) -> Option<ThreadedComment> {
                let (c, ch) = nodes.get(&id)?;
                Some(ThreadedComment { comment: c.clone(), children: ch.iter().filter_map(|i| build(*i, nodes)).collect() })
            }
            Ok(CommentsResult::Threaded(top.iter().filter_map(|i| build(*i, &nodes)).collect()))
        } else {
            Ok(CommentsResult::Comments(all))
        }
    }

    /// `WP_Comment_Query::get_search_sql( $search, $columns )`.
    pub fn get_search_sql(search: &str, columns: &[&str]) -> String {
        let like = format!("%{}%", rf_core::db::esc_like(search));
        let s: Vec<String> = columns.iter().map(|c| format!("{c} LIKE {}", q(&like))).collect();
        format!(" AND ({})", s.join(" OR "))
    }

    /// `WP_Comment_Query::parse_orderby( $orderby )`.
    fn parse_orderby(&self, ctx: &Ctx, orderby: &str) -> Option<String> {
        let db = ctx.db();
        let comments = db.comments();
        let mut allowed: Vec<String> = [
            "comment_agent", "comment_approved", "comment_author", "comment_author_email", "comment_author_IP",
            "comment_author_url", "comment_content", "comment_date", "comment_date_gmt", "comment_ID", "comment_karma",
            "comment_parent", "comment_post_ID", "comment_type", "user_id",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let meta_key = self.qv("meta_key");
        if truthy(&meta_key) {
            allowed.push(to_php_string(&meta_key));
            allowed.push("meta_value".into());
            allowed.push("meta_value_num".into());
        }
        let clauses = self.meta_query.get_clauses();
        allowed.extend(clauses.keys().cloned());
        let cm = db.commentmeta();
        if is_str(&meta_key, orderby) || orderby == "meta_value" {
            Some(format!("{cm}.meta_value"))
        } else if orderby == "meta_value_num" {
            Some(format!("{cm}.meta_value+0"))
        } else if orderby == "comment__in" {
            let l: Vec<String> = to_array(&self.qv("comment__in")).iter().map(|v| absint(v).to_string()).collect();
            Some(format!("FIELD( {comments}.comment_ID, {} )", l.join(",")))
        } else if allowed.iter().any(|a| a == orderby) {
            if let Some(c) = clauses.get(orderby) {
                Some(format!(
                    "CAST({}.meta_value AS {})",
                    esc_sql(&vs(c.get("alias").unwrap_or(&Value::Null))),
                    esc_sql(&vs(c.get("cast").unwrap_or(&Value::Null)))
                ))
            } else {
                Some(format!("{comments}.{orderby}"))
            }
        } else {
            None
        }
    }

    /// `WP_Comment_Query::parse_order( $order )`.
    fn parse_order(order: &Value) -> &'static str {
        match order {
            Value::String(s) if !s.is_empty() && s != "0"
                && s.to_uppercase() == "ASC" => {
                    "ASC"
                }
            _ => "DESC",
        }
    }
}

/// `get_comments( $args )`.
pub fn get_comments(ctx: &Ctx, args: &Value) -> RfResult<CommentsResult> {
    let mut q = CommentQuery::new();
    q.query(ctx, args)
}
