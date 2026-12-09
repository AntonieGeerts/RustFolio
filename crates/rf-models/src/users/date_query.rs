//! `WP_Date_Query` (wp-includes/class-wp-date-query.php): the `date_query` argument of
//! `WP_User_Query` (`user_registered`) and `WP_Comment_Query` (`comment_date`).
//!
//! Validation (`validate_date_values`) only emits `_doing_it_wrong` notices in PHP and
//! never changes the SQL, so it is not ported.

use super::util::{SiteTz, esc_sql, vs, wp_timezone};
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeZone};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::apply_filters;
use rf_core::php::{absint, is_numeric, value_intval};
use rf_core::{Ctx, Value, json};
use serde_json::Map;

const TIME_KEYS: [&str; 14] =
    ["after", "before", "year", "month", "monthnum", "week", "w", "dayofyear", "day", "dayofweek", "dayofweek_iso", "hour", "minute", "second"];
const COMPARES: [&str; 10] = ["=", "!=", ">", ">=", "<", "<=", "IN", "NOT IN", "BETWEEN", "NOT BETWEEN"];

/// `WP_Date_Query`.
#[derive(Debug, Clone)]
pub struct DateQuery {
    pub queries: Map<String, Value>,
    pub relation: String,
    pub column: String,
    pub compare: String,
}

fn is_arr(v: &Value) -> bool {
    v.is_array() || v.is_object()
}

fn to_map(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        _ => Map::new(),
    }
}

fn isset(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).is_some_and(|v| !v.is_null())
}

fn val_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => is_numeric(s),
        _ => false,
    }
}

impl DateQuery {
    /// `new WP_Date_Query( $date_query, $default_column )`.
    pub fn new(ctx: &Ctx, date_query: &Value, default_column: &str) -> DateQuery {
        let mut dq = DateQuery { queries: Map::new(), relation: "AND".into(), column: "post_date".into(), compare: "=".into() };
        if !rf_core::php::truthy(date_query) || !is_arr(date_query) {
            return dq;
        }
        let mut q = to_map(date_query);
        dq.relation = match q.get("relation") {
            Some(r) => Self::sanitize_relation(&vs(r)).into(),
            None => "AND".into(),
        };
        if !q.contains_key("0") {
            q = Map::from_iter([("0".to_string(), Value::Object(q))]);
        }
        let col = match q.get("column").filter(|c| rf_core::php::truthy(c)) {
            Some(c) => esc_sql(&vs(c)),
            None => esc_sql(default_column),
        };
        q.insert("column".into(), json!(col));
        // PHP validates `$this->column` (always 'post_date') rather than the passed column.
        dq.column = dq.validate_column(ctx, &dq.column.clone());
        dq.compare = dq.get_compare(&q);
        dq.queries = dq.sanitize_query(&q, None);
        dq
    }

    /// `WP_Date_Query::sanitize_relation()`.
    pub fn sanitize_relation(r: &str) -> &'static str {
        if r.eq_ignore_ascii_case("OR") { "OR" } else { "AND" }
    }

    /// `WP_Date_Query::get_compare()`.
    pub fn get_compare(&self, q: &Map<String, Value>) -> String {
        if let Some(c) = q.get("compare").and_then(Value::as_str)
            && COMPARES.contains(&c) {
                return c.to_uppercase();
            }
        self.compare.clone()
    }

    fn is_first_order_clause(q: &Map<String, Value>) -> bool {
        TIME_KEYS.iter().any(|k| q.contains_key(*k))
    }

    /// `WP_Date_Query::sanitize_query()`.
    pub fn sanitize_query(&self, queries: &Map<String, Value>, parent: Option<&Map<String, Value>>) -> Map<String, Value> {
        let mut queries: Map<String, Value> =
            queries.iter().filter(|(k, v)| !(is_numeric(k) && !is_arr(v))).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (dk, dv) in [("column", "post_date"), ("compare", "="), ("relation", "AND")] {
            if isset(&queries, dk) {
                continue;
            }
            let v = parent.and_then(|p| p.get(dk)).filter(|v| !v.is_null()).cloned().unwrap_or(json!(dv));
            queries.insert(dk.into(), v);
        }
        let rel = Self::sanitize_relation(&vs(&queries["relation"]));
        queries.insert("relation".into(), json!(rel));
        let mut cleaned = Map::new();
        let mut next = 0usize;
        for (key, q) in &queries {
            if !is_arr(q) || TIME_KEYS.contains(&key.as_str()) {
                if let Ok(n) = key.parse::<usize>() {
                    next = next.max(n + 1);
                }
                cleaned.insert(key.clone(), q.clone());
            } else {
                let sub = self.sanitize_query(&to_map(q), Some(&queries));
                cleaned.insert(next.to_string(), Value::Object(sub));
                next += 1;
            }
        }
        cleaned
    }

    /// `WP_Date_Query::validate_column()`.
    pub fn validate_column(&self, ctx: &Ctx, column: &str) -> String {
        let db = ctx.db();
        let mut column = column.to_string();
        if !column.contains('.') {
            let valid = [
                "post_date",
                "post_date_gmt",
                "post_modified",
                "post_modified_gmt",
                "comment_date",
                "comment_date_gmt",
                "user_registered",
            ];
            let valid = apply_filters(ctx, "date_query_valid_columns", json!(valid), &[]);
            if !super::util::as_str_list(&valid).contains(&column) {
                column = "post_date".into();
            }
            let known: [(String, &[&str]); 3] = [
                (db.posts(), &["post_date", "post_date_gmt", "post_modified", "post_modified_gmt"]),
                (db.comments(), &["comment_date", "comment_date_gmt"]),
                (db.users(), &["user_registered"]),
            ];
            for (table, cols) in known {
                if cols.contains(&column.as_str()) {
                    column = format!("{table}.{column}");
                    break;
                }
            }
        }
        column.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.')).collect()
    }

    /// `WP_Date_Query::get_sql()` (filtered by `get_date_sql`).
    pub fn get_sql(&self, ctx: &Ctx) -> String {
        let mut where_ = self.get_sql_for_query(ctx, &self.queries, 0);
        if !where_.is_empty() {
            where_ = format!(" AND {where_}");
        }
        let qv = json!({"queries": Value::Object(self.queries.clone()), "relation": self.relation, "column": self.column, "compare": self.compare});
        vs(&apply_filters(ctx, "get_date_sql", json!(where_), &[qv]))
    }

    fn get_sql_for_query(&self, ctx: &Ctx, query: &Map<String, Value>, depth: usize) -> String {
        let indent = "  ".repeat(depth);
        let mut relation = String::new();
        let mut wheres: Vec<String> = Vec::new();
        for (key, clause) in query {
            if key == "relation" {
                relation = vs(clause);
            } else if is_arr(clause) {
                let c = to_map(clause);
                if Self::is_first_order_clause(&c) {
                    let parts = self.get_sql_for_clause(ctx, &c);
                    match parts.len() {
                        0 => wheres.push(String::new()),
                        1 => wheres.push(parts[0].clone()),
                        _ => wheres.push(format!("( {} )", parts.join(" AND "))),
                    }
                } else {
                    wheres.push(self.get_sql_for_query(ctx, &c, depth + 1));
                }
            }
        }
        wheres.retain(|w| !w.is_empty() && w != "0");
        if relation.is_empty() {
            relation = "AND".into();
        }
        if wheres.is_empty() {
            return String::new();
        }
        let sep = format!(" \n  {indent}{relation} \n  {indent}");
        format!("( \n  {indent}{}\n{indent})", wheres.join(&sep))
    }

    /// `WP_Date_Query::get_sql_for_clause()` → where parts.
    fn get_sql_for_clause(&self, ctx: &Ctx, query: &Map<String, Value>) -> Vec<String> {
        let column = match query.get("column").filter(|c| rf_core::php::truthy(c)) {
            Some(c) => esc_sql(&vs(c)),
            None => self.column.clone(),
        };
        let column = self.validate_column(ctx, &column);
        let compare = self.get_compare(query);
        let inclusive = query.get("inclusive").is_some_and(rf_core::php::truthy);
        let (lt, gt) = if inclusive { ("<=", ">=") } else { ("<", ">") };
        let mut parts = Vec::new();
        if let Some(a) = query.get("after").filter(|v| rf_core::php::truthy(v)) {
            parts.push(format!("{column} {gt} {}", super::util::q(&build_mysql_datetime(ctx, a, !inclusive))));
        }
        if let Some(b) = query.get("before").filter(|v| rf_core::php::truthy(v)) {
            parts.push(format!("{column} {lt} {}", super::util::q(&build_mysql_datetime(ctx, b, inclusive))));
        }
        let units: [(&str, &[&str]); 7] = [
            ("YEAR", &["year"]),
            ("MONTH", &["month", "monthnum"]),
            ("_wp_mysql_week", &["week", "w"]),
            ("DAYOFYEAR", &["dayofyear"]),
            ("DAYOFMONTH", &["day"]),
            ("DAYOFWEEK", &["dayofweek"]),
            ("WEEKDAY", &["dayofweek_iso"]),
        ];
        for (sql_part, qparts) in units {
            for qp in qparts {
                if !isset(query, qp) {
                    continue;
                }
                if let Some(value) = build_value(&compare, &query[*qp]) {
                    if value == "0" {
                        continue;
                    }
                    match sql_part {
                        "_wp_mysql_week" => parts.push(format!("{} {compare} {value}", wp_mysql_week(ctx, &column))),
                        "WEEKDAY" => parts.push(format!("{sql_part}( {column} ) + 1 {compare} {value}")),
                        _ => parts.push(format!("{sql_part}( {column} ) {compare} {value}")),
                    }
                    break;
                }
            }
        }
        if isset(query, "hour") || isset(query, "minute") || isset(query, "second") {
            let g = |k: &str| query.get(k).filter(|v| !v.is_null()).cloned();
            if let Some(t) = build_time_query(&column, &compare, g("hour"), g("minute"), g("second"))
                && !t.is_empty() {
                    parts.push(t);
                }
        }
        parts
    }
}

/// `WP_Date_Query::build_value()`; `None` for PHP `false`.
pub fn build_value(compare: &str, value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    match compare {
        "IN" | "NOT IN" => {
            let vals: Vec<String> = super::util::as_list(value)
                .iter()
                .filter(|v| val_numeric(v))
                .map(|v| value_intval(v).to_string())
                .collect();
            if vals.is_empty() { None } else { Some(format!("({})", vals.join(","))) }
        }
        "BETWEEN" | "NOT BETWEEN" => {
            let list = super::util::as_list(value);
            let vals = if !is_arr(value) || list.len() != 2 { vec![value.clone(), value.clone()] } else { list };
            if !vals.iter().all(val_numeric) {
                return None;
            }
            Some(format!("{} AND {}", value_intval(&vals[0]), value_intval(&vals[1])))
        }
        _ => {
            if !val_numeric(value) {
                return None;
            }
            Some(value_intval(value).to_string())
        }
    }
}

/// `_wp_mysql_week( $column )`.
pub fn wp_mysql_week(ctx: &Ctx, column: &str) -> String {
    let sow = rf_core::options::get_option_i64(ctx, "start_of_week");
    match sow {
        1 => format!("WEEK( {column}, 1 )"),
        2..=6 => format!("WEEK( DATE_SUB( {column}, INTERVAL {sow} DAY ), 0 )"),
        _ => format!("WEEK( {column}, 0 )"),
    }
}

fn days_in_month(year: i64, month: i64) -> i64 {
    // mktime() normalizes overflowing months.
    let total = year * 12 + (month - 1);
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    let first = NaiveDate::from_ymd_opt(y as i32, m as u32, 1);
    let next = if m == 12 { NaiveDate::from_ymd_opt(y as i32 + 1, 1, 1) } else { NaiveDate::from_ymd_opt(y as i32, m as u32 + 1, 1) };
    match (first, next) {
        (Some(a), Some(b)) => (b - a).num_days(),
        _ => 31,
    }
}

fn now_local(ctx: &Ctx) -> NaiveDateTime {
    let now = chrono::DateTime::from_timestamp(ctx.time(), 0).unwrap_or_default();
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => now.with_timezone(&tz).naive_local(),
        SiteTz::Offset(s) => now.naive_utc() + chrono::Duration::seconds(s as i64),
    }
}

fn local_offset_secs(ctx: &Ctx, utc: NaiveDateTime) -> i64 {
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => {
            use chrono::Offset;
            tz.offset_from_utc_datetime(&utc).fix().local_minus_utc() as i64
        }
        SiteTz::Offset(s) => s as i64,
    }
}

/// `date_create( $s, wp_timezone() )` as a site-local date-time: through the installed
/// [`super::date_create::DateCreateBridge`], else [`super::date_create::date_create_at`].
fn date_create_local(ctx: &Ctx, s: &str) -> Option<NaiveDateTime> {
    if let Some(f) = ctx.reg::<super::date_create::DateCreateBridge>().and_then(|b| b.date_create) {
        return f(ctx, s);
    }
    super::date_create::date_create_at(s, now_local(ctx), &|utc| local_offset_secs(ctx, utc))
}

/// `WP_Date_Query::build_mysql_datetime( $datetime, $default_to_max )`.
pub fn build_mysql_datetime(ctx: &Ctx, datetime: &Value, default_to_max: bool) -> String {
    let mut parts: Map<String, Value> = Map::new();
    if !is_arr(datetime) {
        let s = vs(datetime);
        static Y: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4})$").unwrap());
        static YM: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4})-(\d{2})$").unwrap());
        static YMD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})$").unwrap());
        static YMDHM: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2})$").unwrap());
        let num = |c: &regex::Captures, i: usize| json!(c[i].parse::<i64>().unwrap_or(0));
        if let Some(c) = Y.captures(&s) {
            parts.insert("year".into(), num(&c, 1));
        } else if let Some(c) = YM.captures(&s) {
            parts.insert("year".into(), num(&c, 1));
            parts.insert("month".into(), num(&c, 2));
        } else if let Some(c) = YMD.captures(&s) {
            parts.insert("year".into(), num(&c, 1));
            parts.insert("month".into(), num(&c, 2));
            parts.insert("day".into(), num(&c, 3));
        } else if let Some(c) = YMDHM.captures(&s) {
            for (i, k) in ["year", "month", "day", "hour", "minute"].iter().enumerate() {
                parts.insert(k.to_string(), num(&c, i + 1));
            }
        } else {
            return match date_create_local(ctx, &s) {
                Some(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
                None => "1970-01-01 00:00:00".into(),
            };
        }
    } else {
        parts = to_map(datetime).into_iter().map(|(k, v)| (k, json!(absint(&v)))).collect();
    }
    let get = |m: &Map<String, Value>, k: &str| m.get(k).filter(|v| !v.is_null()).map(value_intval);
    let year = get(&parts, "year").unwrap_or_else(|| now_local(ctx).year() as i64);
    let month = get(&parts, "month").unwrap_or(if default_to_max { 12 } else { 1 });
    let day = get(&parts, "day").unwrap_or_else(|| if default_to_max { days_in_month(year, month) } else { 1 });
    let hour = get(&parts, "hour").unwrap_or(if default_to_max { 23 } else { 0 });
    let minute = get(&parts, "minute").unwrap_or(if default_to_max { 59 } else { 0 });
    let second = get(&parts, "second").unwrap_or(if default_to_max { 59 } else { 0 });
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

/// `WP_Date_Query::build_time_query()`; `None` for PHP `false`.
pub fn build_time_query(column: &str, compare: &str, hour: Option<Value>, minute: Option<Value>, second: Option<Value>) -> Option<String> {
    if hour.is_none() && minute.is_none() && second.is_none() {
        return None;
    }
    if ["IN", "NOT IN", "BETWEEN", "NOT BETWEEN"].contains(&compare) {
        let mut ret = Vec::new();
        for (f, v) in [("HOUR", &hour), ("MINUTE", &minute), ("SECOND", &second)] {
            if let Some(val) = v.as_ref().and_then(|v| build_value(compare, v)) {
                ret.push(format!("{f}( {column} ) {compare} {val}"));
            }
        }
        return Some(ret.join(" AND "));
    }
    match (&hour, &minute, &second) {
        (Some(h), None, None) => {
            if let Some(v) = build_value(compare, h) {
                return Some(format!("HOUR( {column} ) {compare} {v}"));
            }
        }
        (None, Some(m), None) => {
            if let Some(v) = build_value(compare, m) {
                return Some(format!("MINUTE( {column} ) {compare} {v}"));
            }
        }
        (None, None, Some(s)) => {
            if let Some(v) = build_value(compare, s) {
                return Some(format!("SECOND( {column} ) {compare} {v}"));
            }
        }
        _ => {}
    }
    let minute = minute?;
    let (mut format, mut time) = match &hour {
        Some(h) => ("%H.".to_string(), format!("{:02}.", value_intval(h))),
        None => ("0.".to_string(), "0.".to_string()),
    };
    format.push_str("%i");
    time.push_str(&format!("{:02}", value_intval(&minute)));
    if let Some(s) = &second {
        format.push_str("%s");
        time.push_str(&format!("{:02}", value_intval(s)));
    }
    let f: f64 = time.parse().unwrap_or(0.0);
    Some(format!("DATE_FORMAT( {column}, {} ) {compare} {f:.6}", super::util::q(&format)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(build_value("IN", &json!([1, "2", "x"])), Some("(1,2)".into()));
        assert_eq!(build_value("BETWEEN", &json!(3)), Some("3 AND 3".into()));
        assert_eq!(build_value("=", &json!("x")), None);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 13), 31);
        assert_eq!(
            build_time_query("c", "=", Some(json!(10)), Some(json!(5)), None).unwrap(),
            "DATE_FORMAT( c, '%H.%i' ) = 10.050000"
        );
    }
}
