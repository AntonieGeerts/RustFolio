//! `WP_Term_Query` (wp-includes/class-wp-term-query.php) and `get_terms()`.

use super::{_get_term_children, _get_term_hierarchy, _pad_term_counts, _prime_term_caches, get_term_full, sanitize_term_field, term_from_value, term_to_value};
use crate::types::Term;
use crate::users::meta_query::MetaQuery;
use crate::users::util::{
    as_list, as_str_list, esc_sql, q, sanitize_title, sanitize_title_for_query, vs, wp_cache_get_last_changed, wp_cache_get_salted, wp_cache_set_salted,
    wp_parse_id_list,
};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::apply_filters;
use rf_core::php::{absint, truthy, value_intval};
use rf_core::{Ctx, RfResult, Value, WpError, json};
use serde_json::Map;

/// Result of a term query, by `fields` mode.
#[derive(Debug, Clone, PartialEq)]
pub enum TermsResult {
    /// `all` / `all_with_object_id`.
    Terms(Vec<Term>),
    /// `ids` / `tt_ids`.
    Ids(Vec<u64>),
    /// `names` / `slugs`.
    Strings(Vec<String>),
    /// `id=>parent` (int values), `id=>name`, `id=>slug` (string values).
    IdMap(IndexMap<u64, Value>),
    /// `count`.
    Count(u64),
}

impl TermsResult {
    /// The empty result for a `fields` value.
    pub fn empty_for(fields: &str) -> TermsResult {
        match fields {
            "ids" | "tt_ids" => TermsResult::Ids(vec![]),
            "names" | "slugs" => TermsResult::Strings(vec![]),
            "id=>parent" | "id=>name" | "id=>slug" => TermsResult::IdMap(IndexMap::new()),
            "count" => TermsResult::Count(0),
            _ => TermsResult::Terms(vec![]),
        }
    }

    /// Number of entries (or the count).
    pub fn len(&self) -> usize {
        match self {
            TermsResult::Terms(v) => v.len(),
            TermsResult::Ids(v) => v.len(),
            TermsResult::Strings(v) => v.len(),
            TermsResult::IdMap(v) => v.len(),
            TermsResult::Count(n) => *n as usize,
        }
    }

    /// PHP `empty()` on the result.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The term objects (empty for other modes).
    pub fn terms(self) -> Vec<Term> {
        match self {
            TermsResult::Terms(t) => t,
            _ => vec![],
        }
    }

    /// The IDs (term objects' IDs, `ids`/`tt_ids`, or map keys).
    pub fn ids(&self) -> Vec<u64> {
        match self {
            TermsResult::Terms(t) => t.iter().map(|t| t.term_id).collect(),
            TermsResult::Ids(v) => v.clone(),
            TermsResult::IdMap(m) => m.keys().copied().collect(),
            _ => vec![],
        }
    }

    /// `array_merge()` (`+` for `id=>` maps).
    pub fn merge(&mut self, other: TermsResult) {
        match (self, other) {
            (TermsResult::Terms(a), TermsResult::Terms(b)) => a.extend(b),
            (TermsResult::Ids(a), TermsResult::Ids(b)) => a.extend(b),
            (TermsResult::Strings(a), TermsResult::Strings(b)) => a.extend(b),
            (TermsResult::IdMap(a), TermsResult::IdMap(b)) => {
                for (k, v) in b {
                    a.entry(k).or_insert(v);
                }
            }
            (TermsResult::Count(a), TermsResult::Count(b)) => *a += b,
            (s, o) => *s = o,
        }
    }

    /// The PHP return value as JSON.
    pub fn to_value(&self) -> Value {
        match self {
            TermsResult::Terms(t) => Value::Array(t.iter().map(term_to_value).collect()),
            TermsResult::Ids(v) => json!(v),
            TermsResult::Strings(v) => json!(v),
            TermsResult::IdMap(m) => Value::Object(m.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()),
            TermsResult::Count(n) => json!(n.to_string()),
        }
    }

    /// Parse a (filtered) PHP value back for a `fields` mode.
    pub fn from_value(v: &Value, fields: &str) -> Option<TermsResult> {
        Some(match fields {
            "ids" | "tt_ids" => TermsResult::Ids(as_list(v).iter().map(|x| value_intval(x).max(0) as u64).collect()),
            "names" | "slugs" => TermsResult::Strings(as_list(v).iter().map(vs).collect()),
            "id=>parent" | "id=>name" | "id=>slug" => {
                TermsResult::IdMap(v.as_object()?.iter().map(|(k, v)| (k.parse().unwrap_or(0), v.clone())).collect())
            }
            "count" => TermsResult::Count(value_intval(v).max(0) as u64),
            _ => TermsResult::Terms(as_list(v).iter().filter_map(term_from_value).collect()),
        })
    }
}

/// `WP_Term_Query`.
#[derive(Debug, Clone, Default)]
pub struct TermQuery {
    pub query_vars: Map<String, Value>,
    pub query_var_defaults: Map<String, Value>,
    pub meta_query: MetaQuery,
    pub request: String,
    /// `sql_clauses['where']` in insertion order.
    pub where_clauses: IndexMap<String, String>,
    pub terms: Option<TermsResult>,
}

fn defaults() -> Map<String, Value> {
    match json!({
        "taxonomy": null, "object_ids": null, "orderby": "name", "order": "ASC", "hide_empty": true,
        "include": [], "exclude": [], "exclude_tree": [], "number": "", "offset": "", "fields": "all",
        "name": "", "slug": "", "term_taxonomy_id": "", "hierarchical": true, "search": "",
        "name__like": "", "description__like": "", "pad_counts": false, "get": "", "child_of": 0,
        "parent": "", "childless": false, "cache_domain": "core", "cache_results": true,
        "update_term_meta_cache": true, "meta_query": "", "meta_key": "", "meta_value": "",
        "meta_type": "", "meta_compare": ""
    }) {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// `(array) $v`.
fn arr(v: &Value) -> Vec<Value> {
    match v {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        other => vec![other.clone()],
    }
}

fn parse_order(order: &Value) -> &'static str {
    match order {
        Value::String(s) if !s.is_empty() && s != "0"
            && s.eq_ignore_ascii_case("ASC") => {
                "ASC"
            }
        _ => "DESC",
    }
}

impl TermQuery {
    /// `new WP_Term_Query()`.
    pub fn new() -> TermQuery {
        TermQuery { query_var_defaults: defaults(), ..Default::default() }
    }

    /// `WP_Term_Query::parse_query( $query )`.
    pub fn parse_query(&mut self, ctx: &Ctx, query: &Map<String, Value>) {
        let query = if query.is_empty() { self.query_vars.clone() } else { query.clone() };
        let taxonomies: Option<Vec<String>> = query.get("taxonomy").filter(|v| !v.is_null()).map(|v| arr(v).iter().map(vs).collect());
        let tax_v = taxonomies.as_ref().map(|t| json!(t)).unwrap_or(Value::Null);
        let d = apply_filters(ctx, "get_terms_defaults", Value::Object(self.query_var_defaults.clone()), std::slice::from_ref(&tax_v));
        if let Value::Object(m) = d {
            self.query_var_defaults = m;
        }
        let mut q = self.query_var_defaults.clone();
        for (k, v) in query {
            q.insert(k, v);
        }
        q.insert("number".into(), json!(absint(&q["number"])));
        q.insert("offset".into(), json!(absint(&q["offset"])));
        if value_intval(&q["parent"]) > 0 {
            q.insert("child_of".into(), json!(false));
        }
        if q.get("get").and_then(Value::as_str) == Some("all") {
            q.insert("childless".into(), json!(false));
            q.insert("child_of".into(), json!(0));
            q.insert("hide_empty".into(), json!(0));
            q.insert("hierarchical".into(), json!(false));
            q.insert("pad_counts".into(), json!(false));
        }
        q.insert("taxonomy".into(), tax_v);
        self.query_vars = q;
        let v = apply_filters(ctx, "parse_term_query", json!({"query_vars": Value::Object(self.query_vars.clone())}), &[]);
        if let Some(Value::Object(m)) = v.get("query_vars") {
            self.query_vars = m.clone();
        }
    }

    /// `WP_Term_Query::query( $query )`.
    pub fn query(&mut self, ctx: &Ctx, query: &Value) -> RfResult<TermsResult> {
        self.query_vars = match rf_core::util::wp_parse_args(query, &json!({})) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.get_terms(ctx)
    }

    fn parse_orderby(&mut self, ctx: &Ctx, orderby_raw: &str) -> String {
        let ob = orderby_raw.to_lowercase();
        let mut maybe_meta = false;
        let qv = &self.query_vars;
        let orderby = if ["term_id", "name", "slug", "term_group"].contains(&ob.as_str()) {
            format!("t.{ob}")
        } else if ["count", "parent", "taxonomy", "term_taxonomy_id", "description"].contains(&ob.as_str()) {
            format!("tt.{ob}")
        } else if ob == "term_order" {
            "tr.term_order".into()
        } else if ob == "include" && qv.get("include").is_some_and(truthy) {
            let ids: Vec<String> = wp_parse_id_list(&qv["include"]).iter().map(u64::to_string).collect();
            format!("FIELD( t.term_id, {} )", ids.join(","))
        } else if ob == "slug__in" && qv.get("slug").is_some_and(|s| truthy(s) && (s.is_array() || s.is_object())) {
            let slugs: Vec<String> = as_str_list(&qv["slug"]).iter().map(|s| sanitize_title_for_query(ctx, s)).collect();
            format!("FIELD( t.slug, '{}')", slugs.join("', '"))
        } else if ob == "none" {
            String::new()
        } else if ob.is_empty() || ob == "id" || ob == "term_id" {
            "t.term_id".into()
        } else {
            maybe_meta = true;
            "t.name".into()
        };
        let mut orderby = vs(&apply_filters(
            ctx,
            "get_terms_orderby",
            json!(orderby),
            &[Value::Object(self.query_vars.clone()), self.query_vars.get("taxonomy").cloned().unwrap_or(Value::Null)],
        ));
        if maybe_meta {
            let m = self.parse_orderby_meta(ctx, &ob);
            if !m.is_empty() {
                orderby = m;
            }
        }
        orderby
    }

    fn parse_orderby_meta(&mut self, ctx: &Ctx, orderby_raw: &str) -> String {
        self.meta_query.get_sql(ctx, "term", "t", "term_id");
        let clauses = self.meta_query.get_clauses().clone();
        if clauses.is_empty() || orderby_raw.is_empty() {
            return String::new();
        }
        let primary = clauses.values().next().cloned().unwrap_or(Value::Null);
        let mut allowed: Vec<String> = Vec::new();
        let primary_key = primary.get("key").filter(|k| truthy(k)).map(vs);
        if let Some(k) = &primary_key {
            allowed.push(k.clone());
        }
        allowed.push("meta_value".into());
        allowed.push("meta_value_num".into());
        allowed.extend(clauses.keys().cloned());
        if !allowed.iter().any(|a| a == orderby_raw) {
            return String::new();
        }
        let alias = primary.get("alias").map(vs).unwrap_or_default();
        if primary_key.as_deref() == Some(orderby_raw) || orderby_raw == "meta_value" {
            if primary.get("type").is_some_and(truthy) {
                format!("CAST({alias}.meta_value AS {})", primary.get("cast").map(vs).unwrap_or_default())
            } else {
                format!("{alias}.meta_value")
            }
        } else if orderby_raw == "meta_value_num" {
            format!("{alias}.meta_value+0")
        } else if let Some(c) = clauses.get(orderby_raw) {
            format!("CAST({}.meta_value AS {})", c.get("alias").map(vs).unwrap_or_default(), c.get("cast").map(vs).unwrap_or_default())
        } else {
            String::new()
        }
    }

    fn populate_terms(&self, ctx: &Ctx, rows: &[Value]) -> RfResult<Vec<Term>> {
        let mut out = Vec::new();
        for r in rows {
            let (id, obj_id, count) = match r {
                Value::Object(m) if m.contains_key("term_id") => (
                    value_intval(&m["term_id"]).max(0) as u64,
                    m.get("object_id").map(|v| value_intval(v) as u64),
                    m.get("count").map(value_intval),
                ),
                other => (value_intval(other).max(0) as u64, None, None),
            };
            if let Ok(Some(mut t)) = get_term_full(ctx, id, "", "raw")? {
                if let Some(o) = obj_id {
                    t.object_id = Some(o);
                }
                if let Some(c) = count {
                    t.count = c;
                }
                out.push(t);
            }
        }
        Ok(out)
    }

    fn format_terms(terms: Vec<Term>, fields: &str) -> TermsResult {
        match fields {
            "id=>parent" => TermsResult::IdMap(terms.iter().map(|t| (t.term_id, json!(t.parent))).collect()),
            "ids" => TermsResult::Ids(terms.iter().map(|t| t.term_id).collect()),
            "tt_ids" => TermsResult::Ids(terms.iter().map(|t| t.term_taxonomy_id).collect()),
            "names" => TermsResult::Strings(terms.iter().map(|t| t.name.clone()).collect()),
            "slugs" => TermsResult::Strings(terms.iter().map(|t| t.slug.clone()).collect()),
            "id=>name" => TermsResult::IdMap(terms.iter().map(|t| (t.term_id, json!(t.name))).collect()),
            "id=>slug" => TermsResult::IdMap(terms.iter().map(|t| (t.term_id, json!(t.slug))).collect()),
            "all" | "all_with_object_id" => TermsResult::Terms(terms),
            _ => TermsResult::Terms(vec![]),
        }
    }

    /// `WP_Term_Query::get_terms()`.
    pub fn get_terms(&mut self, ctx: &Ctx) -> RfResult<TermsResult> {
        let qv = self.query_vars.clone();
        self.parse_query(ctx, &qv);
        self.meta_query = MetaQuery::default();
        self.meta_query.parse_query_vars(&Value::Object(self.query_vars.clone()));
        let v = apply_filters(ctx, "pre_get_terms", json!({"query_vars": Value::Object(self.query_vars.clone())}), &[]);
        if let Some(Value::Object(m)) = v.get("query_vars") {
            self.query_vars = m.clone();
        }
        let mut args = self.query_vars.clone();
        let taxonomies: Vec<String> = arr(&args["taxonomy"]).iter().map(vs).collect();
        let has_hier = if taxonomies.is_empty() { true } else { taxonomies.iter().any(|t| crate::taxonomies::is_taxonomy_hierarchical(ctx, t)) };
        if !has_hier {
            args.insert("hierarchical".into(), json!(false));
            args.insert("pad_counts".into(), json!(false));
        }
        if value_intval(&args["parent"]) > 0 {
            args.insert("child_of".into(), json!(false));
        }
        if args.get("get").and_then(Value::as_str) == Some("all") {
            args.insert("childless".into(), json!(false));
            args.insert("child_of".into(), json!(0));
            args.insert("hide_empty".into(), json!(0));
            args.insert("hierarchical".into(), json!(false));
            args.insert("pad_counts".into(), json!(false));
        }
        let a = apply_filters(ctx, "get_terms_args", Value::Object(args), &[json!(taxonomies)]);
        let mut args = match a {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let child_of_v = args.get("child_of").cloned().unwrap_or(json!(0));
        let child_of = if truthy(&child_of_v) { value_intval(&child_of_v).max(0) as u64 } else { 0 };
        let parent_v = args.get("parent").cloned().unwrap_or(json!(""));
        let fields = args.get("fields").map(vs).unwrap_or_else(|| "all".into());
        let parent_check = if child_of > 0 {
            child_of
        } else if truthy(&parent_v) {
            value_intval(&parent_v).max(0) as u64
        } else {
            0
        };
        if parent_check > 0 {
            let mut in_hier = false;
            for t in &taxonomies {
                if _get_term_hierarchy(ctx, t)?.contains_key(&parent_check) {
                    in_hier = true;
                }
            }
            if !in_hier {
                let r = if fields == "count" { TermsResult::Count(0) } else { TermsResult::Terms(vec![]) };
                self.terms = Some(r.clone());
                return Ok(r);
            }
        }
        let mut ob = self.query_vars.get("orderby").map(vs).unwrap_or_default();
        if ob == "term_order" && !self.query_vars.get("object_ids").is_some_and(truthy) {
            ob = "term_id".into();
        }
        let mut orderby = self.parse_orderby(ctx, &ob);
        if !orderby.is_empty() {
            orderby = format!("ORDER BY {orderby}");
        }
        let mut order = parse_order(self.query_vars.get("order").unwrap_or(&Value::Null)).to_string();
        self.where_clauses.clear();
        if !taxonomies.is_empty() {
            let t: Vec<String> = taxonomies.iter().map(|t| esc_sql(t)).collect();
            self.where_clauses.insert("taxonomy".into(), format!("tt.taxonomy IN ('{}')", t.join("', '")));
        }
        if !args.get("exclude").is_some_and(truthy) {
            args.insert("exclude".into(), json!([]));
        }
        if !args.get("include").is_some_and(truthy) {
            args.insert("include".into(), json!([]));
        }
        let mut exclude = args["exclude"].clone();
        let mut exclude_tree = args.get("exclude_tree").cloned().unwrap_or(json!([]));
        let include = args["include"].clone();
        if truthy(&include) {
            exclude = json!("");
            exclude_tree = json!("");
            let ids: Vec<String> = wp_parse_id_list(&include).iter().map(u64::to_string).collect();
            self.where_clauses.insert("inclusions".into(), format!("t.term_id IN ( {} )", ids.join(",")));
        }
        let mut exclusions: Vec<u64> = Vec::new();
        if truthy(&exclude_tree) {
            let tree = wp_parse_id_list(&exclude_tree);
            let mut excluded_children = tree.clone();
            for trunk in &tree {
                let r = get_terms(
                    ctx,
                    &json!({"taxonomy": taxonomies.first().cloned().unwrap_or_default(), "child_of": trunk, "fields": "ids", "hide_empty": 0}),
                )?;
                if let Ok(r) = r {
                    excluded_children.extend(r.ids());
                }
            }
            excluded_children.extend(exclusions);
            exclusions = excluded_children;
        }
        if truthy(&exclude) {
            let mut e = wp_parse_id_list(&exclude);
            e.extend(exclusions);
            exclusions = e;
        }
        if truthy(&args.get("childless").cloned().unwrap_or(json!(false))) {
            for t in &taxonomies {
                let mut k: Vec<u64> = _get_term_hierarchy(ctx, t)?.keys().copied().collect();
                k.extend(exclusions);
                exclusions = k;
            }
        }
        let excl_sql = if exclusions.is_empty() {
            String::new()
        } else {
            format!("t.term_id NOT IN ({})", exclusions.iter().map(u64::to_string).collect::<Vec<_>>().join(","))
        };
        let excl_sql = vs(&apply_filters(ctx, "list_terms_exclusions", json!(excl_sql), &[Value::Object(args.clone()), json!(taxonomies)]));
        if !excl_sql.is_empty() {
            static AND: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*AND\s*").unwrap());
            self.where_clauses.insert("exclusions".into(), AND.replace(&excl_sql, "").into_owned());
        }
        let first_tax = taxonomies.first().cloned().unwrap_or_default();
        let names: Vec<String> = match args.get("name") {
            Some(Value::String(s)) if s.is_empty() => vec![],
            Some(v) => arr(v).iter().map(vs).collect(),
            None => vec![],
        };
        if !names.is_empty() {
            let n: Vec<String> = names
                .iter()
                .map(|n| esc_sql(&stripslashes(&vs(&sanitize_term_field(ctx, "name", json!(n), 0, &first_tax, "db")))))
                .collect();
            self.where_clauses.insert("name".into(), format!("t.name IN ('{}')", n.join("', '")));
        }
        let slugs: Vec<String> = match args.get("slug") {
            Some(Value::String(s)) if s.is_empty() => vec![],
            Some(v) => arr(v).iter().map(|s| sanitize_title(ctx, &vs(s), "", "save")).collect(),
            None => vec![],
        };
        if !slugs.is_empty() {
            self.where_clauses.insert("slug".into(), format!("t.slug IN ('{}')", slugs.join("', '")));
        }
        let tt_ids: Vec<i64> = match args.get("term_taxonomy_id") {
            Some(Value::String(s)) if s.is_empty() => vec![],
            Some(v) => arr(v).iter().map(value_intval).collect(),
            None => vec![],
        };
        if !tt_ids.is_empty() {
            self.where_clauses
                .insert("term_taxonomy_id".into(), format!("tt.term_taxonomy_id IN ({})", tt_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")));
        }
        if let Some(nl) = args.get("name__like").filter(|v| truthy(v)) {
            self.where_clauses.insert("name__like".into(), format!("t.name LIKE {}", q(&format!("%{}%", rf_core::db::esc_like(&vs(nl))))));
        }
        if let Some(dl) = args.get("description__like").filter(|v| truthy(v)) {
            self.where_clauses
                .insert("description__like".into(), format!("tt.description LIKE {}", q(&format!("%{}%", rf_core::db::esc_like(&vs(dl))))));
        }
        let object_ids: Vec<i64> = match args.get("object_ids") {
            Some(Value::String(s)) if s.is_empty() => vec![],
            Some(v) => arr(v).iter().map(value_intval).collect(),
            None => vec![],
        };
        if !object_ids.is_empty() {
            self.where_clauses
                .insert("object_ids".into(), format!("tr.object_id IN ({})", object_ids.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")));
            args.insert("hide_empty".into(), json!(false));
        }
        let parent_set = !(parent_v.as_str() == Some(""));
        if parent_set {
            let p = value_intval(&parent_v);
            self.where_clauses.insert("parent".into(), format!("tt.parent = '{p}'"));
        }
        let mut hierarchical = truthy(&args.get("hierarchical").cloned().unwrap_or(json!(true)));
        if fields == "count" {
            hierarchical = false;
        }
        let hide_empty = truthy(&args.get("hide_empty").cloned().unwrap_or(json!(true)));
        if hide_empty && !hierarchical {
            self.where_clauses.insert("count".into(), "tt.count > 0".into());
        }
        let number = absint(&args.get("number").cloned().unwrap_or(json!(0)));
        let offset = absint(&args.get("offset").cloned().unwrap_or(json!(0)));
        let mut limits = String::new();
        if number > 0 && !hierarchical && child_of == 0 && !parent_set {
            limits = if offset > 0 { format!("LIMIT {offset},{number}") } else { format!("LIMIT {number}") };
        }
        if let Some(s) = args.get("search").filter(|v| truthy(v)) {
            let like = format!("%{}%", rf_core::db::esc_like(&vs(s)));
            self.where_clauses.insert("search".into(), format!("((t.name LIKE {}) OR (t.slug LIKE {}))", q(&like), q(&like)));
        }
        let mut join = String::new();
        let mut distinct = String::new();
        self.meta_query.parse_query_vars(&Value::Object(self.query_vars.clone()));
        let mq = self.meta_query.get_sql(ctx, "term", "t", "term_id").unwrap_or_default();
        if !self.meta_query.get_clauses().is_empty() {
            join.push_str(&mq.join);
            static AND: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*AND\s*").unwrap());
            self.where_clauses.insert("meta_query".into(), AND.replace(&mq.where_, "").into_owned());
            distinct.push_str("DISTINCT");
        }
        let selects: Vec<String> = if fields == "count" {
            orderby.clear();
            order.clear();
            vec!["COUNT(*)".into()]
        } else {
            let mut s = vec!["t.term_id".to_string()];
            if fields == "all_with_object_id" && !object_ids.is_empty() {
                s.push("tr.object_id".into());
            }
            s
        };
        let sel = apply_filters(ctx, "get_terms_fields", json!(selects), &[Value::Object(args.clone()), json!(taxonomies)]);
        let mut fields_sql = as_str_list(&sel).join(", ");
        let db = ctx.db();
        join.push_str(&format!(" INNER JOIN {} AS tt ON t.term_id = tt.term_id", db.term_taxonomy()));
        if self.query_vars.get("object_ids").is_some_and(truthy) {
            join.push_str(&format!(" INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id", db.term_relationships()));
            distinct = "DISTINCT".into();
        }
        let mut where_ = self.where_clauses.values().cloned().collect::<Vec<_>>().join(" AND ");
        let clauses = apply_filters(
            ctx,
            "terms_clauses",
            json!({"fields": fields_sql, "join": join, "where": where_, "distinct": distinct, "orderby": orderby, "order": order, "limits": limits}),
            &[json!(taxonomies), Value::Object(args.clone())],
        );
        let g = |k: &str| clauses.get(k).map(vs).unwrap_or_default();
        fields_sql = g("fields");
        join = g("join");
        where_ = g("where");
        distinct = g("distinct");
        let orderby = g("orderby");
        let order = g("order");
        let limits = g("limits");
        let fields_is_filtered = selects.join(", ") != fields_sql;
        if !where_.is_empty() {
            where_ = format!("WHERE {where_}");
        }
        let select = format!("SELECT {distinct} {fields_sql}");
        let from = format!("FROM {} AS t {join}", db.terms());
        let ob_sql = if orderby.is_empty() { String::new() } else { format!("{orderby} {order}") };
        self.request = format!("{select}\n\t\t\t {from}\n\t\t\t {where_}\n\t\t\t {ob_sql}\n\t\t\t {limits}");

        let pre = apply_filters(ctx, "terms_pre_query", Value::Null, &[json!({"request": self.request, "query_vars": Value::Object(self.query_vars.clone())})]);
        if !pre.is_null() {
            let r = TermsResult::from_value(&pre, &fields).unwrap_or(TermsResult::Terms(vec![]));
            self.terms = Some(r.clone());
            return Ok(r);
        }
        let cache_results = truthy(&args.get("cache_results").cloned().unwrap_or(json!(true)));
        let update_meta = truthy(&args.get("update_term_meta_cache").cloned().unwrap_or(json!(true)));
        let pad_counts = truthy(&args.get("pad_counts").cloned().unwrap_or(json!(false)));
        let mut cache_args = Map::new();
        for k in self.query_var_defaults.keys() {
            if let Some(v) = args.get(k) {
                cache_args.insert(k.clone(), v.clone());
            }
        }
        cache_args.shift_remove("cache_results");
        cache_args.shift_remove("update_term_meta_cache");
        if fields != "count" && fields != "all_with_object_id" {
            cache_args.insert("fields".into(), json!("all"));
        }
        let cache_key = format!(
            "get_terms:{}",
            rf_core::util::md5_hex(format!("{}{}", rf_core::php::serialize(&Value::Object(cache_args)), self.request).as_bytes())
        );
        let last_changed = vec![wp_cache_get_last_changed(ctx, "terms")];
        if cache_results
            && let Some(cache) = wp_cache_get_salted(ctx, &cache_key, "term-queries", &last_changed) {
                let r = if fields == "ids" {
                    TermsResult::Ids(as_list(&cache).iter().map(|v| value_intval(v) as u64).collect())
                } else if fields == "count" {
                    TermsResult::Count(value_intval(&cache).max(0) as u64)
                } else {
                    let rows = as_list(&cache);
                    let ids: Vec<u64> = rows
                        .iter()
                        .map(|r| match r {
                            Value::Object(m) => m.get("term_id").map(value_intval).unwrap_or(0) as u64,
                            o => value_intval(o) as u64,
                        })
                        .collect();
                    _prime_term_caches(ctx, &ids, update_meta)?;
                    let objs = self.populate_terms(ctx, &rows)?;
                    Self::format_terms(objs, &fields)
                };
                self.terms = Some(r.clone());
                return Ok(r);
            }
        if fields == "count" {
            let c = db.get_var(&self.request, ())?.unwrap_or_else(|| "0".into());
            if cache_results {
                wp_cache_set_salted(ctx, &cache_key, json!(c), "term-queries", &last_changed);
            }
            let r = TermsResult::Count(rf_core::php::intval(&c).max(0) as u64);
            self.terms = Some(r.clone());
            return Ok(r);
        }
        let rows: Vec<Value> = db.get_results(&self.request, ())?.iter().map(|r| r.to_value()).collect();
        if rows.is_empty() {
            if cache_results {
                wp_cache_set_salted(ctx, &cache_key, json!([]), "term-queries", &last_changed);
            }
            let r = Self::format_terms(vec![], &fields);
            self.terms = Some(r.clone());
            return Ok(r);
        }
        let ids: Vec<u64> = rows.iter().map(|r| r.get("term_id").map(value_intval).unwrap_or(0) as u64).collect();
        _prime_term_caches(ctx, &ids, false)?;
        let mut objs = self.populate_terms(ctx, &rows)?;
        if child_of > 0 {
            for t in &taxonomies {
                if !_get_term_hierarchy(ctx, t)?.is_empty() {
                    objs = _get_term_children(ctx, child_of, &objs, t)?;
                }
            }
        }
        if pad_counts && fields == "all" {
            for t in &taxonomies {
                _pad_term_counts(ctx, &mut objs, t)?;
            }
        }
        if hierarchical && hide_empty {
            let mut kept = Vec::new();
            for t in objs {
                if t.count == 0 {
                    let mut has = false;
                    if let Ok(children) = super::get_term_children(ctx, t.term_id, &t.taxonomy)? {
                        for c in children {
                            if super::get_term(ctx, c, &t.taxonomy)?.is_some_and(|c| c.count != 0) {
                                has = true;
                                break;
                            }
                        }
                    }
                    if !has {
                        continue;
                    }
                }
                kept.push(t);
            }
            objs = kept;
        }
        if hierarchical && number > 0 {
            objs = if offset as usize >= objs.len() { vec![] } else { objs.into_iter().skip(offset as usize).take(number as usize).collect() };
        }
        let term_cache: Value = if fields == "all_with_object_id" && !object_ids.is_empty() {
            Value::Array(objs.iter().map(|t| json!({"term_id": t.term_id, "object_id": t.object_id})).collect())
        } else if fields == "all" && pad_counts {
            Value::Array(objs.iter().map(|t| json!({"term_id": t.term_id, "count": t.count})).collect())
        } else if fields_is_filtered {
            Value::Array(objs.iter().map(term_to_value).collect())
        } else {
            json!(objs.iter().map(|t| t.term_id).collect::<Vec<_>>())
        };
        if cache_results {
            wp_cache_set_salted(ctx, &cache_key, term_cache, "term-queries", &last_changed);
        }
        let r = Self::format_terms(objs, &fields);
        self.terms = Some(r.clone());
        Ok(r)
    }
}

fn stripslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n) = it.next() {
                out.push(if n == '0' { '\0' } else { n });
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `get_terms( $args )`. Legacy calls (a taxonomy name or list as `args`) are supported.
pub fn get_terms(ctx: &Ctx, args: &Value) -> RfResult<Result<TermsResult, WpError>> {
    let tq_defaults = defaults();
    let parsed = match rf_core::util::wp_parse_args(args, &json!({})) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let legacy = !parsed.keys().any(|k| tq_defaults.contains_key(k)) && !matches!(args, Value::Object(_));
    let mut a: Map<String, Value> = Map::new();
    a.insert("suppress_filter".into(), json!(false));
    if legacy {
        a.insert("taxonomy".into(), json!(arr(args)));
    } else {
        for (k, v) in parsed {
            a.insert(k, v);
        }
        if let Some(t) = a.get("taxonomy").cloned()
            && !t.is_null() {
                a.insert("taxonomy".into(), json!(arr(&t)));
            }
    }
    if let Some(t) = a.get("taxonomy").filter(|t| truthy(t)) {
        for tax in arr(t) {
            if !crate::taxonomies::taxonomy_exists(ctx, &vs(&tax)) {
                return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
            }
        }
    }
    let suppress = truthy(&a.shift_remove("suppress_filter").unwrap_or(json!(false)));
    let mut tq = TermQuery::new();
    let terms = tq.query(ctx, &Value::Object(a))?;
    if suppress {
        return Ok(Ok(terms));
    }
    let fields = tq.query_vars.get("fields").map(vs).unwrap_or_else(|| "all".into());
    let tv = terms.to_value();
    let f = apply_filters(
        ctx,
        "get_terms",
        tv.clone(),
        &[tq.query_vars.get("taxonomy").cloned().unwrap_or(Value::Null), Value::Object(tq.query_vars.clone())],
    );
    if f == tv {
        return Ok(Ok(terms));
    }
    Ok(Ok(TermsResult::from_value(&f, &fields).unwrap_or(terms)))
}

/// `get_terms()` returning just the term objects (empty on error / other `fields`).
pub fn get_terms_list(ctx: &Ctx, args: &Value) -> RfResult<Vec<Term>> {
    Ok(match get_terms(ctx, args)? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    })
}
