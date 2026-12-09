//! `build_query_vars_from_query_block()` and `get_query_pagination_arrow()`
//! (wp-includes/blocks.php): the Query Loop block context → `WP_Query` arguments.

use crate::util::{bctx, nonempty};
use rf_blocks::Block;
use rf_core::hooks::apply_filters;
use rf_core::php::{absint, is_numeric, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};

/// `array_filter( array_map( 'intval', $v ) )` (as a list).
fn intval_filter(v: &Value) -> Vec<Value> {
    values(v).into_iter().map(value_intval).filter(|i| *i != 0).map(|i| json!(i)).collect()
}

/// The values of a PHP array (list or map); scalars become a one-element list like `(array)`.
fn values(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

fn is_array(v: &Value) -> bool {
    v.is_array() || v.is_object()
}

/// Keys of a PHP array value.
fn keys(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        Value::Object(o) => o.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Entries of a PHP array value (key, value).
fn entries(v: &Value) -> Vec<(String, &Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x)).collect(),
        Value::Object(o) => o.iter().map(|(k, x)| (k.clone(), x)).collect(),
        _ => Vec::new(),
    }
}

/// `is_taxonomy_viewable( $taxonomy )`.
fn taxonomy_viewable(ctx: &Ctx, taxonomy: &str) -> bool {
    rf_models::taxonomies::is_taxonomy_viewable(ctx, taxonomy)
}

/// `build_query_vars_from_query_block( $block, $page )`.
pub fn build_query_vars_from_query_block(ctx: &Ctx, block: &Block, page: i64) -> Value {
    let mut query = Map::new();
    query.insert("post_type".into(), json!("post"));
    query.insert("order".into(), json!("DESC"));
    query.insert("orderby".into(), json!("date"));
    query.insert("post__not_in".into(), json!([]));
    query.insert("tax_query".into(), json!([]));

    if let Some(q) = bctx(block, &["query"]) {
        let qget = |k: &str| q.get(k).filter(|v| !v.is_null());
        if nonempty(qget("postType")) {
            let post_type_param = qget("postType").cloned().unwrap_or(Value::Null);
            if let Value::String(pt) = &post_type_param
                && rf_models::post_types::is_post_type_viewable(ctx, pt)
            {
                query.insert("post_type".into(), post_type_param.clone());
            } else if matches!(post_type_param, Value::Number(_) | Value::Bool(_))
                && rf_models::post_types::is_post_type_viewable(ctx, &to_php_string(&post_type_param))
            {
                query.insert("post_type".into(), post_type_param.clone());
            }
        }
        if nonempty(qget("sticky")) {
            let sticky = rf_core::options::get_option(ctx, "sticky_posts");
            let sticky_mode = qget("sticky").map(to_php_string).unwrap_or_default();
            let sticky_is_string = qget("sticky").is_some_and(Value::is_string);
            if sticky_is_string && sticky_mode == "only" {
                let v = if truthy(&sticky) { php_list(&sticky) } else { json!([0]) };
                query.insert("post__in".into(), v);
                query.insert("ignore_sticky_posts".into(), json!(1));
            } else if sticky_is_string && sticky_mode == "exclude" {
                let mut not_in = values(&query["post__not_in"]).into_iter().cloned().collect::<Vec<_>>();
                not_in.extend(values(&sticky).into_iter().cloned());
                query.insert("post__not_in".into(), Value::Array(not_in));
            } else if sticky_is_string && sticky_mode == "ignore" {
                query.insert("ignore_sticky_posts".into(), json!(1));
            }
        }
        if nonempty(qget("exclude")) {
            let excluded = intval_filter(qget("exclude").unwrap_or(&Value::Null));
            let mut not_in = values(&query["post__not_in"]).into_iter().cloned().collect::<Vec<_>>();
            not_in.extend(excluded);
            query.insert("post__not_in".into(), Value::Array(not_in));
        }
        if nonempty(qget("excludeCurrent"))
            && let Some(current) = rf_query::post_template::get_the_id(ctx)
            && current != 0
            && let Some(Value::Array(a)) = query.get_mut("post__not_in")
        {
            a.push(json!(current));
        }
        if let Some(pp) = qget("perPage").filter(|v| is_numeric_value(v)) {
            let per_page = absint(pp) as i64;
            let mut offset = 0i64;
            if let Some(o) = qget("offset").filter(|v| is_numeric_value(v)) {
                offset = absint(o) as i64;
            }
            query.insert("offset".into(), json!(per_page * (page - 1) + offset));
            query.insert("posts_per_page".into(), json!(per_page));
        }
        // Migrate `categoryIds` and `tagIds` to `tax_query` for backwards compatibility.
        if nonempty(qget("categoryIds")) || nonempty(qget("tagIds")) {
            let mut back_compat = Vec::new();
            if nonempty(qget("categoryIds")) {
                back_compat.push(json!({
                    "taxonomy": "category",
                    "terms": intval_filter(qget("categoryIds").unwrap_or(&Value::Null)),
                    "include_children": false,
                }));
            }
            if nonempty(qget("tagIds")) {
                back_compat.push(json!({
                    "taxonomy": "post_tag",
                    "terms": intval_filter(qget("tagIds").unwrap_or(&Value::Null)),
                    "include_children": false,
                }));
            }
            let mut tq = values(&query["tax_query"]).into_iter().cloned().collect::<Vec<_>>();
            tq.extend(back_compat);
            query.insert("tax_query".into(), Value::Array(tq));
        }

        if let Some(tax_query_input) = qget("taxQuery").filter(|v| truthy(v) && is_array(v)) {
            let mut tax_query: Vec<Value> = Vec::new();
            let other_keys = keys(tax_query_input).iter().any(|k| k != "include" && k != "exclude");
            if other_keys {
                for (taxonomy, terms) in entries(tax_query_input) {
                    if taxonomy_viewable(ctx, &taxonomy) && truthy(terms) {
                        tax_query.push(json!({
                            "taxonomy": taxonomy,
                            "terms": intval_filter(terms),
                            "include_children": false,
                        }));
                    }
                }
            } else {
                let build_conditions = |terms: Option<&Value>, operator: &str| -> Vec<Value> {
                    let mut conditions = Vec::new();
                    let Some(terms) = terms.filter(|t| is_array(t)) else { return conditions };
                    for (taxonomy, tax_terms) in entries(terms) {
                        if truthy(tax_terms) && taxonomy_viewable(ctx, &taxonomy) {
                            conditions.push(json!({
                                "taxonomy": taxonomy,
                                "terms": intval_filter(tax_terms),
                                "operator": operator,
                                "include_children": false,
                            }));
                        }
                    }
                    conditions
                };
                tax_query.extend(build_conditions(tax_query_input.get("include"), "IN"));
                tax_query.extend(build_conditions(tax_query_input.get("exclude"), "NOT IN"));
            }
            if !tax_query.is_empty() {
                let mut tq = values(&query["tax_query"]).into_iter().cloned().collect::<Vec<_>>();
                tq.extend(tax_query);
                query.insert("tax_query".into(), Value::Array(tq));
            }
        }

        if let Some(formats) = qget("format").filter(|v| truthy(v) && is_array(v)) {
            let mut valid: Vec<String> = vec!["standard".into()];
            valid.extend(rf_models::posts::formats::get_post_format_slugs().into_iter().map(String::from));
            // array_intersect() keeps the first array's order (and duplicates).
            let mut formats: Vec<String> =
                values(formats).into_iter().map(to_php_string).filter(|f| valid.iter().any(|v| v == f)).collect();
            let mut formats_query = Map::new();
            formats_query.insert("relation".into(), json!("OR"));
            let mut n = 0usize;
            if formats.iter().any(|f| f == "standard") {
                formats_query.insert(n.to_string(), json!({"taxonomy": "post_format", "field": "slug", "operator": "NOT EXISTS"}));
                n += 1;
                if let Some(pos) = formats.iter().position(|f| f == "standard") {
                    formats.remove(pos);
                }
            }
            if !formats.is_empty() {
                let terms: Vec<Value> = formats.iter().map(|f| json!(format!("post-format-{f}"))).collect();
                formats_query.insert(n.to_string(), json!({"taxonomy": "post_format", "field": "slug", "terms": terms, "operator": "IN"}));
            }
            if formats_query.len() > 1 {
                if !truthy(&query["tax_query"]) {
                    query.insert("tax_query".into(), Value::Object(formats_query));
                } else {
                    let mut nested = Map::new();
                    nested.insert("relation".into(), json!("AND"));
                    nested.insert("0".into(), query["tax_query"].clone());
                    nested.insert("1".into(), Value::Object(formats_query));
                    query.insert("tax_query".into(), Value::Object(nested));
                }
            }
        }

        if let Some(order) = qget("order") {
            let up = to_php_string(order).to_uppercase();
            if up == "ASC" || up == "DESC" {
                query.insert("order".into(), json!(up));
            }
        }
        if let Some(ob) = qget("orderBy") {
            query.insert("orderby".into(), ob.clone());
        }
        if let Some(author) = qget("author") {
            match author {
                Value::Array(_) | Value::Object(_) => {
                    query.insert("author__in".into(), Value::Array(intval_filter(author)));
                }
                Value::String(s) => {
                    let parts: Vec<Value> = s.split(',').map(|p| json!(p)).collect();
                    query.insert("author__in".into(), Value::Array(intval_filter(&Value::Array(parts))));
                }
                Value::Number(n) if n.is_i64() && n.as_i64().unwrap_or(0) > 0 => {
                    query.insert("author".into(), author.clone());
                }
                _ => {}
            }
        }
        if nonempty(qget("search")) {
            query.insert("s".into(), qget("search").cloned().unwrap_or(Value::Null));
        }
        if nonempty(qget("parents"))
            && rf_models::post_types::is_post_type_hierarchical(ctx, &to_php_string(&query["post_type"]))
        {
            let mut seen: Vec<i64> = Vec::new();
            for v in values(qget("parents").unwrap_or(&Value::Null)) {
                let i = value_intval(v);
                if !seen.contains(&i) {
                    seen.push(i);
                }
            }
            query.insert("post_parent__in".into(), json!(seen));
        }
    }

    apply_filters(ctx, "query_loop_block_query_vars", Value::Object(query), &[block.to_value(), json!(page)])
}

/// `is_numeric()` for a JSON value (numbers, numeric strings).
fn is_numeric_value(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => is_numeric(s),
        _ => false,
    }
}

/// A PHP array value as a JSON list of its values.
fn php_list(v: &Value) -> Value {
    Value::Array(values(v).into_iter().cloned().collect())
}

/// `get_query_pagination_arrow( $block, $is_next )` (`None` = null).
pub fn get_query_pagination_arrow(block: &Block, is_next: bool) -> Option<String> {
    let arrow_attribute = bctx(block, &["paginationArrow"]).filter(|v| truthy(v)).map(to_php_string)?;
    let arrow = match (arrow_attribute.as_str(), is_next) {
        ("arrow", true) => "→",
        ("arrow", false) => "←",
        ("chevron", true) => "»",
        ("chevron", false) => "«",
        _ => return None,
    };
    let pagination_type = if is_next { "next" } else { "previous" };
    let arrow_classes = format!("wp-block-query-pagination-{pagination_type}-arrow is-arrow-{arrow_attribute}");
    Some(format!("<span class='{arrow_classes}' aria-hidden='true'>{arrow}</span>"))
}
