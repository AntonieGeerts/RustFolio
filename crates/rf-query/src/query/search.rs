//! Search and ordering helpers of `WP_Query` (`parse_search*`, `get_search_stopwords`,
//! `parse_orderby`, `parse_order`).

use super::WpQuery;
use crate::util::{arr, empty_key, get, get_s, q, vs};
use rf_core::db::esc_like;
use rf_core::hooks::apply_filters;
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;

/// The matches of `preg_match_all( '/".*?("|$)|((?<=[\t ",+])|^)[^\t ",+]+/', $s )`.
pub fn tokenize_search(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let is_delim = |c: u8| matches!(c, b'\t' | b' ' | b'"' | b',' | b'+');
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            // `".*?("|$)` (`.` excludes "\n"; newlines were stripped before).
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

impl WpQuery {
    /// `WP_Query::get_search_stopwords()`.
    pub fn get_search_stopwords(self: &Rc<Self>, ctx: &Ctx) -> Vec<String> {
        if let Some(s) = &self.data().stopwords {
            return s.clone();
        }
        let words = rf_l10n::_x(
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
        let filtered = apply_filters(ctx, "wp_search_stopwords", Value::Array(stopwords), &[]);
        let list: Vec<String> = arr(&filtered).iter().map(vs).collect();
        self.data_mut().stopwords = Some(list.clone());
        list
    }

    /// `WP_Query::parse_search_terms()`.
    pub fn parse_search_terms(self: &Rc<Self>, ctx: &Ctx, terms: &[String]) -> Vec<String> {
        let stopwords = self.get_search_stopwords(ctx);
        let mut checked = Vec::new();
        for term in terms {
            let quoted = term.len() >= 3 && term.starts_with('"') && term.ends_with('"');
            let t = if quoted {
                term.trim_matches(['"', '\''])
            } else {
                term.trim_matches(['"', '\'', ' '])
            };
            if t.is_empty()
                || t == "0"
                || (t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
            {
                continue;
            }
            if stopwords.iter().any(|s| *s == t.to_lowercase()) {
                continue;
            }
            checked.push(t.to_string());
        }
        checked
    }

    /// `WP_Query::parse_search( &$query_vars )`.
    pub(crate) fn parse_search(self: &Rc<Self>, ctx: &Ctx, qv: &mut Map<String, Value>) -> String {
        let posts = ctx.db().posts();
        let mut s = rf_formatting::phpfn::stripslashes(&get_s(qv, "s"));
        let get_s_empty = ctx.req.get.get("s").is_none_or(|v| !truthy(v));
        if get_s_empty && self.is_main_query(ctx) {
            s = rf_core::util::urldecode(&s);
        }
        let s = s.replace(['\r', '\n'], "");
        qv.insert("s".into(), json!(s));
        qv.insert("search_terms_count".into(), json!(1));
        let search_terms: Vec<String> = if !empty_key(qv, "sentence") {
            vec![s.clone()]
        } else {
            let matches = tokenize_search(&s);
            if !matches.is_empty() {
                qv.insert("search_terms_count".into(), json!(matches.len()));
                let terms = self.parse_search_terms(ctx, &matches);
                if terms.is_empty() || terms.len() > 9 {
                    vec![s.clone()]
                } else {
                    terms
                }
            } else {
                vec![s.clone()]
            }
        };
        qv.insert("search_terms".into(), json!(search_terms));

        let n = if empty_key(qv, "exact") { "%" } else { "" };
        let mut searchand = "";
        let mut orderby_title: Vec<Value> = Vec::new();
        let default_cols = ["post_title", "post_excerpt", "post_content"];
        let sc = get(qv, "search_columns");
        let mut cols: Vec<Value> = if truthy(&sc) {
            if crate::util::is_array(&sc) {
                arr(&sc)
            } else {
                vec![sc]
            }
        } else {
            default_cols.iter().map(|c| json!(c)).collect()
        };
        if rf_core::hooks::has_filter(ctx, "post_search_columns") {
            let snap = self.to_value();
            let r = self.with_hook(ctx, || {
                apply_filters(
                    ctx,
                    "post_search_columns",
                    Value::Array(cols.clone()),
                    &[json!(s), snap],
                )
            });
            cols = arr(&r);
        }
        let mut cols: Vec<String> = cols
            .iter()
            .map(vs)
            .filter(|c| default_cols.contains(&c.as_str()))
            .collect();
        if cols.is_empty() {
            cols = default_cols.iter().map(|c| c.to_string()).collect();
        }
        let prefix = vs(&apply_filters(
            ctx,
            "wp_query_search_exclusion_prefix",
            json!("-"),
            &[],
        ));
        let allow_filename = self.data().allow_query_attachment_by_filename;
        let mut search = String::new();
        for term in &search_terms {
            let exclude = !prefix.is_empty() && truthy(&json!(prefix)) && term.starts_with(&prefix);
            let (like_op, andor_op, term) = if exclude {
                ("NOT LIKE", "AND", crate::util::substr(term, 1, None))
            } else {
                ("LIKE", "OR", term.clone())
            };
            if !n.is_empty() && !exclude {
                let like = format!("%{}%", esc_like(&term));
                orderby_title.push(json!(format!("{posts}.post_title LIKE {}", q(&like))));
            }
            let like = format!("{n}{}{n}", esc_like(&term));
            let mut parts: Vec<String> = cols
                .iter()
                .map(|c| format!("({posts}.{c} {like_op} {})", q(&like)))
                .collect();
            if allow_filename {
                parts.push(format!("(sq1.meta_value {like_op} {})", q(&like)));
            }
            search.push_str(&format!(
                "{searchand}({})",
                parts.join(&format!(" {andor_op} "))
            ));
            searchand = " AND ";
        }
        qv.insert("search_orderby_title".into(), Value::Array(orderby_title));
        if !search.is_empty() {
            search = format!(" AND ({search}) ");
            if !rf_models::users::is_user_logged_in(ctx) {
                search.push_str(&format!(" AND ({posts}.post_password = '') "));
            }
        }
        search
    }

    /// `WP_Query::parse_search_order( &$query_vars )`.
    pub(crate) fn parse_search_order(&self, ctx: &Ctx, qv: &Map<String, Value>) -> String {
        let posts = ctx.db().posts();
        let titles: Vec<String> = arr(&get(qv, "search_orderby_title"))
            .iter()
            .map(vs)
            .collect();
        if rf_core::php::value_intval(&get(qv, "search_terms_count")) > 1 {
            let num_terms = titles.len();
            let s = get_s(qv, "s");
            static NEG: once_cell::sync::Lazy<regex::Regex> =
                once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?:\s|^)-").expect("valid regex"));
            let neg = NEG.is_match(&s);
            let like = if neg {
                String::new()
            } else {
                format!("%{}%", esc_like(&s))
            };
            let mut ob = String::new();
            if !like.is_empty() {
                ob.push_str(&format!(
                    "WHEN {posts}.post_title LIKE {} THEN 1 ",
                    q(&like)
                ));
            }
            if num_terms < 7 {
                ob.push_str(&format!("WHEN {} THEN 2 ", titles.join(" AND ")));
                if num_terms > 1 {
                    ob.push_str(&format!("WHEN {} THEN 3 ", titles.join(" OR ")));
                }
            }
            if !like.is_empty() {
                ob.push_str(&format!(
                    "WHEN {posts}.post_excerpt LIKE {} THEN 4 ",
                    q(&like)
                ));
                ob.push_str(&format!(
                    "WHEN {posts}.post_content LIKE {} THEN 5 ",
                    q(&like)
                ));
            }
            if !ob.is_empty() {
                ob = format!("(CASE {ob}ELSE 6 END)");
            }
            ob
        } else {
            format!("{} DESC", titles.first().cloned().unwrap_or_default())
        }
    }

    /// `WP_Query::parse_orderby( $orderby )` (`None` = PHP `false`).
    pub(crate) fn parse_orderby(&self, ctx: &Ctx, orderby: &str) -> Option<String> {
        let posts = ctx.db().posts();
        let mut allowed: Vec<String> = [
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
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let meta_clauses: Map<String, Value> = self
            .data()
            .meta_query
            .as_ref()
            .map(|m| m.get_clauses().clone())
            .unwrap_or_default();
        let mut primary_meta_key = String::new();
        let mut primary: Map<String, Value> = Map::new();
        if !meta_clauses.is_empty() {
            if let Some(Value::Object(first)) = meta_clauses.values().next() {
                primary = first.clone();
            }
            if !empty_key(&primary, "key") {
                primary_meta_key = get_s(&primary, "key");
                allowed.push(primary_meta_key.clone());
            }
            allowed.push("meta_value".into());
            allowed.push("meta_value_num".into());
            allowed.extend(meta_clauses.keys().cloned());
        }
        let mut orderby = orderby.to_string();
        let mut rand_with_seed = false;
        static RAND_SEED: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
            regex::RegexBuilder::new(r"RAND\(([0-9]+)\)")
                .case_insensitive(true)
                .build()
                .expect("valid regex")
        });
        if let Some(c) = RAND_SEED.captures(&orderby) {
            orderby = format!("RAND({})", rf_core::php::intval(&c[1]));
            allowed.push(orderby.clone());
            rand_with_seed = true;
        }
        if !allowed.contains(&orderby) {
            return None;
        }
        let qv = self.query_vars();
        let clause = match orderby.as_str() {
            "post_name" | "post_author" | "post_date" | "post_title" | "post_modified"
            | "post_parent" | "post_type" | "ID" | "menu_order" | "comment_count" => {
                format!("{posts}.{orderby}")
            }
            "rand" => "RAND()".into(),
            o if (!primary_meta_key.is_empty() && o == primary_meta_key) || o == "meta_value" => {
                if !empty_key(&primary, "type") {
                    format!(
                        "CAST({}.meta_value AS {})",
                        get_s(&primary, "alias"),
                        get_s(&primary, "cast")
                    )
                } else {
                    format!("{}.meta_value", get_s(&primary, "alias"))
                }
            }
            "meta_value_num" => format!("{}.meta_value+0", get_s(&primary, "alias")),
            "post__in" => {
                if !empty_key(&qv, "post__in") {
                    let ids: Vec<String> = arr(&get(&qv, "post__in"))
                        .iter()
                        .map(|v| rf_core::php::absint(v).to_string())
                        .collect();
                    format!("FIELD({posts}.ID,{})", ids.join(","))
                } else {
                    String::new()
                }
            }
            "post_parent__in" => {
                if !empty_key(&qv, "post_parent__in") {
                    let ids: Vec<String> = arr(&get(&qv, "post_parent__in"))
                        .iter()
                        .map(|v| rf_core::php::absint(v).to_string())
                        .collect();
                    format!("FIELD( {posts}.post_parent,{} )", ids.join(", "))
                } else {
                    String::new()
                }
            }
            "post_name__in" => {
                if !empty_key(&qv, "post_name__in") {
                    let names: Vec<String> = arr(&get(&qv, "post_name__in"))
                        .iter()
                        .map(|v| rf_formatting::sanitize::sanitize_title_for_query(ctx, &vs(v)))
                        .collect();
                    format!("FIELD( {posts}.post_name,'{}' )", names.join("','"))
                } else {
                    String::new()
                }
            }
            o => {
                if let Some(Value::Object(mc)) = meta_clauses.get(o) {
                    format!(
                        "CAST({}.meta_value AS {})",
                        get_s(mc, "alias"),
                        get_s(mc, "cast")
                    )
                } else if rand_with_seed {
                    o.to_string()
                } else {
                    format!(
                        "{posts}.post_{}",
                        rf_formatting::sanitize::sanitize_key(ctx, o)
                    )
                }
            }
        };
        Some(clause)
    }

    /// `WP_Query::parse_order( $order )`.
    pub(crate) fn parse_order(order: &Value) -> &'static str {
        match order {
            Value::String(s) if truthy(order) && s.to_uppercase() == "ASC" => "ASC",
            _ => "DESC",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tokenize_search;

    #[test]
    fn tokenizer_matches_php() {
        assert_eq!(tokenize_search("hello world"), vec!["hello", "world"]);
        assert_eq!(
            tokenize_search("\"exact phrase\" more"),
            vec!["\"exact phrase\"", "more"]
        );
        assert_eq!(tokenize_search("a,b+c"), vec!["a", "b", "c"]);
        assert_eq!(tokenize_search("\"open"), vec!["\"open"]);
        assert_eq!(tokenize_search("-neg term"), vec!["-neg", "term"]);
    }
}
