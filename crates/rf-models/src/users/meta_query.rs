//! `WP_Meta_Query` (wp-includes/class-wp-meta-query.php), used by `WP_User_Query`,
//! `WP_Term_Query` and `WP_Comment_Query`.
//!
//! Queries are PHP-like arrays ([`Value`] objects / lists). The generated SQL matches
//! WordPress, including table aliases (`wp_usermeta`, `mt1`, `mt2` ...) and whitespace.

use super::util::{esc_sql, q, vs};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Value, json};
use serde_json::Map;

/// SQL pieces returned by [`MetaQuery::get_sql`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetaSql {
    pub join: String,
    pub where_: String,
}

/// `WP_Meta_Query`.
#[derive(Debug, Clone, Default)]
pub struct MetaQuery {
    /// Sanitized queries (`$this->queries`), with a `relation` key.
    pub queries: Map<String, Value>,
    pub relation: String,
    pub meta_table: String,
    pub meta_id_column: String,
    pub primary_table: String,
    pub primary_id_column: String,
    table_aliases: Vec<String>,
    /// Named clauses (`$this->clauses`), each with `alias` and `cast` filled in.
    pub clauses: Map<String, Value>,
    has_or_relation: bool,
}

/// Turn a PHP list or map into ordered `(key, value)` pairs.
fn entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => Vec::new(),
    }
}

fn is_array(v: &Value) -> bool {
    v.is_array() || v.is_object()
}

fn isset(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(|x| !x.is_null())
}

fn is_int_key(k: &str) -> bool {
    !k.is_empty() && k.parse::<i64>().is_ok() && (k == "0" || !k.starts_with('0'))
}

impl MetaQuery {
    /// `new WP_Meta_Query( $meta_query )`.
    pub fn new(meta_query: &Value) -> MetaQuery {
        let mut m = MetaQuery::default();
        m.construct(meta_query);
        m
    }

    fn construct(&mut self, meta_query: &Value) {
        // PHP: `if ( ! $meta_query ) return;` leaves `$this->queries` untouched.
        if !rf_core::php::truthy(meta_query) {
            return;
        }
        self.relation = match meta_query.get("relation") {
            Some(r) => Self::sanitize_relation(r).into(),
            None => "AND".into(),
        };
        self.queries = self.sanitize_query(meta_query);
    }

    /// `WP_Meta_Query::sanitize_relation()`.
    pub fn sanitize_relation(r: &Value) -> &'static str {
        if r.as_str().is_some_and(|s| s.eq_ignore_ascii_case("OR")) { "OR" } else { "AND" }
    }

    fn is_first_order_clause(q: &Value) -> bool {
        isset(q, "key") || isset(q, "value")
    }

    /// `WP_Meta_Query::sanitize_query()`.
    pub fn sanitize_query(&mut self, queries: &Value) -> Map<String, Value> {
        let mut clean = Map::new();
        if !is_array(queries) {
            return clean;
        }
        let mut relation: Option<Value> = None;
        for (key, query) in entries(queries) {
            if key == "relation" {
                relation = Some(query);
            } else if !is_array(&query) {
                continue;
            } else if Self::is_first_order_clause(&query) {
                let mut query = match query {
                    Value::Array(a) => Value::Object(a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect()),
                    o => o,
                };
                if query.get("value").is_some_and(|v| v.as_array().is_some_and(|a| a.is_empty()) || v.as_object().is_some_and(|o| o.is_empty())) {
                    query.as_object_mut().unwrap().shift_remove("value");
                }
                if !Self::is_first_order_clause(&query) {
                    query = Value::Object(self.sanitize_query(&query));
                } else if let Some(r) = query.get("relation").cloned() {
                    query["relation"] = json!(Self::sanitize_relation(&r));
                }
                clean.insert(key, query);
            } else {
                let c = self.sanitize_query(&query);
                if !c.is_empty() {
                    clean.insert(key, Value::Object(c));
                }
            }
        }
        if clean.is_empty() {
            return clean;
        }
        if relation.as_ref().is_some_and(|r| Self::sanitize_relation(r) == "OR") {
            clean.insert("relation".into(), json!("OR"));
            self.has_or_relation = true;
        } else if clean.len() == 1 {
            clean.insert("relation".into(), json!("OR"));
        } else {
            clean.insert("relation".into(), json!("AND"));
        }
        clean
    }

    /// `WP_Meta_Query::parse_query_vars( $qv )` (`meta_key`, `meta_value`, `meta_compare`,
    /// `meta_type`, `meta_compare_key`, `meta_type_key`, `meta_query`).
    pub fn parse_query_vars(&mut self, qv: &Value) {
        let mut primary = Map::new();
        for key in ["key", "compare", "type", "compare_key", "type_key"] {
            if let Some(v) = qv.get(format!("meta_{key}"))
                && rf_core::php::truthy(v) {
                    primary.insert(key.into(), v.clone());
                }
        }
        if let Some(v) = qv.get("meta_value") {
            let nonempty = match v {
                Value::Null => false,
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
                _ => true,
            };
            if nonempty {
                primary.insert("value".into(), v.clone());
            }
        }
        let existing = match qv.get("meta_query") {
            Some(v) if is_array(v) => v.clone(),
            _ => Value::Array(vec![]),
        };
        let existing_nonempty = rf_core::php::truthy(&existing);
        let mq = if !primary.is_empty() && existing_nonempty {
            json!({"relation": "AND", "0": Value::Object(primary), "1": existing})
        } else if !primary.is_empty() {
            json!([Value::Object(primary)])
        } else if existing_nonempty {
            existing
        } else {
            Value::Array(vec![])
        };
        self.construct(&mq);
    }

    /// `$this->meta_query->queries = $raw; $this->meta_query->parse_query_vars( $this->meta_query->queries );`
    /// as `WP_User_Query` does. The re-parse finds no `meta_*` vars, so the raw
    /// (unsanitized) queries are kept as-is, exactly like PHP.
    pub fn set_queries_raw(&mut self, queries: Map<String, Value>) {
        self.queries = queries;
        let qv = Value::Object(self.queries.clone());
        self.parse_query_vars(&qv);
    }

    /// `WP_Meta_Query::get_cast_for_type()`.
    pub fn get_cast_for_type(t: &str) -> String {
        static RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"^(?:BINARY|CHAR|DATE|DATETIME|SIGNED|UNSIGNED|TIME|NUMERIC(?:\(\d+(?:,\s?\d+)?\))?|DECIMAL(?:\(\d+(?:,\s?\d+)?\))?)$").unwrap()
        });
        if t.is_empty() {
            return "CHAR".into();
        }
        let up = t.to_uppercase();
        if !RE.is_match(&up) {
            return "CHAR".into();
        }
        if up == "NUMERIC" { "SIGNED".into() } else { up }
    }

    /// `WP_Meta_Query::get_sql( $type, $primary_table, $primary_id_column )`.
    pub fn get_sql(&mut self, ctx: &Ctx, meta_type: &str, primary_table: &str, primary_id_column: &str) -> Option<MetaSql> {
        let meta_table = match meta_type {
            "user" => ctx.db().usermeta(),
            "term" => ctx.db().termmeta(),
            "comment" => ctx.db().commentmeta(),
            "post" => ctx.db().postmeta(),
            _ => return None,
        };
        self.table_aliases.clear();
        self.clauses = Map::new();
        self.meta_table = meta_table;
        self.meta_id_column = format!("{meta_type}_id");
        self.primary_table = primary_table.to_string();
        self.primary_id_column = primary_id_column.to_string();
        let mut queries = self.queries.clone();
        let (mut join, mut where_) = self.get_sql_for_query(ctx, &mut queries, 0);
        if !where_.is_empty() {
            where_ = format!(" AND {where_}");
        }
        if join.contains("LEFT JOIN") {
            join = join.replace("INNER JOIN", "LEFT JOIN");
        }
        let sql = json!({"join": join, "where": where_});
        let sql = apply_filters(
            ctx,
            "get_meta_sql",
            sql,
            &[Value::Object(self.queries.clone()), json!(meta_type), json!(primary_table), json!(primary_id_column), Value::Null],
        );
        Some(MetaSql { join: sql.get("join").map(vs).unwrap_or_default(), where_: sql.get("where").map(vs).unwrap_or_default() })
    }

    fn get_sql_for_query(&mut self, ctx: &Ctx, query: &mut Map<String, Value>, depth: usize) -> (String, String) {
        let mut joins: Vec<String> = Vec::new();
        let mut wheres: Vec<String> = Vec::new();
        let indent = "  ".repeat(depth);
        let mut relation = String::new();
        let keys: Vec<String> = query.keys().cloned().collect();
        for key in keys {
            if key == "relation" {
                relation = Self::sanitize_relation(&query["relation"]).into();
                continue;
            }
            let clause = query[&key].clone();
            if !is_array(&clause) {
                continue;
            }
            if Self::is_first_order_clause(&clause) {
                let mut clause = clause;
                let parent = Value::Object(query.clone());
                let (cj, cw) = self.get_sql_for_clause(ctx, &mut clause, &parent, &key);
                query.insert(key.clone(), clause);
                match cw.len() {
                    0 => wheres.push(String::new()),
                    1 => wheres.push(cw[0].clone()),
                    _ => wheres.push(format!("( {} )", cw.join(" AND "))),
                }
                joins.extend(cj);
            } else {
                let mut sub = match clause {
                    Value::Object(m) => m,
                    Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
                    _ => Map::new(),
                };
                let (j, w) = self.get_sql_for_query(ctx, &mut sub, depth + 1);
                query.insert(key.clone(), Value::Object(sub));
                wheres.push(w);
                joins.push(j);
            }
        }
        joins.retain(|j| !j.is_empty());
        wheres.retain(|w| !w.is_empty());
        if relation.is_empty() {
            relation = "AND".into();
        }
        let mut join = String::new();
        if !joins.is_empty() {
            let mut uniq: Vec<String> = Vec::new();
            for j in joins {
                if !uniq.contains(&j) {
                    uniq.push(j);
                }
            }
            join = uniq.join(" ");
        }
        let mut where_ = String::new();
        if !wheres.is_empty() {
            let sep = format!(" \n  {indent}{relation} \n  {indent}");
            where_ = format!("( \n  {indent}{}\n{indent})", wheres.join(&sep));
        }
        (join, where_)
    }

    fn find_compatible_table_alias(&self, ctx: &Ctx, clause: &Value, parent: &Value) -> Option<String> {
        let mut alias: Option<String> = None;
        let parent_rel = parent.get("relation").and_then(Value::as_str).unwrap_or("AND");
        for (_, sibling) in entries(parent) {
            let Some(sa) = sibling.get("alias").filter(|a| rf_core::php::truthy(a)) else { continue };
            if !is_array(&sibling) || !Self::is_first_order_clause(&sibling) {
                continue;
            }
            let compatible: &[&str] = if parent_rel == "OR" {
                &["=", "IN", "BETWEEN", "LIKE", "REGEXP", "RLIKE", ">", ">=", "<", "<="]
            } else if isset(&sibling, "key") && isset(clause, "key") && sibling["key"] == clause["key"] {
                &["!=", "NOT IN", "NOT LIKE"]
            } else {
                &[]
            };
            let cc = clause.get("compare").map(vs).unwrap_or_default().to_uppercase();
            let sc = sibling.get("compare").map(vs).unwrap_or_default().to_uppercase();
            if compatible.contains(&cc.as_str()) && compatible.contains(&sc.as_str()) {
                static W: Lazy<Regex> = Lazy::new(|| Regex::new(r"\W").unwrap());
                alias = Some(W.replace_all(&vs(sa), "_").into_owned());
                break;
            }
        }
        let v = apply_filters(
            ctx,
            "meta_query_find_compatible_table_alias",
            alias.clone().map(Value::String).unwrap_or(Value::Bool(false)),
            &[clause.clone(), parent.clone()],
        );
        match v {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    /// `WP_Meta_Query::get_sql_for_clause()` → (joins, wheres).
    fn get_sql_for_clause(&mut self, ctx: &Ctx, clause: &mut Value, parent: &Value, clause_key: &str) -> (Vec<String>, Vec<String>) {
        const NON_NUMERIC: [&str; 11] = ["=", "!=", "LIKE", "NOT LIKE", "IN", "NOT IN", "EXISTS", "NOT EXISTS", "RLIKE", "REGEXP", "NOT REGEXP"];
        const NUMERIC: [&str; 6] = [">", ">=", "<", "<=", "BETWEEN", "NOT BETWEEN"];
        let mut joins = Vec::new();
        let mut wheres = Vec::new();
        let compare = if let Some(c) = clause.get("compare") {
            vs(c).to_uppercase()
        } else if clause.get("value").is_some_and(is_array) {
            "IN".into()
        } else {
            "=".into()
        };
        let compare = if NON_NUMERIC.contains(&compare.as_str()) || NUMERIC.contains(&compare.as_str()) { compare } else { "=".into() };
        clause["compare"] = json!(compare);
        let compare_key = if let Some(c) = clause.get("compare_key") {
            vs(c).to_uppercase()
        } else if clause.get("key").is_some_and(is_array) {
            "IN".into()
        } else {
            "=".into()
        };
        let compare_key = if NON_NUMERIC.contains(&compare_key.as_str()) { compare_key } else { "=".into() };
        clause["compare_key"] = json!(compare_key);
        let meta_table = self.meta_table.clone();
        let pt = self.primary_table.clone();
        let pid = self.primary_id_column.clone();
        let mid = self.meta_id_column.clone();
        let key_s = clause.get("key").map(vs).unwrap_or_default();

        let alias = match self.find_compatible_table_alias(ctx, clause, parent) {
            Some(a) => a,
            None => {
                let i = self.table_aliases.len();
                let alias = if i > 0 { format!("mt{i}") } else { meta_table.clone() };
                let mut join = String::new();
                if compare == "NOT EXISTS" {
                    join.push_str(&format!(" LEFT JOIN {meta_table}"));
                    if i > 0 {
                        join.push_str(&format!(" AS {alias}"));
                    }
                    if compare_key == "LIKE" {
                        let like = format!("%{}%", rf_core::db::esc_like(&key_s));
                        join.push_str(&format!(" ON ( {pt}.{pid} = {alias}.{mid} AND {alias}.meta_key LIKE {} )", q(&like)));
                    } else {
                        join.push_str(&format!(" ON ( {pt}.{pid} = {alias}.{mid} AND {alias}.meta_key = {} )", q(&key_s)));
                    }
                } else {
                    join.push_str(&format!(" INNER JOIN {meta_table}"));
                    if i > 0 {
                        join.push_str(&format!(" AS {alias}"));
                    }
                    join.push_str(&format!(" ON ( {pt}.{pid} = {alias}.{mid} )"));
                }
                self.table_aliases.push(alias.clone());
                joins.push(join);
                alias
            }
        };
        clause["alias"] = json!(alias);
        let meta_type = Self::get_cast_for_type(&clause.get("type").map(vs).unwrap_or_default());
        clause["cast"] = json!(meta_type);
        let mut ck = if is_int_key(clause_key) || clause_key.is_empty() { alias.clone() } else { clause_key.to_string() };
        let base = ck.clone();
        let mut it = 1;
        while self.clauses.contains_key(&ck) {
            ck = format!("{base}-{it}");
            it += 1;
        }
        self.clauses.insert(ck, clause.clone());

        if clause.get("key").is_some() {
            if compare == "NOT EXISTS" {
                wheres.push(format!("{alias}.{mid} IS NULL"));
            } else {
                let (mut start, mut end, mut sub_alias) = (String::new(), String::new(), String::new());
                if ["!=", "NOT IN", "NOT LIKE", "NOT EXISTS", "NOT REGEXP"].contains(&compare_key.as_str()) {
                    let i = self.table_aliases.len();
                    sub_alias = if i > 0 { format!("mt{i}") } else { meta_table.clone() };
                    self.table_aliases.push(sub_alias.clone());
                    let pm = ctx.db().postmeta();
                    start = format!("NOT EXISTS (SELECT 1 FROM {pm} {sub_alias} WHERE {sub_alias}.post_ID = {alias}.post_ID ");
                    end = "LIMIT 1)".into();
                }
                let key_list = || -> Vec<String> { super::util::as_str_list(clause.get("key").unwrap_or(&Value::Null)) };
                let w = match compare_key.as_str() {
                    "=" | "EXISTS" => format!("{alias}.meta_key = {}", q(key_s.trim())),
                    "LIKE" => format!("{alias}.meta_key LIKE {}", q(&format!("%{}%", rf_core::db::esc_like(key_s.trim())))),
                    "IN" => format!("{alias}.meta_key IN ({})", key_list().iter().map(|k| q(k)).collect::<Vec<_>>().join(",")),
                    "RLIKE" | "REGEXP" => {
                        let binary = clause.get("type_key").map(vs).is_some_and(|t| t.eq_ignore_ascii_case("BINARY"));
                        let (cast, mk) = if binary { ("BINARY", format!("CAST({alias}.meta_key AS BINARY)")) } else { ("", format!("{alias}.meta_key")) };
                        format!("{mk} {compare_key} {cast} {}", q(key_s.trim()))
                    }
                    "!=" | "NOT EXISTS" => format!("{start}AND {sub_alias}.meta_key = {} {end}", q(&key_s)),
                    "NOT LIKE" => format!("{start}AND {sub_alias}.meta_key LIKE {} {end}", q(&format!("%{}%", rf_core::db::esc_like(key_s.trim())))),
                    "NOT IN" => format!(
                        "{start}AND {sub_alias}.meta_key IN ({}) {end}",
                        key_list().iter().map(|k| q(k)).collect::<Vec<_>>().join(",")
                    ),
                    "NOT REGEXP" => {
                        let binary = clause.get("type_key").map(vs).is_some_and(|t| t.eq_ignore_ascii_case("BINARY"));
                        let (cast, mk) =
                            if binary { ("BINARY", format!("CAST({sub_alias}.meta_key AS BINARY)")) } else { ("", format!("{sub_alias}.meta_key")) };
                        format!("{start}AND {mk} REGEXP {cast} {} {end}", q(&key_s))
                    }
                    _ => String::new(),
                };
                wheres.push(w);
            }
        }

        if let Some(mv) = clause.get("value").cloned() {
            let mut cmp = compare.clone();
            let list = |v: &Value| -> Vec<String> {
                match v {
                    Value::Array(_) | Value::Object(_) => super::util::as_str_list(v),
                    other => {
                        static SPLIT: Lazy<Regex> = Lazy::new(|| Regex::new(r"[,\s]+").unwrap());
                        SPLIT.split(&vs(other)).map(str::to_string).collect()
                    }
                }
            };
            let scalar = match &mv {
                Value::String(s) => s.trim().to_string(),
                other => vs(other),
            };
            let w = match compare.as_str() {
                "IN" | "NOT IN" => format!("({})", list(&mv).iter().map(|s| q(s)).collect::<Vec<_>>().join(",")),
                "BETWEEN" | "NOT BETWEEN" => {
                    let l = list(&mv);
                    format!("{} AND {}", q(l.first().map(String::as_str).unwrap_or("")), q(l.get(1).map(String::as_str).unwrap_or("")))
                }
                "LIKE" | "NOT LIKE" => q(&format!("%{}%", rf_core::db::esc_like(&scalar))),
                "EXISTS" => {
                    cmp = "=".into();
                    q(&scalar)
                }
                "NOT EXISTS" => String::new(),
                _ => q(&scalar),
            };
            if !w.is_empty() {
                if meta_type == "CHAR" {
                    wheres.push(format!("{alias}.meta_value {cmp} {w}"));
                } else {
                    wheres.push(format!("CAST({alias}.meta_value AS {meta_type}) {cmp} {w}"));
                }
            }
        }
        if wheres.len() > 1 {
            wheres = vec![format!("( {} )", wheres.join(" AND "))];
        }
        (joins, wheres)
    }

    /// `WP_Meta_Query::get_clauses()`.
    pub fn get_clauses(&self) -> &Map<String, Value> {
        &self.clauses
    }

    /// `WP_Meta_Query::has_or_relation()`.
    pub fn has_or_relation(&self) -> bool {
        self.has_or_relation
    }

    /// Whether there are any queries.
    pub fn is_empty(&self) -> bool {
        self.queries.is_empty()
    }
}

/// Escape helper re-export for SQL built from meta clauses.
pub fn esc(s: &str) -> String {
    esc_sql(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast() {
        assert_eq!(MetaQuery::get_cast_for_type("numeric"), "SIGNED");
        assert_eq!(MetaQuery::get_cast_for_type("decimal(10,2)"), "DECIMAL(10,2)");
        assert_eq!(MetaQuery::get_cast_for_type("bogus"), "CHAR");
    }

    #[test]
    fn sanitize() {
        let mut m = MetaQuery::default();
        m.parse_query_vars(&json!({"meta_key": "a", "meta_value": "b"}));
        assert_eq!(Value::Object(m.queries.clone()), json!({"0": {"key": "a", "value": "b"}, "relation": "OR"}));
    }
}
