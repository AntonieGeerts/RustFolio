//! `WP_User_Query` (wp-includes/class-wp-user-query.php) and `get_users()`.
//!
//! By-reference actions (`pre_get_users`, `pre_user_query`) are run as filters over the
//! query state as a JSON object (`query_vars`, `query_fields`, `query_from`, `query_where`,
//! `query_orderby`, `query_limit`): `add_action` callbacks see it unchanged, filter-style
//! callbacks may return a modified object (the Rust equivalent of mutating `$this`).

use super::meta_query::MetaQuery;
use super::util::{
    as_str_list, empty, esc_sql, q, sanitize_key, vs, wp_cache_get_last_changed, wp_cache_get_salted, wp_cache_set_salted,
    wp_parse_id_list,
};
use crate::types::User;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::apply_filters;
use rf_core::php::{is_numeric, truthy};
use rf_core::util::md5_hex;
use rf_core::{Ctx, RfResult, Value, json};
use serde_json::Map;

/// Results of a `WP_User_Query`, by `fields` mode.
#[derive(Debug, Clone)]
pub enum UserQueryResult {
    /// `fields => 'all'` (default): `WP_User` objects.
    Users(Vec<User>),
    /// `fields => 'all_with_meta'`: `WP_User` objects keyed by ID.
    UsersById(IndexMap<u64, User>),
    /// A single field (`'ID'`, `'user_login'`, ...): the column values.
    Col(Vec<String>),
    /// An array of fields: one object per row (with `id` added when `ID` was selected).
    Rows(Vec<Value>),
}

impl Default for UserQueryResult {
    fn default() -> Self {
        UserQueryResult::Users(Vec::new())
    }
}

impl UserQueryResult {
    /// Number of results.
    pub fn len(&self) -> usize {
        match self {
            UserQueryResult::Users(v) => v.len(),
            UserQueryResult::UsersById(v) => v.len(),
            UserQueryResult::Col(v) => v.len(),
            UserQueryResult::Rows(v) => v.len(),
        }
    }

    /// Whether there are no results.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The users (for `all` / `all_with_meta`), else empty.
    pub fn users(&self) -> Vec<User> {
        match self {
            UserQueryResult::Users(v) => v.clone(),
            UserQueryResult::UsersById(m) => m.values().cloned().collect(),
            _ => Vec::new(),
        }
    }

    /// The result IDs (users, `ID` column, or rows' `ID`).
    pub fn ids(&self) -> Vec<u64> {
        match self {
            UserQueryResult::Users(v) => v.iter().map(|u| u.id).collect(),
            UserQueryResult::UsersById(m) => m.keys().copied().collect(),
            UserQueryResult::Col(v) => v.iter().filter_map(|s| s.parse().ok()).collect(),
            UserQueryResult::Rows(v) => v.iter().filter_map(|r| r.get("ID").map(vs).and_then(|s| s.parse().ok())).collect(),
        }
    }
}

/// `WP_User_Query`.
#[derive(Debug, Clone, Default)]
pub struct UserQuery {
    pub query_vars: Map<String, Value>,
    pub results: UserQueryResult,
    pub total_users: u64,
    pub meta_query: MetaQuery,
    pub request: String,
    pub query_fields: String,
    pub query_from: String,
    pub query_where: String,
    pub query_orderby: String,
    pub query_limit: String,
}

const ALLOWED_FIELDS: [&str; 10] =
    ["id", "user_login", "user_pass", "user_nicename", "user_email", "user_url", "user_registered", "user_activation_key", "user_status", "display_name"];

fn split_list(s: &str) -> Vec<String> {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[,\s]+").unwrap());
    RE.split(s).map(str::to_string).collect()
}

/// `(array) $v` for a list-ish value.
fn to_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        other => vec![other.clone()],
    }
}

fn uniq(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// `WP_User_Query::parse_order()`.
fn parse_order(order: &Value) -> &'static str {
    match order {
        Value::String(s) if !s.is_empty() && s != "0"
            && s.eq_ignore_ascii_case("ASC") => {
                "ASC"
            }
        _ => "DESC",
    }
}

impl UserQuery {
    /// `WP_User_Query::fill_query_vars()`.
    pub fn fill_query_vars(args: &Value) -> Map<String, Value> {
        let defaults = json!({
            "blog_id": 1, "role": "", "role__in": [], "role__not_in": [], "capability": "",
            "capability__in": [], "capability__not_in": [], "meta_key": "", "meta_value": "",
            "meta_compare": "", "include": [], "exclude": [], "search": "", "search_columns": [],
            "orderby": "login", "order": "ASC", "offset": "", "number": "", "paged": 1,
            "count_total": true, "fields": "all", "who": "", "has_published_posts": null,
            "nicename": "", "nicename__in": [], "nicename__not_in": [], "login": "",
            "login__in": [], "login__not_in": [], "cache_results": true
        });
        match rf_core::util::wp_parse_args(args, &defaults) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    }

    /// `new WP_User_Query( $query )`: prepares and runs the query when `$query` is non-empty.
    pub fn new(ctx: &Ctx, query: &Value) -> RfResult<UserQuery> {
        let mut uq = UserQuery::default();
        if truthy(query) {
            uq.prepare_query(ctx, query)?;
            uq.query(ctx)?;
        }
        Ok(uq)
    }

    /// `WP_User_Query::get( $var )`.
    pub fn get(&self, var: &str) -> Option<&Value> {
        self.query_vars.get(var)
    }

    /// `WP_User_Query::set( $var, $value )`.
    pub fn set(&mut self, var: &str, value: Value) {
        self.query_vars.insert(var.to_string(), value);
    }

    fn state_value(&self) -> Value {
        json!({
            "query_vars": Value::Object(self.query_vars.clone()),
            "query_fields": self.query_fields, "query_from": self.query_from,
            "query_where": self.query_where, "query_orderby": self.query_orderby,
            "query_limit": self.query_limit,
        })
    }

    fn apply_state(&mut self, v: &Value) {
        if let Some(Value::Object(m)) = v.get("query_vars") {
            self.query_vars = m.clone();
        }
        for (k, slot) in [
            ("query_fields", &mut self.query_fields),
            ("query_from", &mut self.query_from),
            ("query_where", &mut self.query_where),
            ("query_orderby", &mut self.query_orderby),
            ("query_limit", &mut self.query_limit),
        ] {
            if let Some(s) = v.get(k) {
                *slot = vs(s);
            }
        }
    }

    fn run_ref_action(&mut self, ctx: &Ctx, tag: &str) {
        let v = apply_filters(ctx, tag, self.state_value(), &[]);
        if v.is_object() {
            self.apply_state(&v);
        }
    }

    /// `WP_User_Query::prepare_query( $query )`.
    pub fn prepare_query(&mut self, ctx: &Ctx, query: &Value) -> RfResult<()> {
        let db = ctx.db();
        let users = db.users();
        if self.query_vars.is_empty() || truthy(query) {
            self.query_limit = String::new();
            self.query_vars = Self::fill_query_vars(query);
        }
        self.run_ref_action(ctx, "pre_get_users");
        self.query_vars = Self::fill_query_vars(&Value::Object(self.query_vars.clone()));

        // Fields.
        let fields = self.query_vars["fields"].clone();
        if is_array(&fields) {
            let mut fl: Vec<String> = uniq(as_str_list(&fields).into_iter().map(|f| f.to_lowercase()).collect());
            fl.retain(|f| ALLOWED_FIELDS.contains(&f.as_str()));
            if fl.is_empty() {
                fl = vec!["id".into()];
            }
            self.query_vars.insert("fields".into(), json!(fl));
            self.query_fields =
                fl.iter().map(|f| format!("{users}.{}", if f == "id" { "ID".to_string() } else { sanitize_key(ctx, f) })).collect::<Vec<_>>().join(",");
        } else {
            let f = vs(&fields);
            if f == "all_with_meta" || f == "all" || !ALLOWED_FIELDS.contains(&f.as_str()) {
                self.query_fields = format!("{users}.ID");
            } else {
                let field = if f.eq_ignore_ascii_case("id") { "ID".to_string() } else { sanitize_key(ctx, &f) };
                self.query_fields = format!("{users}.{field}");
            }
        }
        if self.query_vars.get("count_total").is_some_and(truthy) {
            self.query_fields = format!("SQL_CALC_FOUND_ROWS {}", self.query_fields);
        }
        self.query_from = format!("FROM {users}");
        self.query_where = "WHERE 1=1".into();

        let qv = self.query_vars.clone();
        let g = |k: &str| qv.get(k).cloned().unwrap_or(Value::Null);
        let include: Vec<u64> = if !empty(&g("include")) { wp_parse_id_list(&g("include")) } else { vec![] };
        let mut blog_id: u64 = if qv.contains_key("blog_id") { rf_core::php::absint(&g("blog_id")) } else { 0 };
        let prefix = db.prefix.clone();

        let hpp = g("has_published_posts");
        if truthy(&hpp) && blog_id > 0 {
            let post_types: Vec<String> = if hpp == Value::Bool(true) {
                crate::post_types::get_post_types(ctx, &json!({"public": true}), "and")
            } else {
                as_str_list(&match hpp {
                    Value::Array(_) | Value::Object(_) => hpp.clone(),
                    o => json!([o]),
                })
            };
            let pts: Vec<String> = post_types.iter().map(|p| q(p)).collect();
            let posts_table = format!("{prefix}posts");
            self.query_where.push_str(&format!(
                " AND {users}.ID IN ( SELECT DISTINCT {posts_table}.post_author FROM {posts_table} WHERE {posts_table}.post_status = 'publish' AND {posts_table}.post_type IN ( {} ) )",
                pts.join(", ")
            ));
        }

        let nicename = g("nicename");
        if !(nicename.as_str() == Some("")) {
            self.query_where.push_str(&format!(" AND user_nicename = {}", q(&vs(&nicename))));
        }
        for (key, col, op) in [
            ("nicename__in", "user_nicename", "IN"),
            ("nicename__not_in", "user_nicename", "NOT IN"),
        ] {
            if !empty(&g(key)) {
                let l: Vec<String> = as_str_list(&g(key)).iter().map(|s| esc_sql(s)).collect();
                self.query_where.push_str(&format!(" AND {col} {op} ( '{}' )", l.join("','")));
            }
        }
        let login = g("login");
        if !(login.as_str() == Some("")) {
            self.query_where.push_str(&format!(" AND user_login = {}", q(&vs(&login))));
        }
        for (key, col, op) in [("login__in", "user_login", "IN"), ("login__not_in", "user_login", "NOT IN")] {
            if !empty(&g(key)) {
                let l: Vec<String> = as_str_list(&g(key)).iter().map(|s| esc_sql(s)).collect();
                self.query_where.push_str(&format!(" AND {col} {op} ( '{}' )", l.join("','")));
            }
        }

        // Meta query.
        self.meta_query = MetaQuery::default();
        self.meta_query.parse_query_vars(&Value::Object(qv.clone()));

        let cap_key = format!("{prefix}capabilities");
        if g("who").as_str() == Some("authors") && blog_id > 0 {
            let who_query = json!({"key": format!("{prefix}user_level"), "value": 0, "compare": "!="});
            self.query_vars.insert("blog_id".into(), json!(0));
            blog_id = 0;
            let new = if self.meta_query.queries.is_empty() {
                map_from([("0", who_query)])
            } else {
                map_from([("relation", json!("AND")), ("0", json!([Value::Object(self.meta_query.queries.clone()), who_query]))])
            };
            self.meta_query.set_queries_raw(new);
        }

        // Roles.
        let mut roles: Vec<String> = match g("role") {
            Value::Array(_) | Value::Object(_) => as_str_list(&g("role")),
            Value::String(s) if !s.is_empty() && s != "0" => s.split(',').map(|r| r.trim().to_string()).collect(),
            _ => vec![],
        };
        let mut role_in: Vec<String> = to_list(&g("role__in")).iter().map(vs).collect();
        let mut role_not_in: Vec<String> = to_list(&g("role__not_in")).iter().map(vs).collect();

        let cap_q = g("capability");
        let cap_in_q = g("capability__in");
        let cap_not_q = g("capability__not_in");
        let mut available_roles: Map<String, Value> = Map::new();
        if !empty(&cap_q) || !empty(&cap_in_q) || !empty(&cap_not_q) {
            let r = crate::roles::wp_roles(ctx);
            available_roles = r.borrow().roles.clone();
        }
        let capabilities: Vec<String> = if !empty(&cap_q) {
            match &cap_q {
                Value::Array(_) | Value::Object(_) => as_str_list(&cap_q),
                Value::String(s) => s.split(',').map(|c| c.trim().to_string()).collect(),
                _ => vec![],
            }
        } else {
            vec![]
        };
        let capability_in: Vec<String> = if !empty(&cap_in_q) { to_list(&cap_in_q).iter().map(vs).collect() } else { vec![] };
        let capability_not_in: Vec<String> = if !empty(&cap_not_q) { to_list(&cap_not_q).iter().map(vs).collect() } else { vec![] };

        let mut caps_with_roles: IndexMap<String, Vec<String>> = IndexMap::new();
        for (role, role_data) in &available_roles {
            let role_caps: Vec<String> = role_data
                .get("capabilities")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter(|(_, v)| truthy(v)).map(|(k, _)| k.clone()).collect())
                .unwrap_or_default();
            if let Some(cap) = capabilities.iter().find(|c| role_caps.contains(c)) {
                caps_with_roles.entry(cap.clone()).or_default().push(role.clone());
            }
            if capability_in.iter().any(|c| role_caps.contains(c)) {
                role_in.push(role.clone());
            }
            if capability_not_in.iter().any(|c| role_caps.contains(c)) {
                role_not_in.push(role.clone());
            }
        }
        role_in.extend(capability_in.iter().cloned());
        role_not_in.extend(capability_not_in.iter().cloned());
        roles = uniq(roles);
        let role_in = uniq(role_in);
        let role_not_in = uniq(role_not_in);

        let like_clause = |role: &str, cmp: &str| json!({"key": cap_key, "value": format!("\"{role}\""), "compare": cmp});

        if blog_id > 0 && !capabilities.is_empty() {
            let mut caps_clauses = map_from([("relation", json!("AND"))]);
            for (i, cap) in capabilities.iter().enumerate() {
                let mut clause = map_from([("relation", json!("OR"))]);
                clause.insert("0".into(), like_clause(cap, "LIKE"));
                if let Some(rs) = caps_with_roles.get(cap) {
                    for (j, role) in rs.iter().enumerate() {
                        clause.insert((j + 1).to_string(), like_clause(role, "LIKE"));
                    }
                }
                caps_clauses.insert(i.to_string(), Value::Object(clause));
            }
            let new = if self.meta_query.queries.is_empty() {
                map_from([("0", Value::Object(caps_clauses))])
            } else {
                map_from([
                    ("relation", json!("AND")),
                    ("0", json!([Value::Object(self.meta_query.queries.clone()), [Value::Object(caps_clauses)]])),
                ])
            };
            self.meta_query.set_queries_raw(new);
        }

        if blog_id > 0 && (!roles.is_empty() || !role_in.is_empty() || !role_not_in.is_empty()) {
            let mut role_queries: Map<String, Value> = Map::new();
            let mut n = 0usize;
            let mut push = |m: &mut Map<String, Value>, v: Value| {
                m.insert(n.to_string(), v);
                n += 1;
            };
            if !roles.is_empty() {
                let mut c = map_from([("relation", json!("AND"))]);
                for (i, r) in roles.iter().enumerate() {
                    c.insert(i.to_string(), like_clause(r, "LIKE"));
                }
                push(&mut role_queries, Value::Object(c));
            }
            if !role_in.is_empty() {
                let mut c = map_from([("relation", json!("OR"))]);
                for (i, r) in role_in.iter().enumerate() {
                    c.insert(i.to_string(), like_clause(r, "LIKE"));
                }
                push(&mut role_queries, Value::Object(c));
            }
            if !role_not_in.is_empty() {
                let mut c = map_from([("relation", json!("AND"))]);
                for (i, r) in role_not_in.iter().enumerate() {
                    c.insert(i.to_string(), like_clause(r, "NOT LIKE"));
                }
                push(&mut role_queries, Value::Object(c));
            }
            role_queries.insert("relation".into(), json!("AND"));
            let new = if self.meta_query.queries.is_empty() {
                role_queries
            } else {
                map_from([("relation", json!("AND")), ("0", json!([Value::Object(self.meta_query.queries.clone()), Value::Object(role_queries)]))])
            };
            self.meta_query.set_queries_raw(new);
        }

        if !self.meta_query.queries.is_empty() {
            if let Some(clauses) = self.meta_query.get_sql(ctx, "user", &users, "ID") {
                self.query_from.push_str(&clauses.join);
                self.query_where.push_str(&clauses.where_);
            }
            if self.meta_query.has_or_relation() {
                self.query_fields = format!("DISTINCT {}", self.query_fields);
            }
        }

        // Sorting.
        let order_v = match self.query_vars.get("order") {
            Some(v) if !v.is_null() => json!(vs(v).to_uppercase()),
            _ => json!(""),
        };
        self.query_vars.insert("order".into(), order_v.clone());
        let order = parse_order(&order_v);
        let orderby = self.query_vars.get("orderby").cloned().unwrap_or(Value::Null);
        let ordersby: Vec<(Option<String>, Value)> = if empty(&orderby) {
            vec![(Some("user_login".into()), json!(order))]
        } else if let Value::Object(m) = &orderby {
            m.iter().map(|(k, v)| (if k.parse::<i64>().is_ok() { None } else { Some(k.clone()) }, v.clone())).collect()
        } else if let Value::Array(a) = &orderby {
            a.iter().map(|v| (None, v.clone())).collect()
        } else {
            split_list(&vs(&orderby)).into_iter().map(|s| (None, json!(s))).collect()
        };
        let mut orderby_array: Vec<String> = Vec::new();
        for (k, v) in ordersby {
            if !truthy(&v) {
                continue;
            }
            let (ob, ord) = match k {
                None => (vs(&v), json!(order)),
                Some(k) => (k, v),
            };
            let parsed = self.parse_orderby(ctx, &ob);
            if parsed.is_empty() {
                continue;
            }
            if ob == "nicename__in" || ob == "login__in" {
                orderby_array.push(parsed);
            } else {
                orderby_array.push(format!("{parsed} {}", parse_order(&ord)));
            }
        }
        if orderby_array.is_empty() {
            orderby_array.push(format!("user_login {order}"));
        }
        self.query_orderby = format!("ORDER BY {}", orderby_array.join(", "));

        // Limit.
        let number = rf_core::php::value_intval(&g("number"));
        if number > 0 {
            let offset = rf_core::php::value_intval(&g("offset"));
            if truthy(&g("offset")) {
                self.query_limit = format!("LIMIT {offset}, {number}");
            } else {
                let paged = rf_core::php::value_intval(&g("paged"));
                self.query_limit = format!("LIMIT {}, {number}", number * (paged - 1));
            }
        }

        // Search.
        let mut search = vs(&g("search")).trim().to_string();
        if truthy(&json!(search)) {
            let leading = search.starts_with('*');
            let trailing = search.ends_with('*');
            let wild = match (leading, trailing) {
                (true, true) => "both",
                (true, false) => "leading",
                (false, true) => "trailing",
                _ => "",
            };
            if !wild.is_empty() {
                search = search.trim_matches('*').to_string();
            }
            let allowed = ["ID", "user_login", "user_email", "user_url", "user_nicename", "display_name"];
            let mut search_columns: Vec<String> = if truthy(&g("search_columns")) {
                as_str_list(&g("search_columns")).into_iter().filter(|c| allowed.contains(&c.as_str())).collect()
            } else {
                vec![]
            };
            if search_columns.is_empty() {
                static URL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^https?://").unwrap());
                search_columns = if search.contains('@') {
                    vec!["user_email".into()]
                } else if is_numeric(&search) {
                    vec!["user_login".into(), "ID".into()]
                } else if URL.is_match(&search) {
                    vec!["user_url".into()]
                } else {
                    ["user_login", "user_url", "user_email", "user_nicename", "display_name"].iter().map(|s| s.to_string()).collect()
                };
            }
            let cols = apply_filters(ctx, "user_search_columns", json!(search_columns), &[json!(search), self.state_value()]);
            let cols = as_str_list(&cols);
            self.query_where.push_str(&Self::get_search_sql(&search, &cols, wild));
        }

        if !include.is_empty() {
            let ids: Vec<String> = include.iter().map(u64::to_string).collect();
            self.query_where.push_str(&format!(" AND {users}.ID IN ({})", ids.join(",")));
        } else if !empty(&g("exclude")) {
            let ids: Vec<String> = wp_parse_id_list(&g("exclude")).iter().map(u64::to_string).collect();
            self.query_where.push_str(&format!(" AND {users}.ID NOT IN ({})", ids.join(",")));
        }

        if let Some(dq) = qv.get("date_query").filter(|d| is_array(d) && !empty(d)) {
            let sql = crate::users::date_query::DateQuery::new(ctx, dq, "user_registered").get_sql(ctx);
            self.query_where.push_str(&sql);
        }

        self.run_ref_action(ctx, "pre_user_query");
        Ok(())
    }

    /// `WP_User_Query::get_search_sql()`.
    fn get_search_sql(search: &str, columns: &[String], wild: &str) -> String {
        let lead = if wild == "leading" || wild == "both" { "%" } else { "" };
        let trail = if wild == "trailing" || wild == "both" { "%" } else { "" };
        let like = format!("{lead}{}{trail}", rf_core::db::esc_like(search));
        let searches: Vec<String> =
            columns.iter().map(|c| if c == "ID" { format!("{c} = {}", q(search)) } else { format!("{c} LIKE {}", q(&like)) }).collect();
        format!(" AND ({})", searches.join(" OR "))
    }

    /// `WP_User_Query::parse_orderby()`.
    fn parse_orderby(&mut self, ctx: &Ctx, orderby: &str) -> String {
        let db = ctx.db();
        let users = db.users();
        let usermeta = db.usermeta();
        match orderby {
            "login" | "nicename" | "email" | "url" | "registered" => format!("user_{orderby}"),
            "user_login" | "user_nicename" | "user_email" | "user_url" | "user_registered" => orderby.to_string(),
            "name" | "display_name" => "display_name".into(),
            "post_count" => {
                let where_ = super::get_posts_by_author_sql(ctx, &["post".to_string()], true, None, false);
                let posts = db.posts();
                self.query_from.push_str(&format!(
                    " LEFT OUTER JOIN (\n\t\t\t\tSELECT post_author, COUNT(*) as post_count\n\t\t\t\tFROM {posts}\n\t\t\t\t{where_}\n\t\t\t\tGROUP BY post_author\n\t\t\t) p ON ({users}.ID = p.post_author)"
                ));
                "post_count".into()
            }
            "ID" | "id" => "ID".into(),
            _ if orderby == "meta_value" || self.query_vars.get("meta_key").map(vs).as_deref() == Some(orderby) => {
                format!("{usermeta}.meta_value")
            }
            "meta_value_num" => format!("{usermeta}.meta_value+0"),
            "include" if self.query_vars.get("include").is_some_and(|v| !empty(v)) => {
                let ids: Vec<String> = wp_parse_id_list(&self.query_vars["include"]).iter().map(u64::to_string).collect();
                format!("FIELD( {users}.ID, {} )", ids.join(","))
            }
            "nicename__in" | "login__in" => {
                let col = if orderby == "nicename__in" { "user_nicename" } else { "user_login" };
                let l: Vec<String> = as_str_list(self.query_vars.get(orderby).unwrap_or(&Value::Null)).iter().map(|s| esc_sql(s)).collect();
                format!("FIELD( {col}, '{}' )", l.join("','"))
            }
            _ => match self.meta_query.get_clauses().get(orderby) {
                Some(c) => format!("CAST({}.meta_value AS {})", esc_sql(&c.get("alias").map(vs).unwrap_or_default()), esc_sql(&c.get("cast").map(vs).unwrap_or_default())),
                None => String::new(),
            },
        }
    }

    /// `WP_User_Query::get_cache_last_changed()`.
    fn get_cache_last_changed(&self, ctx: &Ctx) -> Vec<String> {
        let mut lc = vec![wp_cache_get_last_changed(ctx, "users")];
        let orderby = self.query_vars.get("orderby").cloned().unwrap_or(Value::Null);
        let ordersby: Vec<String> = if empty(&orderby) {
            vec![]
        } else if is_array(&orderby) {
            match &orderby {
                Value::Object(m) => m.values().map(vs).collect(),
                _ => as_str_list(&orderby),
            }
        } else {
            split_list(&vs(&orderby))
        };
        if self.query_vars.get("has_published_posts").is_some_and(truthy) || ordersby.iter().any(|o| o == "post_count") {
            lc.push(wp_cache_get_last_changed(ctx, "posts"));
        }
        lc
    }

    /// `WP_User_Query::query()`.
    pub fn query(&mut self, ctx: &Ctx) -> RfResult<()> {
        let fields = self.query_vars.get("fields").cloned().unwrap_or(json!("all"));
        if fields.as_array().is_some_and(|a| a.len() > 3) {
            self.query_vars.insert("cache_results".into(), json!(false));
        }
        let pre = apply_filters(ctx, "users_pre_query", Value::Null, &[self.state_value()]);
        let raw: Value;
        if pre.is_null() {
            self.request = format!(
                "SELECT {}\n\t\t\t\t {}\n\t\t\t\t {}\n\t\t\t\t {}\n\t\t\t\t {}",
                self.query_fields, self.query_from, self.query_where, self.query_orderby, self.query_limit
            );
            let cache_key = format!("get_users:{}", md5_hex(self.request.as_bytes()));
            let last_changed = self.get_cache_last_changed(ctx);
            let cache_results = self.query_vars.get("cache_results").is_some_and(truthy);
            let cached = if cache_results { wp_cache_get_salted(ctx, &cache_key, "user-queries", &last_changed) } else { None };
            if let Some(c) = cached {
                raw = c.get("user_data").cloned().unwrap_or(json!([]));
                self.total_users = c.get("total_users").and_then(Value::as_u64).unwrap_or(0);
            } else {
                let db = ctx.db();
                let count_total = self.query_vars.get("count_total").is_some_and(truthy);
                // FOUND_ROWS() must be read on the connection that ran the query.
                let (rows, found) = if count_total && self.request.contains("SQL_CALC_FOUND_ROWS") {
                    let (rows, found) = db.get_results_with_found_rows(&self.request, ())?;
                    (rows, Some(found))
                } else {
                    (db.get_results(&self.request, ())?, None)
                };
                raw = if fields.is_array() {
                    Value::Array(rows.iter().map(|r| r.to_value()).collect())
                } else {
                    json!(rows.iter().filter_map(|r| r.first().map(str::to_string)).collect::<Vec<_>>())
                };
                if count_total {
                    let fq = apply_filters(ctx, "found_users_query", json!("SELECT FOUND_ROWS()"), &[self.state_value()]);
                    self.total_users = match found {
                        Some(n) if vs(&fq) == "SELECT FOUND_ROWS()" => n,
                        _ => db.get_var(&vs(&fq), ())?.and_then(|s| s.parse().ok()).unwrap_or(0),
                    };
                }
                if cache_results {
                    wp_cache_set_salted(
                        ctx,
                        &cache_key,
                        json!({"user_data": raw.clone(), "total_users": self.total_users}),
                        "user-queries",
                        &last_changed,
                    );
                }
            }
        } else {
            raw = pre;
        }
        if !truthy(&raw) {
            self.results = match fields.as_str() {
                Some("all_with_meta") => UserQueryResult::UsersById(IndexMap::new()),
                Some("all") => UserQueryResult::Users(vec![]),
                _ if fields.is_array() => UserQueryResult::Rows(vec![]),
                _ => UserQueryResult::Col(vec![]),
            };
            return Ok(());
        }
        if fields.is_array() {
            let mut rows = as_vec(&raw);
            for r in rows.iter_mut() {
                if let Some(id) = r.get("ID").cloned() {
                    r["id"] = id;
                }
            }
            self.results = UserQueryResult::Rows(rows);
        } else if fields == "all_with_meta" || fields == "all" {
            let ids: Vec<u64> = as_vec(&raw).iter().filter_map(|v| vs(v).parse().ok()).collect();
            super::cache_users(ctx, &ids)?;
            if fields == "all_with_meta" {
                let mut m = IndexMap::new();
                for id in ids {
                    m.insert(id, super::wp_user(ctx, id)?);
                }
                self.results = UserQueryResult::UsersById(m);
            } else {
                let mut v = Vec::new();
                for id in ids {
                    v.push(super::wp_user(ctx, id)?);
                }
                self.results = UserQueryResult::Users(v);
            }
        } else {
            self.results = UserQueryResult::Col(as_vec(&raw).iter().map(vs).collect());
        }
        Ok(())
    }

    /// `WP_User_Query::get_results()`.
    pub fn get_results(&self) -> &UserQueryResult {
        &self.results
    }

    /// `WP_User_Query::get_total()`.
    pub fn get_total(&self) -> u64 {
        self.total_users
    }
}

fn as_vec(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        _ => vec![],
    }
}

fn is_array(v: &Value) -> bool {
    v.is_array() || v.is_object()
}

fn map_from<const N: usize>(items: [(&str, Value); N]) -> Map<String, Value> {
    items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// `get_users( $args )`: `WP_User_Query` with `count_total => false`.
pub fn get_users(ctx: &Ctx, args: &Value) -> RfResult<UserQueryResult> {
    let mut args = match args {
        Value::Object(m) => m.clone(),
        Value::String(s) => match rf_core::util::wp_parse_args(&json!(s), &json!({})) {
            Value::Object(m) => m,
            _ => Map::new(),
        },
        _ => Map::new(),
    };
    args.insert("count_total".into(), json!(false));
    let uq = UserQuery::new(ctx, &Value::Object(args))?;
    Ok(uq.results)
}
