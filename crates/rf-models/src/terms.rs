//! Terms API (wp-includes/taxonomy.php term half, category.php, the term parts of
//! category-template.php and post.php). OWNER: people agent.
//!
//! Functions returning a `WP_Error` in PHP return `RfResult<Result<T, WpError>>`
//! (the outer error is a database failure).

pub mod query;

use crate::types::{Post, Term};
use crate::users::util::{as_list, esc_attr, esc_html, esc_js, q, sanitize_title, vs, wp_cache_set_last_changed};
use indexmap::IndexMap;
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{delete_option, get_option, update_option};
use rf_core::php::{is_numeric, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, RfResult, Value, WpError, json};
use serde_json::Map;

pub use query::{TermQuery, TermsResult, get_terms, get_terms_list};

const INT_FIELDS: [&str; 6] = ["parent", "term_id", "count", "term_group", "term_taxonomy_id", "object_id"];

// ---------------------------------------------------------------------------------------
// WP_Term <-> Value
// ---------------------------------------------------------------------------------------

/// The `WP_Term` object as JSON (PHP property order; `object_id` appended when set).
pub fn term_to_value(t: &Term) -> Value {
    let mut m = Map::new();
    m.insert("term_id".into(), json!(t.term_id));
    m.insert("name".into(), json!(t.name));
    m.insert("slug".into(), json!(t.slug));
    m.insert("term_group".into(), json!(t.term_group));
    m.insert("term_taxonomy_id".into(), json!(t.term_taxonomy_id));
    m.insert("taxonomy".into(), json!(t.taxonomy));
    m.insert("description".into(), json!(t.description));
    m.insert("parent".into(), json!(t.parent));
    m.insert("count".into(), json!(t.count));
    m.insert("filter".into(), json!(t.filter));
    if let Some(o) = t.object_id {
        m.insert("object_id".into(), json!(o));
    }
    Value::Object(m)
}

/// Build a [`Term`] from a term object / array value.
pub fn term_from_value(v: &Value) -> Option<Term> {
    let m = v.as_object()?;
    m.get("term_id")?;
    let s = |k: &str| m.get(k).map(vs).unwrap_or_default();
    let u = |k: &str| m.get(k).map(|v| value_intval(v).max(0) as u64).unwrap_or(0);
    Some(Term {
        term_id: u("term_id"),
        name: s("name"),
        slug: s("slug"),
        term_group: m.get("term_group").map(value_intval).unwrap_or(0),
        term_taxonomy_id: u("term_taxonomy_id"),
        taxonomy: s("taxonomy"),
        description: s("description"),
        parent: u("parent"),
        count: m.get("count").map(value_intval).unwrap_or(0),
        filter: m.get("filter").map(vs).unwrap_or_else(|| "raw".into()),
        object_id: m.get("object_id").filter(|v| !v.is_null()).map(|v| value_intval(v) as u64),
    })
}

/// `_make_cat_compat()`: the category object with its legacy properties.
pub fn category_to_value(t: &Term) -> Value {
    let mut v = term_to_value(t);
    let m = v.as_object_mut().unwrap();
    m.insert("cat_ID".into(), json!(t.term_id));
    m.insert("category_count".into(), json!(t.count));
    m.insert("category_description".into(), json!(t.description));
    m.insert("cat_name".into(), json!(t.name));
    m.insert("category_nicename".into(), json!(t.slug));
    m.insert("category_parent".into(), json!(t.parent));
    v
}

// ---------------------------------------------------------------------------------------
// Sanitizing
// ---------------------------------------------------------------------------------------

/// `sanitize_term_field( $field, $value, $term_id, $taxonomy, $context )`.
pub fn sanitize_term_field(ctx: &Ctx, field: &str, value: Value, term_id: u64, taxonomy: &str, context: &str) -> Value {
    let is_int = INT_FIELDS.contains(&field);
    let mut value = value;
    if is_int {
        value = json!(value_intval(&value).max(0));
    }
    let context = context.to_lowercase();
    if context == "raw" {
        return value;
    }
    match context.as_str() {
        "edit" => {
            value = apply_filters(ctx, &format!("edit_term_{field}"), value, &[json!(term_id), json!(taxonomy)]);
            value = apply_filters(ctx, &format!("edit_{taxonomy}_{field}"), value, &[json!(term_id)]);
            let s = rf_core::php::to_php_string(&value);
            value = json!(if field == "description" { esc_html(ctx, &s) } else { esc_attr(ctx, &s) });
        }
        "db" => {
            value = apply_filters(ctx, &format!("pre_term_{field}"), value, &[json!(taxonomy)]);
            value = apply_filters(ctx, &format!("pre_{taxonomy}_{field}"), value, &[]);
            if field == "slug" {
                value = apply_filters(ctx, "pre_category_nicename", value, &[]);
            }
        }
        "rss" => {
            value = apply_filters(ctx, &format!("term_{field}_rss"), value, &[json!(taxonomy)]);
            value = apply_filters(ctx, &format!("{taxonomy}_{field}_rss"), value, &[]);
        }
        _ => {
            value = apply_filters(ctx, &format!("term_{field}"), value, &[json!(term_id), json!(taxonomy), json!(context)]);
            value = apply_filters(ctx, &format!("{taxonomy}_{field}"), value, &[json!(term_id), json!(context)]);
        }
    }
    if context == "attribute" {
        value = json!(esc_attr(ctx, &rf_core::php::to_php_string(&value)));
    } else if context == "js" {
        value = json!(esc_js(ctx, &rf_core::php::to_php_string(&value)));
    }
    if is_int {
        value = json!(value_intval(&value));
    }
    value
}

/// `sanitize_term( $term, $taxonomy, $context )` for a [`Term`] (in place).
pub fn sanitize_term(ctx: &Ctx, term: &mut Term, taxonomy: &str, context: &str) {
    let id = term.term_id;
    let sv = |ctx: &Ctx, f: &str, v: &str| vs(&sanitize_term_field(ctx, f, json!(v), id, taxonomy, context));
    let iv = |ctx: &Ctx, f: &str, v: i64| value_intval(&sanitize_term_field(ctx, f, json!(v), id, taxonomy, context));
    term.term_id = iv(ctx, "term_id", term.term_id as i64).max(0) as u64;
    term.name = sv(ctx, "name", &term.name);
    term.description = sv(ctx, "description", &term.description);
    term.slug = sv(ctx, "slug", &term.slug);
    term.count = iv(ctx, "count", term.count);
    term.parent = iv(ctx, "parent", term.parent as i64).max(0) as u64;
    term.term_group = iv(ctx, "term_group", term.term_group);
    term.term_taxonomy_id = iv(ctx, "term_taxonomy_id", term.term_taxonomy_id as i64).max(0) as u64;
    if let Some(o) = term.object_id {
        term.object_id = Some(iv(ctx, "object_id", o as i64).max(0) as u64);
    }
    term.filter = context.to_string();
}

/// `sanitize_term( $array, $taxonomy, $context )` for an args array (in place).
pub fn sanitize_term_array(ctx: &Ctx, term: &mut Map<String, Value>, taxonomy: &str, context: &str) {
    let id = term.get("term_id").map(|v| value_intval(v).max(0) as u64).unwrap_or(0);
    for f in ["term_id", "name", "description", "slug", "count", "parent", "term_group", "term_taxonomy_id", "object_id"] {
        if let Some(v) = term.get(f).filter(|v| !v.is_null()).cloned() {
            term.insert(f.into(), sanitize_term_field(ctx, f, v, id, taxonomy, context));
        }
    }
    term.insert("filter".into(), json!(context));
}

// ---------------------------------------------------------------------------------------
// Caches
// ---------------------------------------------------------------------------------------

/// `wp_cache_set_terms_last_changed()`.
pub fn wp_cache_set_terms_last_changed(ctx: &Ctx) {
    wp_cache_set_last_changed(ctx, "terms");
}

/// `update_term_cache( $terms )` (`wp_cache_add` per term, without `object_id`).
pub fn update_term_cache(ctx: &Ctx, terms: &[Term]) {
    let mut c = ctx.cache.borrow_mut();
    for t in terms {
        let mut t = t.clone();
        t.object_id = None;
        c.add(&t.term_id.to_string(), term_to_value(&t), "terms");
    }
}

/// `_prime_term_caches( $term_ids, $update_meta_cache )`.
pub fn _prime_term_caches(ctx: &Ctx, term_ids: &[u64], update_meta_cache: bool) -> RfResult<()> {
    let non_cached: Vec<u64> = {
        let c = ctx.cache.borrow();
        let mut v: Vec<u64> = Vec::new();
        for id in term_ids {
            if !c.contains(&id.to_string(), "terms") && !v.contains(id) {
                v.push(*id);
            }
        }
        v
    };
    if !non_cached.is_empty() {
        let db = ctx.db();
        let ids: Vec<String> = non_cached.iter().map(u64::to_string).collect();
        let sql = format!(
            "SELECT t.*, tt.* FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE t.term_id IN ({})",
            db.terms(),
            db.term_taxonomy(),
            ids.join(",")
        );
        let rows = db.get_results(&sql, ())?;
        let terms: Vec<Term> = rows.iter().map(Term::from_row).collect();
        update_term_cache(ctx, &terms);
    }
    if update_meta_cache {
        wp_lazyload_term_meta(ctx, term_ids);
    }
    Ok(())
}

/// `wp_lazyload_term_meta( $term_ids )`: queue the terms' meta for lazy loading.
pub fn wp_lazyload_term_meta(ctx: &Ctx, term_ids: &[u64]) {
    if term_ids.is_empty() {
        return;
    }
    crate::meta::wp_metadata_lazyloader_queue_objects(ctx, "term", term_ids);
}

/// `clean_taxonomy_cache( $taxonomy )`.
pub fn clean_taxonomy_cache(ctx: &Ctx, taxonomy: &str) -> RfResult<()> {
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete("all_ids", taxonomy);
        c.delete("get", taxonomy);
    }
    wp_cache_set_terms_last_changed(ctx);
    if crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        delete_option(ctx, &format!("{taxonomy}_children"))?;
        _get_term_hierarchy(ctx, taxonomy)?;
    }
    do_action(ctx, "clean_taxonomy_cache", &[json!(taxonomy)]);
    Ok(())
}

/// `clean_term_cache( $ids, $taxonomy, $clean_taxonomy )`. With an empty taxonomy, `ids`
/// are term_taxonomy IDs.
pub fn clean_term_cache(ctx: &Ctx, ids: &[u64], taxonomy: &str, clean_taxonomy: bool) -> RfResult<()> {
    let mut taxonomies: Vec<String> = Vec::new();
    let mut term_ids: Vec<u64> = ids.to_vec();
    if taxonomy.is_empty() {
        term_ids.clear();
        if !ids.is_empty() {
            let db = ctx.db();
            let list: Vec<String> = ids.iter().map(u64::to_string).collect();
            let sql = format!("SELECT term_id, taxonomy FROM {} WHERE term_taxonomy_id IN ({})", db.term_taxonomy(), list.join(", "));
            for r in db.get_results(&sql, ())? {
                taxonomies.push(r.s("taxonomy").to_string());
                term_ids.push(r.u64("term_id"));
            }
        }
        let mut c = ctx.cache.borrow_mut();
        for id in &term_ids {
            c.delete(&id.to_string(), "terms");
        }
        drop(c);
        let mut u: Vec<String> = Vec::new();
        for t in taxonomies {
            if !u.contains(&t) {
                u.push(t);
            }
        }
        taxonomies = u;
    } else {
        let mut c = ctx.cache.borrow_mut();
        for id in ids {
            c.delete(&id.to_string(), "terms");
        }
        taxonomies.push(taxonomy.to_string());
    }
    for tax in &taxonomies {
        if clean_taxonomy {
            clean_taxonomy_cache(ctx, tax)?;
        }
        do_action(ctx, "clean_term_cache", &[json!(term_ids), json!(tax), json!(clean_taxonomy)]);
    }
    wp_cache_set_terms_last_changed(ctx);
    Ok(())
}

/// `clean_object_term_cache( $object_ids, $object_type )`.
pub fn clean_object_term_cache(ctx: &Ctx, object_ids: &[u64], object_type: &str) {
    for tax in crate::taxonomies::get_object_taxonomies(ctx, &[object_type]) {
        let mut c = ctx.cache.borrow_mut();
        for id in object_ids {
            c.delete(&id.to_string(), &format!("{tax}_relationships"));
        }
    }
    wp_cache_set_terms_last_changed(ctx);
    do_action(ctx, "clean_object_term_cache", &[json!(object_ids), json!(object_type)]);
}

/// `get_object_term_cache( $id, $taxonomy )`: `None` = not cached (PHP `false`).
pub fn get_object_term_cache(ctx: &Ctx, id: u64, taxonomy: &str) -> RfResult<Option<Vec<Term>>> {
    let cached = ctx.cache.borrow_mut().get(&id.to_string(), &format!("{taxonomy}_relationships"));
    let Some(cached) = cached.filter(|v| *v != Value::Bool(false)) else {
        return Ok(None);
    };
    let mut term_ids: Vec<u64> = Vec::new();
    for v in as_list(&cached) {
        match &v {
            Value::Object(m) => {
                if let Some(t) = m.get("term_id") {
                    term_ids.push(value_intval(t) as u64);
                }
            }
            other if is_numeric(&vs(other)) => term_ids.push(value_intval(other) as u64),
            _ => {}
        }
    }
    _prime_term_caches(ctx, &term_ids, true)?;
    let mut terms = Vec::new();
    for tid in term_ids {
        if let Some(t) = get_term(ctx, tid, taxonomy)? {
            terms.push(t);
        }
    }
    Ok(Some(terms))
}

/// `update_object_term_cache( $object_ids, $object_type )`.
pub fn update_object_term_cache(ctx: &Ctx, object_ids: &[u64], object_type: &str) -> RfResult<()> {
    if object_ids.is_empty() {
        return Ok(());
    }
    let taxonomies = crate::taxonomies::get_object_taxonomies(ctx, &[object_type]);
    let mut non_cached: Vec<u64> = Vec::new();
    {
        let c = ctx.cache.borrow();
        for tax in &taxonomies {
            for id in object_ids {
                if !c.contains(&id.to_string(), &format!("{tax}_relationships")) && !non_cached.contains(id) {
                    non_cached.push(*id);
                }
            }
        }
    }
    if non_cached.is_empty() {
        return Ok(());
    }
    let tax_refs: Vec<&str> = taxonomies.iter().map(String::as_str).collect();
    let terms = match wp_get_object_terms(ctx, &non_cached, &tax_refs, &json!({"fields": "all_with_object_id", "orderby": "name", "update_term_meta_cache": false}))? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    };
    let mut object_terms: IndexMap<u64, IndexMap<String, Vec<u64>>> = IndexMap::new();
    for t in &terms {
        object_terms.entry(t.object_id.unwrap_or(0)).or_default().entry(t.taxonomy.clone()).or_default().push(t.term_id);
    }
    for id in &non_cached {
        let e = object_terms.entry(*id).or_default();
        for tax in &taxonomies {
            e.entry(tax.clone()).or_default();
        }
    }
    let mut c = ctx.cache.borrow_mut();
    for (id, by_tax) in object_terms {
        for (tax, ids) in by_tax {
            c.add(&id.to_string(), json!(ids), &format!("{tax}_relationships"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// get_term & co
// ---------------------------------------------------------------------------------------

/// `WP_Term::get_instance( $term_id, $taxonomy )`.
pub fn wp_term_get_instance(ctx: &Ctx, term_id: u64, taxonomy: &str) -> RfResult<Result<Option<Term>, WpError>> {
    if term_id == 0 {
        return Ok(Ok(None));
    }
    let cached = ctx.cache.borrow_mut().get(&term_id.to_string(), "terms").and_then(|v| term_from_value(&v));
    let term = match cached {
        Some(t) if taxonomy.is_empty() || t.taxonomy == taxonomy => t,
        _ => {
            let db = ctx.db();
            let sql = format!(
                "SELECT t.*, tt.* FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE t.term_id = ?",
                db.terms(),
                db.term_taxonomy()
            );
            let rows: Vec<Term> = db.get_results(&sql, (term_id,))?.iter().map(Term::from_row).collect();
            if rows.is_empty() {
                return Ok(Ok(None));
            }
            let mut found: Option<Term> = None;
            if !taxonomy.is_empty() {
                found = rows.iter().find(|t| t.taxonomy == taxonomy).cloned();
            } else if rows.len() == 1 {
                found = rows.first().cloned();
            } else {
                for t in &rows {
                    if !crate::taxonomies::taxonomy_exists(ctx, &t.taxonomy) {
                        continue;
                    }
                    if found.is_some() {
                        return Ok(Err(WpError::with_data("ambiguous_term_id", "Term ID is shared between multiple taxonomies", json!(term_id))));
                    }
                    found = Some(t.clone());
                }
            }
            let Some(mut t) = found else { return Ok(Ok(None)) };
            if !crate::taxonomies::taxonomy_exists(ctx, &t.taxonomy) {
                return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
            }
            let tax = t.taxonomy.clone();
            sanitize_term(ctx, &mut t, &tax, "raw");
            if rows.len() == 1 {
                ctx.cache.borrow_mut().add(&term_id.to_string(), term_to_value(&t), "terms");
            }
            t
        }
    };
    let mut t = term;
    let f = if t.filter.is_empty() { "raw".to_string() } else { t.filter.clone() };
    let tax = t.taxonomy.clone();
    sanitize_term(ctx, &mut t, &tax, &f);
    Ok(Ok(Some(t)))
}

/// `get_term( $term, $taxonomy, OBJECT, $filter )` with WP_Error results.
pub fn get_term_full(ctx: &Ctx, term_id: u64, taxonomy: &str, filter: &str) -> RfResult<Result<Option<Term>, WpError>> {
    if term_id == 0 {
        return Ok(Err(WpError::new("invalid_term", "Empty Term.")));
    }
    if !taxonomy.is_empty() && !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let t = match wp_term_get_instance(ctx, term_id, taxonomy)? {
        Err(e) => return Ok(Err(e)),
        Ok(None) => return Ok(Ok(None)),
        Ok(Some(t)) => t,
    };
    finish_get_term(ctx, t, filter)
}

/// `get_term( $wp_term_object, $taxonomy, OBJECT, $filter )` for a `WP_Term` instance:
/// the object itself goes through the `get_term` / `get_{$taxonomy}` filters and
/// `$_term->filter( $filter )` (`sanitize_term()` + `filter` property). Like PHP, a
/// display-sanitized term passed with `raw` keeps its values and only gets `filter = raw`.
pub fn get_term_from_object(ctx: &Ctx, term: Term, filter: &str) -> RfResult<Result<Option<Term>, WpError>> {
    let taxonomy = term.taxonomy.clone();
    let old = term_to_value(&term);
    let mut v = apply_filters(ctx, "get_term", old, &[json!(taxonomy)]);
    v = apply_filters(ctx, &format!("get_{taxonomy}"), v, &[json!(taxonomy)]);
    let Some(mut nt) = term_from_value(&v) else {
        return Ok(Ok(None));
    };
    let tax = nt.taxonomy.clone();
    sanitize_term(ctx, &mut nt, &tax, filter);
    Ok(Ok(Some(nt)))
}

/// `get_term( $object, ... )` for a plain (non-`WP_Term`) object: a raw object is
/// sanitized as is, any other is reloaded with `WP_Term::get_instance()`.
pub fn get_term_from_std_object(ctx: &Ctx, term: Term, filter: &str) -> RfResult<Result<Option<Term>, WpError>> {
    let t = if term.filter.is_empty() || term.filter == "raw" {
        let mut t = term;
        let tax = t.taxonomy.clone();
        sanitize_term(ctx, &mut t, &tax, "raw");
        t
    } else {
        match wp_term_get_instance(ctx, term.term_id, "")? {
            Err(e) => return Ok(Err(e)),
            Ok(None) => return Ok(Ok(None)),
            Ok(Some(t)) => t,
        }
    };
    finish_get_term(ctx, t, filter)
}

fn finish_get_term(ctx: &Ctx, t: Term, filter: &str) -> RfResult<Result<Option<Term>, WpError>> {
    let taxonomy = t.taxonomy.clone();
    let old = term_to_value(&t);
    let mut v = apply_filters(ctx, "get_term", old.clone(), &[json!(taxonomy)]);
    v = apply_filters(ctx, &format!("get_{taxonomy}"), v, &[json!(taxonomy)]);
    let Some(mut nt) = term_from_value(&v) else {
        return Ok(Ok(None));
    };
    if v != old || nt.filter != filter {
        let tax = nt.taxonomy.clone();
        sanitize_term(ctx, &mut nt, &tax, filter);
    }
    Ok(Ok(Some(nt)))
}

/// `get_term( $term_id, $taxonomy )` (raw filter). Errors (invalid taxonomy, ambiguous
/// shared term) are reported as `None`; use [`get_term_full`] to see them.
pub fn get_term(ctx: &Ctx, term_id: u64, taxonomy: &str) -> RfResult<Option<Term>> {
    Ok(get_term_full(ctx, term_id, taxonomy, "raw")?.ok().flatten())
}

/// `get_term_by( $field, $value, $taxonomy )`: `slug`, `name`, `id`/`ID`/`term_id`,
/// `term_taxonomy_id`.
pub fn get_term_by(ctx: &Ctx, field: &str, value: &Value, taxonomy: &str) -> RfResult<Option<Term>> {
    get_term_by_filtered(ctx, field, value, taxonomy, "raw")
}

/// `get_term_by( $field, $value, $taxonomy, OBJECT, $filter )`.
pub fn get_term_by_filtered(ctx: &Ctx, field: &str, value: &Value, taxonomy: &str, filter: &str) -> RfResult<Option<Term>> {
    if field != "term_taxonomy_id" && !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(None);
    }
    let mut value = value.clone();
    if field == "slug" || field == "name" {
        let s = rf_core::php::to_php_string(&value);
        if s.is_empty() {
            return Ok(None);
        }
        value = json!(s);
    }
    if matches!(field, "id" | "ID" | "term_id") {
        let id = value_intval(&value).max(0) as u64;
        return Ok(get_term_full(ctx, id, taxonomy, filter)?.ok().flatten());
    }
    let mut args = json!({
        "get": "all", "number": 1, "taxonomy": taxonomy, "update_term_meta_cache": false,
        "orderby": "none", "suppress_filter": true
    });
    match field {
        "slug" => args["slug"] = value,
        "name" => args["name"] = value,
        "term_taxonomy_id" => {
            args["term_taxonomy_id"] = value;
            args.as_object_mut().unwrap().shift_remove("taxonomy");
        }
        _ => return Ok(None),
    }
    let terms = match get_terms(ctx, &args)? {
        Ok(TermsResult::Terms(t)) => t,
        _ => return Ok(None),
    };
    let Some(term) = terms.into_iter().next() else { return Ok(None) };
    Ok(get_term_from_object(ctx, term, filter)?.ok().flatten())
}

/// `get_term_field( $field, $term, $taxonomy, $context )`.
pub fn get_term_field(ctx: &Ctx, field: &str, term_id: u64, taxonomy: &str, context: &str) -> RfResult<Value> {
    let Some(t) = get_term(ctx, term_id, taxonomy)? else { return Ok(json!("")) };
    let v = term_to_value(&t);
    let Some(fv) = v.get(field).filter(|x| !x.is_null()).cloned() else { return Ok(json!("")) };
    Ok(sanitize_term_field(ctx, field, fv, t.term_id, &t.taxonomy, context))
}

/// `get_term_to_edit( $id, $taxonomy )`.
pub fn get_term_to_edit(ctx: &Ctx, term_id: u64, taxonomy: &str) -> RfResult<Option<Term>> {
    let Some(mut t) = get_term(ctx, term_id, taxonomy)? else { return Ok(None) };
    sanitize_term(ctx, &mut t, taxonomy, "edit");
    Ok(Some(t))
}

/// `term_exists()` result (`term_id` / `term_taxonomy_id`; the latter is 0 when no
/// taxonomy was given, where PHP returns just the term ID).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TermExists {
    pub term_id: u64,
    pub term_taxonomy_id: u64,
}

/// `term_exists( $term, $taxonomy, $parent_term )`: `term` is an int (ID) or a string
/// (slug, then name).
pub fn term_exists(ctx: &Ctx, term: &Value, taxonomy: &str, parent: Option<i64>) -> RfResult<Option<TermExists>> {
    if term.is_null() {
        return Ok(None);
    }
    let mut defaults = json!({
        "get": "all", "fields": "ids", "number": 1, "update_term_meta_cache": false,
        "order": "ASC", "orderby": "term_id", "suppress_filter": true
    });
    if !taxonomy.is_empty() {
        defaults["taxonomy"] = json!(taxonomy);
        defaults["fields"] = json!("all");
    }
    defaults = apply_filters(
        ctx,
        "term_exists_default_query_args",
        defaults,
        &[term.clone(), json!(taxonomy), parent.map(|p| json!(p)).unwrap_or(Value::Null)],
    );
    if !taxonomy.is_empty()
        && let Some(p) = parent {
            defaults["parent"] = json!(p);
        }
    let with = |k: &str, v: Value| {
        let mut a = defaults.clone();
        a[k] = v;
        a
    };
    let result = if let Value::Number(_) = term {
        let id = value_intval(term);
        if id == 0 {
            return Ok(None);
        }
        get_terms(ctx, &with("include", json!([id])))?
    } else {
        let t = rf_core::php::to_php_string(term).replace('\\', "");
        let t = t.trim();
        if t.is_empty() {
            return Ok(None);
        }
        let r = get_terms(ctx, &with("slug", json!(sanitize_title(ctx, t, "", "save"))))?;
        if matches!(&r, Ok(x) if !x.is_empty()) { r } else { get_terms(ctx, &with("name", json!(t)))? }
    };
    let Ok(r) = result else { return Ok(None) };
    Ok(match r {
        TermsResult::Terms(ts) => ts.first().map(|t| TermExists { term_id: t.term_id, term_taxonomy_id: t.term_taxonomy_id }),
        TermsResult::Ids(ids) => ids.first().map(|id| TermExists { term_id: *id, term_taxonomy_id: 0 }),
        _ => None,
    })
}

/// `term_is_ancestor_of( $term1, $term2, $taxonomy )` by IDs.
pub fn term_is_ancestor_of(ctx: &Ctx, term1: u64, term2: u64, taxonomy: &str) -> RfResult<bool> {
    let Some(t1) = get_term(ctx, term1, taxonomy)? else { return Ok(false) };
    let mut t2 = get_term(ctx, term2, taxonomy)?;
    let mut guard = 0;
    while let Some(t) = t2 {
        if t1.term_id == 0 || t.parent == 0 {
            return Ok(false);
        }
        if t.parent == t1.term_id {
            return Ok(true);
        }
        guard += 1;
        if guard > 1000 {
            return Ok(false);
        }
        t2 = get_term(ctx, t.parent, taxonomy)?;
    }
    Ok(false)
}

/// `_get_term_hierarchy( $taxonomy )`: parent ID → child IDs (cached in the
/// `{$taxonomy}_children` option).
pub fn _get_term_hierarchy(ctx: &Ctx, taxonomy: &str) -> RfResult<IndexMap<u64, Vec<u64>>> {
    if !crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        return Ok(IndexMap::new());
    }
    let opt = get_option(ctx, &format!("{taxonomy}_children"));
    if opt.is_object() || opt.is_array() {
        let mut out = IndexMap::new();
        if let Value::Object(m) = &opt {
            for (k, v) in m {
                out.insert(k.parse().unwrap_or(0), as_list(v).iter().map(|x| value_intval(x) as u64).collect());
            }
        }
        return Ok(out);
    }
    let mut children: IndexMap<u64, Vec<u64>> = IndexMap::new();
    let r = get_terms(
        ctx,
        &json!({"taxonomy": taxonomy, "get": "all", "orderby": "id", "fields": "id=>parent", "update_term_meta_cache": false}),
    )?;
    if let Ok(TermsResult::IdMap(m)) = r {
        for (id, parent) in m {
            let p = value_intval(&parent);
            if p > 0 {
                children.entry(p as u64).or_default().push(id);
            }
        }
    }
    let v: Map<String, Value> = children.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    update_option(ctx, &format!("{taxonomy}_children"), Value::Object(v), None)?;
    Ok(children)
}

/// `get_term_children( $term_id, $taxonomy )`.
pub fn get_term_children(ctx: &Ctx, term_id: u64, taxonomy: &str) -> RfResult<Result<Vec<u64>, WpError>> {
    if !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let terms = _get_term_hierarchy(ctx, taxonomy)?;
    Ok(Ok(term_children_rec(&terms, term_id, 0)))
}

fn term_children_rec(terms: &IndexMap<u64, Vec<u64>>, term_id: u64, depth: usize) -> Vec<u64> {
    let Some(kids) = terms.get(&term_id) else { return vec![] };
    let mut children = kids.clone();
    if depth > 500 {
        return children;
    }
    for child in kids {
        if *child == term_id {
            continue;
        }
        if terms.contains_key(child) {
            children.extend(term_children_rec(terms, *child, depth + 1));
        }
    }
    children
}

/// `_get_term_children( $term_id, $terms, $taxonomy )` over term objects.
pub fn _get_term_children(ctx: &Ctx, term_id: u64, terms: &[Term], taxonomy: &str) -> RfResult<Vec<Term>> {
    let has_children = _get_term_hierarchy(ctx, taxonomy)?;
    let mut ancestors: Vec<u64> = Vec::new();
    Ok(get_term_children_objs(term_id, terms, &has_children, &mut ancestors))
}

fn get_term_children_objs(term_id: u64, terms: &[Term], has_children: &IndexMap<u64, Vec<u64>>, ancestors: &mut Vec<u64>) -> Vec<Term> {
    if terms.is_empty() {
        return vec![];
    }
    if term_id != 0 && !has_children.contains_key(&term_id) {
        return vec![];
    }
    if ancestors.is_empty() {
        ancestors.push(term_id);
    }
    let mut list = Vec::new();
    for t in terms {
        if ancestors.contains(&t.term_id) {
            continue;
        }
        if t.parent == term_id {
            list.push(t.clone());
            if !has_children.contains_key(&t.term_id) {
                continue;
            }
            ancestors.push(t.term_id);
            list.extend(get_term_children_objs(t.term_id, terms, has_children, ancestors));
        }
    }
    list
}

/// `_pad_term_counts( &$terms, $taxonomy )`.
pub fn _pad_term_counts(ctx: &Ctx, terms: &mut [Term], taxonomy: &str) -> RfResult<()> {
    if !crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        return Ok(());
    }
    let hier = _get_term_hierarchy(ctx, taxonomy)?;
    if hier.is_empty() || terms.is_empty() {
        return Ok(());
    }
    let mut by_id: IndexMap<u64, usize> = IndexMap::new();
    let mut term_ids: IndexMap<u64, u64> = IndexMap::new();
    for (i, t) in terms.iter().enumerate() {
        by_id.insert(t.term_id, i);
        term_ids.insert(t.term_taxonomy_id, t.term_id);
    }
    let Some(tax) = crate::taxonomies::get_taxonomy(ctx, taxonomy) else { return Ok(()) };
    let db = ctx.db();
    let ot: Vec<String> = tax.object_type.iter().map(|o| crate::users::util::esc_sql(o)).collect();
    let sql = format!(
        "SELECT object_id, term_taxonomy_id FROM {} INNER JOIN {} ON object_id = ID WHERE term_taxonomy_id IN ({}) AND post_type IN ('{}') AND post_status = 'publish'",
        db.term_relationships(),
        db.posts(),
        term_ids.keys().map(u64::to_string).collect::<Vec<_>>().join(","),
        ot.join("', '")
    );
    let mut items: IndexMap<u64, IndexMap<u64, u64>> = IndexMap::new();
    for r in db.get_results(&sql, ())? {
        let Some(id) = term_ids.get(&r.u64("term_taxonomy_id")) else { continue };
        *items.entry(*id).or_default().entry(r.u64("object_id")).or_insert(0) += 1;
    }
    for term_id in term_ids.values().copied().collect::<Vec<_>>() {
        let mut child = term_id;
        let mut ancestors: Vec<u64> = Vec::new();
        while let Some(&idx) = by_id.get(&child) {
            let parent = terms[idx].parent;
            if parent == 0 {
                break;
            }
            ancestors.push(child);
            if let Some(its) = items.get(&term_id).cloned() {
                for item in its.keys() {
                    *items.entry(parent).or_default().entry(*item).or_insert(0) += 1;
                }
            }
            child = parent;
            if ancestors.contains(&parent) {
                break;
            }
        }
    }
    for (id, its) in items {
        if let Some(&idx) = by_id.get(&id) {
            terms[idx].count = its.len() as i64;
        }
    }
    Ok(())
}

/// `get_ancestors( $object_id, $object_type, $resource_type )` for terms (and post types
/// via the post's parents).
pub fn get_ancestors(ctx: &Ctx, object_id: u64, object_type: &str, resource_type: &str) -> RfResult<Vec<u64>> {
    let mut ancestors: Vec<u64> = Vec::new();
    let mut resource = resource_type.to_string();
    if object_id > 0 {
        if resource.is_empty() {
            if crate::taxonomies::is_taxonomy_hierarchical(ctx, object_type) {
                resource = "taxonomy".into();
            } else if crate::post_types::get_post_type_object(ctx, object_type).is_some() {
                resource = "post_type".into();
            }
        }
        if resource == "taxonomy" {
            let mut term = get_term(ctx, object_id, object_type)?;
            while let Some(t) = term {
                if t.parent == 0 || ancestors.contains(&t.parent) {
                    break;
                }
                ancestors.push(t.parent);
                term = get_term(ctx, t.parent, object_type)?;
            }
        } else if resource == "post_type" {
            let mut cur = crate::posts::get_post(ctx, object_id)?;
            while let Some(p) = cur {
                if p.post_parent == 0 || p.post_parent == p.id || ancestors.contains(&p.post_parent) {
                    break;
                }
                ancestors.push(p.post_parent);
                cur = crate::posts::get_post(ctx, p.post_parent)?;
            }
        }
    }
    let v = apply_filters(ctx, "get_ancestors", json!(ancestors), &[json!(object_id), json!(object_type), json!(resource)]);
    Ok(as_list(&v).iter().map(|x| value_intval(x) as u64).collect())
}

/// `wp_get_term_taxonomy_parent_id( $term_id, $taxonomy )`.
pub fn wp_get_term_taxonomy_parent_id(ctx: &Ctx, term_id: u64, taxonomy: &str) -> RfResult<Option<u64>> {
    Ok(get_term(ctx, term_id, taxonomy)?.map(|t| t.parent))
}

/// `wp_check_term_hierarchy_for_loops( $parent_term, $term_id, $taxonomy )`
/// (`wp_find_hierarchy_loop()` with `wp_get_term_taxonomy_parent_id`).
pub fn wp_check_term_hierarchy_for_loops(ctx: &Ctx, parent_term: u64, term_id: u64, taxonomy: &str) -> RfResult<u64> {
    if parent_term == 0 || parent_term == term_id {
        return Ok(0);
    }
    // wp_find_hierarchy_loop( callback, $start = term_id, $start_parent = parent_term ).
    let override_map: IndexMap<u64, u64> = IndexMap::from([(term_id, parent_term)]);
    let parent_of = |id: u64| -> RfResult<Option<u64>> {
        if let Some(p) = override_map.get(&id) {
            return Ok(Some(*p));
        }
        wp_get_term_taxonomy_parent_id(ctx, id, taxonomy)
    };
    // wp_find_hierarchy_loop_tortoise_hare( ..., $_return_loop = true )
    let arbitrary = match find_loop_tortoise_hare(&parent_of, term_id)? {
        Some(a) => a,
        None => return Ok(parent_term),
    };
    let lp = find_loop_tortoise_hare_members(&parent_of, arbitrary)?;
    if lp.contains(&term_id) {
        return Ok(0);
    }
    for m in lp {
        let _ = wp_update_term(ctx, m, taxonomy, &json!({"parent": 0}))?;
    }
    Ok(parent_term)
}

fn find_loop_tortoise_hare(parent_of: &dyn Fn(u64) -> RfResult<Option<u64>>, start: u64) -> RfResult<Option<u64>> {
    let mut tortoise = start;
    let mut hare = start;
    loop {
        let evanescent = parent_of(hare)?;
        let Some(e) = evanescent.filter(|x| *x > 0) else { return Ok(None) };
        let Some(h) = parent_of(e)?.filter(|x| *x > 0) else { return Ok(None) };
        hare = h;
        tortoise = parent_of(tortoise)?.unwrap_or(0);
        if tortoise == 0 {
            return Ok(None);
        }
        if tortoise == e || tortoise == hare {
            return Ok(Some(hare));
        }
    }
}

fn find_loop_tortoise_hare_members(parent_of: &dyn Fn(u64) -> RfResult<Option<u64>>, start: u64) -> RfResult<Vec<u64>> {
    let mut members = vec![start];
    let mut cur = parent_of(start)?.unwrap_or(0);
    while cur != 0 && cur != start && !members.contains(&cur) && members.len() < 10000 {
        members.push(cur);
        cur = parent_of(cur)?.unwrap_or(0);
    }
    Ok(members)
}

/// `is_term_publicly_viewable( $term )`.
pub fn is_term_publicly_viewable(ctx: &Ctx, term_id: u64) -> RfResult<bool> {
    Ok(match get_term(ctx, term_id, "")? {
        Some(t) => crate::taxonomies::is_taxonomy_viewable(ctx, &t.taxonomy),
        None => false,
    })
}

/// `wp_count_terms( $args )` (`fields => count`).
pub fn wp_count_terms(ctx: &Ctx, args: &Value) -> RfResult<Result<u64, WpError>> {
    let mut a = match args {
        Value::String(s) if crate::taxonomies::taxonomy_exists(ctx, s) => json!({"taxonomy": s}),
        Value::Array(_) => json!({"taxonomy": args.clone()}),
        Value::Object(m) => Value::Object(m.clone()),
        _ => json!({}),
    };
    let m = a.as_object_mut().unwrap();
    if !m.contains_key("hide_empty") {
        m.insert("hide_empty".into(), json!(false));
    }
    if let Some(ie) = m.shift_remove("ignore_empty") {
        m.insert("hide_empty".into(), ie);
    }
    m.insert("fields".into(), json!("count"));
    Ok(match get_terms(ctx, &a)? {
        Ok(TermsResult::Count(n)) => Ok(n),
        Ok(_) => Ok(0),
        Err(e) => Err(e),
    })
}

/// `get_objects_in_term( $term_ids, $taxonomies, $args )`.
pub fn get_objects_in_term(ctx: &Ctx, term_ids: &[i64], taxonomies: &[&str], order: &str) -> RfResult<Result<Vec<u64>, WpError>> {
    for t in taxonomies {
        if !crate::taxonomies::taxonomy_exists(ctx, t) {
            return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
        }
    }
    let order = if order.eq_ignore_ascii_case("desc") { "DESC" } else { "ASC" };
    let db = ctx.db();
    let taxs = taxonomies.iter().map(|t| crate::users::util::esc_sql(t)).collect::<Vec<_>>().join("', '");
    let ids = term_ids.iter().map(i64::to_string).collect::<Vec<_>>().join("', '");
    let sql = format!(
        "SELECT tr.object_id FROM {} AS tr INNER JOIN {} AS tt ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy IN ('{taxs}') AND tt.term_id IN ('{ids}') ORDER BY tr.object_id {order}",
        db.term_relationships(),
        db.term_taxonomy()
    );
    let lc = vec![crate::users::util::wp_cache_get_last_changed(ctx, "terms")];
    let key = format!("get_objects_in_term:{}", rf_core::util::md5_hex(sql.as_bytes()));
    if let Some(c) = crate::users::util::wp_cache_get_salted(ctx, &key, "term-queries", &lc) {
        return Ok(Ok(as_list(&c).iter().map(|v| value_intval(v) as u64).collect()));
    }
    let ids: Vec<String> = db.get_col(&sql, ())?;
    crate::users::util::wp_cache_set_salted(ctx, &key, json!(ids), "term-queries", &lc);
    Ok(Ok(ids.iter().filter_map(|s| s.parse().ok()).collect()))
}

// ---------------------------------------------------------------------------------------
// Insert / update / delete
// ---------------------------------------------------------------------------------------

fn obj(args: &Value) -> Map<String, Value> {
    match args {
        Value::Object(m) => m.clone(),
        Value::String(s) if !s.is_empty() => match rf_core::http::parse_str(s) {
            Value::Object(m) => m,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

/// `wp_unique_term_slug( $slug, $term )`: `term` carries `taxonomy`, `parent`, `term_id`.
pub fn wp_unique_term_slug(ctx: &Ctx, slug: &str, term: &Value) -> RfResult<String> {
    let taxonomy = term.get("taxonomy").map(vs).unwrap_or_default();
    let original = slug.to_string();
    let mut slug = slug.to_string();
    let mut needs_suffix = true;
    let db_version = rf_core::options::get_option_i64(ctx, "db_version");
    if term_exists(ctx, &json!(slug), "", None)?.is_none() || (db_version >= 30133 && get_term_by(ctx, "slug", &json!(slug), &taxonomy)?.is_none()) {
        needs_suffix = false;
    }
    let mut parent_suffix = String::new();
    let parent = term.get("parent").map(value_intval).unwrap_or(0);
    if needs_suffix && crate::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) && parent > 0 {
        let mut the_parent = parent as u64;
        while the_parent > 0 {
            let Some(pt) = get_term(ctx, the_parent, &taxonomy)? else { break };
            parent_suffix.push_str(&format!("-{}", pt.slug));
            if term_exists(ctx, &json!(format!("{slug}{parent_suffix}")), "", None)?.is_none() {
                break;
            }
            if pt.parent == 0 {
                break;
            }
            the_parent = pt.parent;
        }
    }
    let bad = apply_filters(ctx, "wp_unique_term_slug_is_bad_slug", json!(needs_suffix), &[json!(slug), term.clone()]);
    if truthy(&bad) {
        if !parent_suffix.is_empty() {
            slug.push_str(&parent_suffix);
        }
        let db = ctx.db();
        let tid = term.get("term_id").map(value_intval).unwrap_or(0);
        let exists = if tid > 0 {
            db.get_var(&format!("SELECT slug FROM {} WHERE slug = ? AND term_id != ?", db.terms()), (slug.as_str(), tid))?
        } else {
            db.get_var(&format!("SELECT slug FROM {} WHERE slug = ?", db.terms()), (slug.as_str(),))?
        };
        if exists.is_some_and(|s| truthy(&json!(s))) {
            let mut num = 2;
            loop {
                let alt = format!("{slug}-{num}");
                num += 1;
                let check = db.get_var(&format!("SELECT slug FROM {} WHERE slug = ?", db.terms()), (alt.as_str(),))?;
                if !check.is_some_and(|s| truthy(&json!(s))) {
                    slug = alt;
                    break;
                }
            }
        }
    }
    Ok(vs(&apply_filters(ctx, "wp_unique_term_slug", json!(slug), &[term.clone(), json!(original)])))
}

/// `wp_insert_term( $term, $taxonomy, $args )` → (term_id, term_taxonomy_id).
/// Args: `alias_of`, `description`, `parent`, `slug`.
///
/// Slashing: like PHP, this variant expects **slashed** `name` / `description` (it runs
/// `wp_unslash()` on them after sanitizing), so a literal backslash is lost unless the
/// caller `wp_slash()`es. RustFolio data is unslashed everywhere else: prefer
/// [`wp_insert_term_unslashed`] / [`wp_insert_term_value_unslashed`].
pub fn wp_insert_term(ctx: &Ctx, term: &str, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_insert_term_value(ctx, &json!(term), taxonomy, args)
}

/// [`wp_insert_term`] with a PHP-typed `$term` (an int `0` is an invalid term ID);
/// expects slashed input like PHP.
pub fn wp_insert_term_value(ctx: &Ctx, term: &Value, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_insert_term_impl(ctx, term, taxonomy, args, true)
}

/// `wp_insert_term()` for **unslashed** input (RustFolio's convention: request data is not
/// slashed): `name` / `description` are stored exactly as given, backslashes included.
pub fn wp_insert_term_unslashed(ctx: &Ctx, term: &str, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_insert_term_impl(ctx, &json!(term), taxonomy, args, false)
}

/// [`wp_insert_term_unslashed`] with a PHP-typed `$term`.
pub fn wp_insert_term_value_unslashed(ctx: &Ctx, term: &Value, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_insert_term_impl(ctx, term, taxonomy, args, false)
}

fn wp_insert_term_impl(ctx: &Ctx, term: &Value, taxonomy: &str, args: &Value, slashed: bool) -> RfResult<Result<(u64, u64), WpError>> {
    if !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let term = apply_filters(ctx, "pre_insert_term", term.clone(), &[json!(taxonomy), args.clone()]);
    if let Some(e) = wp_error_from_value(&term) {
        return Ok(Err(e));
    }
    if term == json!(0) {
        return Ok(Err(WpError::new("invalid_term_id", "Invalid term ID.")));
    }
    let term_s = rf_core::php::to_php_string(&term);
    if term_s.trim().is_empty() {
        return Ok(Err(WpError::new("empty_term_name", "A name is required for this term.")));
    }
    let mut a: Map<String, Value> = Map::new();
    for (k, v) in [("alias_of", json!("")), ("description", json!("")), ("parent", json!(0)), ("slug", json!(""))] {
        a.insert(k.into(), v);
    }
    for (k, v) in obj(args) {
        a.insert(k, v);
    }
    let parent_arg = value_intval(&a["parent"]);
    if parent_arg > 0 && term_exists(ctx, &json!(parent_arg), "", None)?.is_none() {
        return Ok(Err(WpError::new("missing_parent", "Parent term does not exist.")));
    }
    a.insert("name".into(), json!(term_s));
    a.insert("taxonomy".into(), json!(taxonomy));
    let d = rf_core::php::to_php_string(&a["description"]);
    a.insert("description".into(), json!(d));
    sanitize_term_array(ctx, &mut a, taxonomy, "db");
    let unslash = |s: String| if slashed { wp_unslash(&s) } else { s };
    let name = unslash(vs(&a["name"]));
    let description = unslash(vs(&a["description"]));
    let parent = value_intval(&a["parent"]).max(0) as u64;
    if name.is_empty() {
        return Ok(Err(WpError::new("invalid_term_name", "Invalid term name.")));
    }
    let slug_provided = truthy(&a["slug"]);
    let mut slug = if slug_provided { vs(&a["slug"]) } else { sanitize_title(ctx, &name, "", "save") };
    let mut term_group: i64 = 0;
    if truthy(&a["alias_of"])
        && let Some(alias) = get_term_by(ctx, "slug", &a["alias_of"], taxonomy)? {
            if alias.term_group != 0 {
                term_group = alias.term_group;
            } else if alias.term_id > 0 {
                let db = ctx.db();
                let max = db.get_var(&format!("SELECT MAX(term_group) FROM {}", db.terms()), ())?;
                term_group = max.map(|s| rf_core::php::intval(&s)).unwrap_or(0) + 1;
                let _ = wp_update_term(ctx, alias.term_id, taxonomy, &json!({"term_group": term_group}))?;
            }
        }
    // Duplicate name checks.
    let name_matches = match get_terms(
        ctx,
        &json!({"taxonomy": taxonomy, "name": name, "hide_empty": false, "parent": a["parent"].clone(), "update_term_meta_cache": false}),
    )? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    };
    let name_match = name_matches.into_iter().find(|m| name.to_lowercase() == m.name.to_lowercase());
    if let Some(nm) = name_match {
        let slug_match = get_term_by(ctx, "slug", &json!(slug), taxonomy)?;
        if !slug_provided || nm.slug == slug || slug_match.is_some() {
            if crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
                let siblings = match get_terms(ctx, &json!({"taxonomy": taxonomy, "get": "all", "parent": parent, "update_term_meta_cache": false}))? {
                    Ok(TermsResult::Terms(t)) => t,
                    _ => vec![],
                };
                let names: Vec<&str> = siblings.iter().map(|s| s.name.as_str()).collect();
                let slugs: Vec<&str> = siblings.iter().map(|s| s.slug.as_str()).collect();
                let existing = if (!slug_provided || nm.slug == slug) && names.contains(&name.as_str()) {
                    Some(nm.term_id)
                } else if slug_match.is_some() && slugs.contains(&slug.as_str()) {
                    slug_match.as_ref().map(|s| s.term_id)
                } else {
                    None
                };
                if let Some(id) = existing {
                    return Ok(Err(WpError::with_data("term_exists", "A term with the name provided already exists with this parent.", json!(id))));
                }
            } else {
                return Ok(Err(WpError::with_data("term_exists", "A term with the name provided already exists in this taxonomy.", json!(nm.term_id))));
            }
        }
    }
    let args_obj = Value::Object(a.clone());
    slug = wp_unique_term_slug(ctx, &slug, &args_obj)?;
    let data = apply_filters(ctx, "wp_insert_term_data", json!({"name": name, "slug": slug, "term_group": term_group}), &[json!(taxonomy), args_obj.clone()]);
    let db = ctx.db();
    let cols = data_cols(&data);
    let colrefs: Vec<(&str, DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let term_id = match db.insert(&db.terms(), &colrefs) {
        Ok(id) => id,
        Err(e) => return Ok(Err(WpError::with_data("db_insert_error", "Could not insert term into the database.", json!(e.to_string())))),
    };
    if slug.is_empty() {
        slug = sanitize_title(ctx, &slug, &term_id.to_string(), "save");
        do_action(ctx, "edit_terms", &[json!(term_id), json!(taxonomy), args_obj.clone()]);
        db.update(&db.terms(), &[("slug", DbValue::from(slug.as_str()))], &[("term_id", DbValue::from(term_id))])?;
        do_action(ctx, "edited_terms", &[json!(term_id), json!(taxonomy), args_obj.clone()]);
    }
    let existing_tt = db.get_var(
        &format!(
            "SELECT tt.term_taxonomy_id FROM {} AS tt INNER JOIN {} AS t ON tt.term_id = t.term_id WHERE tt.taxonomy = ? AND t.term_id = ?",
            db.term_taxonomy(),
            db.terms()
        ),
        (taxonomy, term_id),
    )?;
    if let Some(tt) = existing_tt.filter(|s| truthy(&json!(s))) {
        return Ok(Ok((term_id, tt.parse().unwrap_or(0))));
    }
    let tt_id = match db.insert(
        &db.term_taxonomy(),
        &[
            ("term_id", DbValue::from(term_id)),
            ("taxonomy", DbValue::from(taxonomy)),
            ("description", DbValue::from(description.as_str())),
            ("parent", DbValue::from(parent)),
            ("count", DbValue::from(0i64)),
        ],
    ) {
        Ok(id) => id,
        Err(e) => return Ok(Err(WpError::with_data("db_insert_error", "Could not insert term taxonomy into the database.", json!(e.to_string())))),
    };
    // Sanity check: a duplicate term created in a race.
    let dup = db.get_row(
        &format!(
            "SELECT t.term_id, t.slug, tt.term_taxonomy_id, tt.taxonomy FROM {} AS t INNER JOIN {} AS tt ON ( tt.term_id = t.term_id ) WHERE t.slug = ? AND tt.parent = ? AND tt.taxonomy = ? AND t.term_id < ? AND tt.term_taxonomy_id != ?",
            db.terms(),
            db.term_taxonomy()
        ),
        (slug.as_str(), parent, taxonomy, term_id, tt_id),
    )?;
    let dup_v = dup.map(|r| r.to_value()).unwrap_or(Value::Null);
    let dup_v = apply_filters(ctx, "wp_insert_term_duplicate_term_check", dup_v, &[term.clone(), json!(taxonomy), args_obj.clone(), json!(tt_id)]);
    if truthy(&dup_v) {
        db.delete(&db.terms(), &[("term_id", DbValue::from(term_id))])?;
        db.delete(&db.term_taxonomy(), &[("term_taxonomy_id", DbValue::from(tt_id))])?;
        let tid = value_intval(&dup_v["term_id"]) as u64;
        let ttid = value_intval(&dup_v["term_taxonomy_id"]) as u64;
        clean_term_cache(ctx, &[tid], taxonomy, true)?;
        return Ok(Ok((tid, ttid)));
    }
    do_action(ctx, "create_term", &[json!(term_id), json!(tt_id), json!(taxonomy), args_obj.clone()]);
    do_action(ctx, &format!("create_{taxonomy}"), &[json!(term_id), json!(tt_id), args_obj.clone()]);
    let term_id = value_intval(&apply_filters(ctx, "term_id_filter", json!(term_id), &[json!(tt_id), args_obj.clone()])) as u64;
    clean_term_cache(ctx, &[term_id], taxonomy, true)?;
    do_action(ctx, "created_term", &[json!(term_id), json!(tt_id), json!(taxonomy), args_obj.clone()]);
    do_action(ctx, &format!("created_{taxonomy}"), &[json!(term_id), json!(tt_id), args_obj.clone()]);
    do_action(ctx, "saved_term", &[json!(term_id), json!(tt_id), json!(taxonomy), json!(false), args_obj.clone()]);
    do_action(ctx, &format!("saved_{taxonomy}"), &[json!(term_id), json!(tt_id), json!(false), args_obj]);
    Ok(Ok((term_id, tt_id)))
}

fn data_cols(data: &Value) -> Vec<(String, DbValue)> {
    let mut out = Vec::new();
    if let Value::Object(m) = data {
        for (k, v) in m {
            let dv = match v {
                Value::Number(n) if n.is_i64() || n.is_u64() => DbValue::from(value_intval(v)),
                Value::Null => DbValue::NULL,
                other => DbValue::from(rf_core::php::to_php_string(other)),
            };
            out.push((k.clone(), dv));
        }
    }
    out
}

/// `wp_unslash()` for strings.
fn wp_unslash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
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

fn wp_slash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '\'' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            _ => out.push(c),
        }
    }
    out
}

/// A `WP_Error` encoded as a value (`{"errors": {...}}` objects from hooks), if any.
pub fn wp_error_from_value(v: &Value) -> Option<WpError> {
    let errs = v.get("errors")?.as_object()?;
    let mut e = WpError::default();
    for (code, msgs) in errs {
        for m in as_list(msgs) {
            e.add(code.clone(), vs(&m), None);
        }
    }
    if e.has_errors() { Some(e) } else { None }
}

/// `wp_update_term( $term_id, $taxonomy, $args )` → (term_id, term_taxonomy_id).
///
/// Expects **slashed** `name` / `description` like PHP (see [`wp_insert_term`]); prefer
/// [`wp_update_term_unslashed`].
pub fn wp_update_term(ctx: &Ctx, term_id: u64, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_update_term_impl(ctx, term_id, taxonomy, args, true)
}

/// `wp_update_term()` for **unslashed** input (stored exactly as given).
pub fn wp_update_term_unslashed(ctx: &Ctx, term_id: u64, taxonomy: &str, args: &Value) -> RfResult<Result<(u64, u64), WpError>> {
    wp_update_term_impl(ctx, term_id, taxonomy, args, false)
}

fn wp_update_term_impl(ctx: &Ctx, term_id: u64, taxonomy: &str, args: &Value, slashed: bool) -> RfResult<Result<(u64, u64), WpError>> {
    if !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let term = match get_term_full(ctx, term_id, taxonomy, "raw")? {
        Err(e) => return Ok(Err(e)),
        Ok(None) => return Ok(Err(WpError::new("invalid_term", "Empty Term."))),
        Ok(Some(t)) => t,
    };
    // (array) $term->data, slashed (in the slashed variant).
    let slash = |s: &str| if slashed { wp_slash(s) } else { s.to_string() };
    let mut a: Map<String, Value> = Map::new();
    a.insert("term_id".into(), json!(term.term_id));
    a.insert("name".into(), json!(slash(&term.name)));
    a.insert("slug".into(), json!(slash(&term.slug)));
    a.insert("term_group".into(), json!(term.term_group));
    a.insert("term_taxonomy_id".into(), json!(term.term_taxonomy_id));
    a.insert("taxonomy".into(), json!(slash(&term.taxonomy)));
    a.insert("description".into(), json!(slash(&term.description)));
    a.insert("parent".into(), json!(term.parent));
    a.insert("count".into(), json!(term.count));
    let raw_args = obj(args);
    for (k, v) in &raw_args {
        a.insert(k.clone(), v.clone());
    }
    for (k, v) in [("alias_of", json!("")), ("description", json!("")), ("parent", json!(0)), ("slug", json!(""))] {
        if !a.contains_key(k) {
            a.insert(k.into(), v);
        }
    }
    sanitize_term_array(ctx, &mut a, taxonomy, "db");
    let mut parsed = a.clone();
    let unslash = |s: String| if slashed { wp_unslash(&s) } else { s };
    let name = unslash(vs(&a["name"]));
    let description = unslash(vs(&a["description"]));
    parsed.insert("name".into(), json!(name));
    parsed.insert("description".into(), json!(description));
    if name.trim().is_empty() {
        return Ok(Err(WpError::new("empty_term_name", "A name is required for this term.")));
    }
    let pp = value_intval(&parsed["parent"]);
    if pp > 0 && term_exists(ctx, &json!(pp), "", None)?.is_none() {
        return Ok(Err(WpError::new("missing_parent", "Parent term does not exist.")));
    }
    let empty_slug = !truthy(&a["slug"]);
    let mut slug = if empty_slug { sanitize_title(ctx, &name, "", "save") } else { vs(&a["slug"]) };
    parsed.insert("slug".into(), json!(slug));
    let mut term_group = parsed.get("term_group").map(value_intval).unwrap_or(0);
    if truthy(&a["alias_of"]) {
        if let Some(alias) = get_term_by(ctx, "slug", &a["alias_of"], taxonomy)? {
            if alias.term_group != 0 {
                term_group = alias.term_group;
            } else if alias.term_id > 0 {
                let db = ctx.db();
                let max = db.get_var(&format!("SELECT MAX(term_group) FROM {}", db.terms()), ())?;
                term_group = max.map(|s| rf_core::php::intval(&s)).unwrap_or(0) + 1;
                let _ = wp_update_term(ctx, alias.term_id, taxonomy, &json!({"term_group": term_group}))?;
            }
        }
        parsed.insert("term_group".into(), json!(term_group));
    }
    let parent_v = apply_filters(
        ctx,
        "wp_update_term_parent",
        a["parent"].clone(),
        &[json!(term_id), json!(taxonomy), Value::Object(parsed.clone()), Value::Object(a.clone())],
    );
    let parent = value_intval(&parent_v).max(0) as u64;
    if let Some(dup) = get_term_by(ctx, "slug", &json!(slug), taxonomy)?
        && dup.term_id != term_id {
            if empty_slug || parent != term.parent {
                slug = wp_unique_term_slug(ctx, &slug, &Value::Object(a.clone()))?;
            } else {
                return Ok(Err(WpError::new("duplicate_term_slug", format!("The slug &#8220;{slug}&#8221; is already in use by another term."))));
            }
        }
    let db = ctx.db();
    let tt_id: u64 = db
        .get_var(
            &format!(
                "SELECT tt.term_taxonomy_id FROM {} AS tt INNER JOIN {} AS t ON tt.term_id = t.term_id WHERE tt.taxonomy = ? AND t.term_id = ?",
                db.term_taxonomy(),
                db.terms()
            ),
            (taxonomy, term_id),
        )?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut term_id = term_id;
    if let Ok(new_id) = _split_shared_term(ctx, term_id, tt_id, true)? {
        term_id = new_id;
    }
    let args_v = Value::Object(a.clone());
    do_action(ctx, "edit_terms", &[json!(term_id), json!(taxonomy), args_v.clone()]);
    let data = apply_filters(
        ctx,
        "wp_update_term_data",
        json!({"name": name, "slug": slug, "term_group": term_group}),
        &[json!(term_id), json!(taxonomy), args_v.clone()],
    );
    let cols = data_cols(&data);
    let colrefs: Vec<(&str, DbValue)> = cols.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    db.update(&db.terms(), &colrefs, &[("term_id", DbValue::from(term_id))])?;
    if slug.is_empty() {
        slug = sanitize_title(ctx, &name, &term_id.to_string(), "save");
        db.update(&db.terms(), &[("slug", DbValue::from(slug.as_str()))], &[("term_id", DbValue::from(term_id))])?;
    }
    do_action(ctx, "edited_terms", &[json!(term_id), json!(taxonomy), args_v.clone()]);
    do_action(ctx, "edit_term_taxonomy", &[json!(tt_id), json!(taxonomy), args_v.clone()]);
    db.update(
        &db.term_taxonomy(),
        &[
            ("term_id", DbValue::from(term_id)),
            ("taxonomy", DbValue::from(taxonomy)),
            ("description", DbValue::from(description.as_str())),
            ("parent", DbValue::from(parent)),
        ],
        &[("term_taxonomy_id", DbValue::from(tt_id))],
    )?;
    do_action(ctx, "edited_term_taxonomy", &[json!(tt_id), json!(taxonomy), args_v.clone()]);
    do_action(ctx, "edit_term", &[json!(term_id), json!(tt_id), json!(taxonomy), args_v.clone()]);
    do_action(ctx, &format!("edit_{taxonomy}"), &[json!(term_id), json!(tt_id), args_v.clone()]);
    let term_id = value_intval(&apply_filters(ctx, "term_id_filter", json!(term_id), &[json!(tt_id), args_v.clone()])) as u64;
    clean_term_cache(ctx, &[term_id], taxonomy, true)?;
    do_action(ctx, "edited_term", &[json!(term_id), json!(tt_id), json!(taxonomy), args_v.clone()]);
    do_action(ctx, &format!("edited_{taxonomy}"), &[json!(term_id), json!(tt_id), args_v.clone()]);
    do_action(ctx, "saved_term", &[json!(term_id), json!(tt_id), json!(taxonomy), json!(true), args_v.clone()]);
    do_action(ctx, &format!("saved_{taxonomy}"), &[json!(term_id), json!(tt_id), json!(true), args_v]);
    Ok(Ok((term_id, tt_id)))
}

/// `_split_shared_term( $term_id, $term_taxonomy_id, $record )` → the (possibly new) term ID.
pub fn _split_shared_term(ctx: &Ctx, term_id: u64, tt_id: u64, record: bool) -> RfResult<Result<u64, WpError>> {
    let db = ctx.db();
    let shared: i64 = db
        .get_var(&format!("SELECT COUNT(*) FROM {} tt WHERE tt.term_id = ? AND tt.term_taxonomy_id != ?", db.term_taxonomy()), (term_id, tt_id))?
        .map(|s| rf_core::php::intval(&s))
        .unwrap_or(0);
    if shared == 0 {
        return Ok(Ok(term_id));
    }
    let check: u64 = db
        .get_var(&format!("SELECT term_id FROM {} WHERE term_taxonomy_id = ?", db.term_taxonomy()), (tt_id,))?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if check != term_id {
        return Ok(Ok(check));
    }
    let Some(st) = db.get_row(&format!("SELECT t.* FROM {} t WHERE t.term_id = ?", db.terms()), (term_id,))? else {
        return Ok(Ok(term_id));
    };
    let new_id = match db.insert(
        &db.terms(),
        &[("name", DbValue::from(st.s("name"))), ("slug", DbValue::from(st.s("slug"))), ("term_group", DbValue::from(st.i64("term_group")))],
    ) {
        Ok(id) => id,
        Err(e) => return Ok(Err(WpError::with_data("db_insert_error", "Could not split shared term.", json!(e.to_string())))),
    };
    db.update(&db.term_taxonomy(), &[("term_id", DbValue::from(new_id))], &[("term_taxonomy_id", DbValue::from(tt_id))])?;
    let tax = db
        .get_var(&format!("SELECT taxonomy FROM {} WHERE term_taxonomy_id = ?", db.term_taxonomy()), (tt_id,))?
        .unwrap_or_default();
    let children: Vec<u64> = db
        .get_col(&format!("SELECT term_taxonomy_id FROM {} WHERE parent = ? AND taxonomy = ?", db.term_taxonomy()), (term_id, tax.as_str()))?
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    if !children.is_empty() {
        for c in children {
            db.update(&db.term_taxonomy(), &[("parent", DbValue::from(new_id))], &[("term_taxonomy_id", DbValue::from(c))])?;
            clean_term_cache(ctx, &[c], "", false)?;
        }
    } else {
        clean_term_cache(ctx, &[new_id], &tax, false)?;
    }
    clean_term_cache(ctx, &[term_id], &tax, false)?;
    let mut to_clean = vec![tax.clone()];
    to_clean.extend(db.get_col(&format!("SELECT taxonomy FROM {} WHERE term_id = ?", db.term_taxonomy()), (term_id,))?);
    for t in to_clean {
        clean_taxonomy_cache(ctx, &t)?;
    }
    if record {
        let mut split = match get_option(ctx, "_split_terms") {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let e = split.entry(term_id.to_string()).or_insert_with(|| json!({}));
        if !e.is_object() {
            *e = json!({});
        }
        e[&tax] = json!(new_id);
        update_option(ctx, "_split_terms", Value::Object(split), None)?;
    }
    let exist = db.get_results(
        &format!(
            "SELECT tt.term_id, t.*, count(*) as term_tt_count FROM {} tt\n\t\t LEFT JOIN {} t ON t.term_id = tt.term_id\n\t\t GROUP BY t.term_id\n\t\t HAVING term_tt_count > 1\n\t\t LIMIT 1",
            db.term_taxonomy(),
            db.terms()
        ),
        (),
    )?;
    if exist.is_empty() {
        update_option(ctx, "finished_splitting_shared_terms", json!(true), None)?;
    }
    do_action(ctx, "split_shared_term", &[json!(term_id), json!(new_id), json!(tt_id), json!(tax)]);
    Ok(Ok(new_id))
}

/// `wp_term_is_shared( $term_id )`.
pub fn wp_term_is_shared(ctx: &Ctx, term_id: u64) -> RfResult<bool> {
    if truthy(&get_option(ctx, "finished_splitting_shared_terms")) {
        return Ok(false);
    }
    let db = ctx.db();
    let n = db.get_var(&format!("SELECT COUNT(*) FROM {} WHERE term_id = ?", db.term_taxonomy()), (term_id,))?;
    Ok(n.map(|s| rf_core::php::intval(&s)).unwrap_or(0) > 1)
}

/// `wp_get_split_terms( $old_term_id )`.
pub fn wp_get_split_terms(ctx: &Ctx, old_term_id: u64) -> Map<String, Value> {
    match get_option(ctx, "_split_terms") {
        Value::Object(m) => m.get(&old_term_id.to_string()).and_then(Value::as_object).cloned().unwrap_or_default(),
        _ => Map::new(),
    }
}

/// `wp_get_split_term( $old_term_id, $taxonomy )`.
pub fn wp_get_split_term(ctx: &Ctx, old_term_id: u64, taxonomy: &str) -> Option<u64> {
    wp_get_split_terms(ctx, old_term_id).get(taxonomy).map(|v| value_intval(v) as u64)
}

/// `_wp_check_split_default_terms()` (`split_shared_term` action).
pub fn _wp_check_split_default_terms(ctx: &Ctx, term_id: u64, new_term_id: u64, taxonomy: &str) -> RfResult<()> {
    if taxonomy != "category" {
        return Ok(());
    }
    for o in ["default_category", "default_link_category", "default_email_category"] {
        if value_intval(&rf_core::options::get_option_or(ctx, o, json!(-1))) == term_id as i64 {
            update_option(ctx, o, json!(new_term_id), None)?;
        }
    }
    Ok(())
}

/// `wp_delete_term( $term, $taxonomy, $args )`: `Ok(Ok(true))` deleted, `Ok(Ok(false))`
/// when the term doesn't exist or is the default term (PHP `false` / `0`).
/// Args: `default` (term ID to reassign objects to), `force_default`.
pub fn wp_delete_term(ctx: &Ctx, term: u64, taxonomy: &str, args: &Value) -> RfResult<Result<bool, WpError>> {
    let Some(ids) = term_exists(ctx, &json!(term), taxonomy, None)? else {
        return Ok(Ok(false));
    };
    let tt_id = ids.term_taxonomy_id;
    let mut defaults: Map<String, Value> = Map::new();
    if taxonomy == "category" {
        let d = rf_core::options::get_option_i64(ctx, "default_category");
        defaults.insert("default".into(), json!(d));
        if d == term as i64 {
            return Ok(Ok(false));
        }
    }
    let tax_obj = crate::taxonomies::get_taxonomy(ctx, taxonomy);
    if tax_obj.as_ref().is_some_and(|t| truthy(&t.default_term)) {
        let d = rf_core::options::get_option_i64(ctx, &format!("default_term_{taxonomy}"));
        defaults.insert("default".into(), json!(d));
        if d == term as i64 {
            return Ok(Ok(false));
        }
    }
    let mut a = defaults;
    for (k, v) in obj(args) {
        a.insert(k, v);
    }
    let mut default: Option<u64> = None;
    if let Some(d) = a.get("default").filter(|v| !v.is_null()) {
        let d = value_intval(d);
        if d != 0 && term_exists(ctx, &json!(d), taxonomy, None)?.is_some() {
            default = Some(d as u64);
        }
    }
    let force_default = a.get("force_default").filter(|v| !v.is_null()).map(truthy);
    do_action(ctx, "pre_delete_term", &[json!(term), json!(taxonomy)]);
    let db = ctx.db();
    if crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        let term_obj = match get_term_full(ctx, term, taxonomy, "raw")? {
            Err(e) => return Ok(Err(e)),
            Ok(t) => t,
        };
        if let Some(to) = term_obj {
            let parent = to.parent;
            let edit = db.get_results(&format!("SELECT term_id, term_taxonomy_id FROM {} WHERE `parent` = {}", db.term_taxonomy(), to.term_id), ())?;
            let edit_tt: Vec<u64> = edit.iter().map(|r| r.u64("term_taxonomy_id")).collect();
            do_action(ctx, "edit_term_taxonomies", &[json!(edit_tt)]);
            db.update(
                &db.term_taxonomy(),
                &[("parent", DbValue::from(parent))],
                &[("parent", DbValue::from(to.term_id)), ("taxonomy", DbValue::from(taxonomy))],
            )?;
            let edit_ids: Vec<u64> = edit.iter().map(|r| r.u64("term_id")).collect();
            clean_term_cache(ctx, &edit_ids, taxonomy, true)?;
            do_action(ctx, "edited_term_taxonomies", &[json!(edit_tt)]);
        }
    }
    let deleted_term = get_term(ctx, term, taxonomy)?;
    let object_ids: Vec<u64> = db
        .get_col(&format!("SELECT object_id FROM {} WHERE term_taxonomy_id = ?", db.term_relationships()), (tt_id,))?
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    for oid in &object_ids {
        let Some(def) = default else {
            let _ = wp_remove_object_terms(ctx, *oid, &[json!(term)], taxonomy)?;
            continue;
        };
        let terms = match wp_get_object_terms(ctx, &[*oid], &[taxonomy], &json!({"fields": "ids", "orderby": "none"}))? {
            Ok(TermsResult::Ids(ids)) => ids,
            _ => vec![],
        };
        let mut new_terms: Vec<u64> = if terms.len() == 1 {
            vec![def]
        } else {
            let mut t: Vec<u64> = terms.into_iter().filter(|t| *t != term).collect();
            if force_default == Some(true) {
                t.push(def);
            }
            t
        };
        new_terms.dedup();
        let vals: Vec<Value> = new_terms.iter().map(|t| json!(t)).collect();
        let _ = wp_set_object_terms(ctx, *oid, &vals, taxonomy, false)?;
    }
    if let Some(t) = crate::taxonomies::get_taxonomy(ctx, taxonomy) {
        for ot in &t.object_type {
            clean_object_term_cache(ctx, &object_ids, ot);
        }
    }
    let mids: Vec<u64> = db
        .get_col(&format!("SELECT meta_id FROM {} WHERE term_id = ? ", db.termmeta()), (term,))?
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    for mid in mids {
        crate::meta::delete_metadata_by_mid(ctx, "term", mid)?;
    }
    do_action(ctx, "delete_term_taxonomy", &[json!(tt_id)]);
    db.delete(&db.term_taxonomy(), &[("term_taxonomy_id", DbValue::from(tt_id))])?;
    do_action(ctx, "deleted_term_taxonomy", &[json!(tt_id)]);
    let remaining = db.get_var(&format!("SELECT COUNT(*) FROM {} WHERE term_id = ?", db.term_taxonomy()), (term,))?;
    if remaining.map(|s| rf_core::php::intval(&s)).unwrap_or(0) == 0 {
        db.delete(&db.terms(), &[("term_id", DbValue::from(term))])?;
    }
    clean_term_cache(ctx, &[term], taxonomy, true)?;
    let dt = deleted_term.as_ref().map(term_to_value).unwrap_or(Value::Null);
    do_action(ctx, "delete_term", &[json!(term), json!(tt_id), json!(taxonomy), dt.clone(), json!(object_ids)]);
    do_action(ctx, &format!("delete_{taxonomy}"), &[json!(term), json!(tt_id), dt, json!(object_ids)]);
    Ok(Ok(true))
}

/// `wp_delete_category( $cat_id )`.
pub fn wp_delete_category(ctx: &Ctx, cat_id: u64) -> RfResult<Result<bool, WpError>> {
    wp_delete_term(ctx, cat_id, "category", &json!({}))
}

// ---------------------------------------------------------------------------------------
// Object terms
// ---------------------------------------------------------------------------------------

/// `wp_get_object_terms( $object_ids, $taxonomies, $args )`.
pub fn wp_get_object_terms(ctx: &Ctx, object_ids: &[u64], taxonomies: &[&str], args: &Value) -> RfResult<Result<TermsResult, WpError>> {
    if object_ids.is_empty() || taxonomies.is_empty() {
        return Ok(Ok(TermsResult::Terms(vec![])));
    }
    for t in taxonomies {
        if !crate::taxonomies::taxonomy_exists(ctx, t) {
            return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
        }
    }
    let mut a: Map<String, Value> = Map::new();
    a.insert("update_term_meta_cache".into(), json!(false));
    for (k, v) in obj(args) {
        a.insert(k, v);
    }
    let a = apply_filters(ctx, "wp_get_object_terms_args", Value::Object(a), &[json!(object_ids), json!(taxonomies)]);
    let mut a = obj(&a);
    let mut remaining: Vec<String> = taxonomies.iter().map(|s| s.to_string()).collect();
    let mut terms = TermsResult::empty_for(a.get("fields").map(vs).as_deref().unwrap_or("all"));
    if remaining.len() > 1 {
        let mut keep = Vec::new();
        for tax in &remaining {
            let t = crate::taxonomies::get_taxonomy(ctx, tax);
            let targs = t.as_ref().and_then(|t| t.props.get("args")).and_then(Value::as_object).cloned();
            match targs {
                Some(targs) => {
                    let mut merged = a.clone();
                    for (k, v) in targs {
                        merged.insert(k, v);
                    }
                    if merged != a {
                        if let Ok(r) = wp_get_object_terms(ctx, object_ids, &[tax.as_str()], &Value::Object(merged))? {
                            terms.merge(r);
                        }
                        continue;
                    }
                    keep.push(tax.clone());
                }
                None => keep.push(tax.clone()),
            }
        }
        remaining = keep;
    } else if let Some(targs) = crate::taxonomies::get_taxonomy(ctx, &remaining[0]).and_then(|t| t.props.get("args").and_then(Value::as_object).cloned()) {
        for (k, v) in targs {
            a.insert(k, v);
        }
    }
    a.insert("taxonomy".into(), json!(remaining));
    a.insert("object_ids".into(), json!(object_ids));
    if !remaining.is_empty() {
        match get_terms(ctx, &Value::Object(a.clone()))? {
            Ok(r) => terms.merge(r),
            Err(e) => return Ok(Err(e)),
        }
    }
    let tv = terms.to_value();
    let tv = apply_filters(ctx, "get_object_terms", tv.clone(), &[json!(object_ids), json!(remaining), Value::Object(a.clone())]);
    let ids_s = object_ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let tax_s = format!("'{}'", remaining.iter().map(|t| crate::users::util::esc_sql(t)).collect::<Vec<_>>().join("', '"));
    let tv2 = apply_filters(ctx, "wp_get_object_terms", tv.clone(), &[json!(ids_s), json!(tax_s), Value::Object(a.clone())]);
    if tv2 != terms.to_value()
        && let Some(r) = TermsResult::from_value(&tv2, a.get("fields").map(vs).as_deref().unwrap_or("all")) {
            terms = r;
        }
    Ok(Ok(terms))
}

/// `wp_get_object_terms()` for one object and taxonomy, as term objects.
pub fn wp_get_object_terms_list(ctx: &Ctx, object_id: u64, taxonomy: &str, args: &Value) -> RfResult<Vec<Term>> {
    Ok(match wp_get_object_terms(ctx, &[object_id], &[taxonomy], args)? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    })
}

/// `term_exists()` for `wp_set_object_terms` / `wp_remove_object_terms` values.
fn term_info(ctx: &Ctx, term: &Value, taxonomy: &str) -> RfResult<Option<TermExists>> {
    term_exists(ctx, term, taxonomy, None)
}

/// `wp_set_object_terms( $object_id, $terms, $taxonomy, $append )` → term_taxonomy IDs.
/// Terms are ints (IDs) or strings (slug/name; created when missing).
pub fn wp_set_object_terms(ctx: &Ctx, object_id: u64, terms: &[Value], taxonomy: &str, append: bool) -> RfResult<Result<Vec<u64>, WpError>> {
    if !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let old_tt_ids: Vec<u64> = if !append {
        match wp_get_object_terms(ctx, &[object_id], &[taxonomy], &json!({"fields": "tt_ids", "orderby": "none", "update_term_meta_cache": false}))? {
            Ok(TermsResult::Ids(i)) => i,
            _ => vec![],
        }
    } else {
        vec![]
    };
    let db = ctx.db();
    let mut tt_ids: Vec<u64> = Vec::new();
    let mut new_tt_ids: Vec<u64> = Vec::new();
    for term in terms {
        if rf_core::php::to_php_string(term).trim().is_empty() {
            continue;
        }
        let info = match term_info(ctx, term, taxonomy)? {
            Some(i) => i,
            None => {
                if matches!(term, Value::Number(_)) {
                    continue;
                }
                match wp_insert_term_value_unslashed(ctx, term, taxonomy, &json!({}))? {
                    Ok((tid, ttid)) => TermExists { term_id: tid, term_taxonomy_id: ttid },
                    Err(e) => return Ok(Err(e)),
                }
            }
        };
        let tt_id = info.term_taxonomy_id;
        tt_ids.push(tt_id);
        let exists = db.get_var(
            &format!("SELECT term_taxonomy_id FROM {} WHERE object_id = ? AND term_taxonomy_id = ?", db.term_relationships()),
            (object_id, tt_id),
        )?;
        if exists.is_some_and(|s| truthy(&json!(s))) {
            continue;
        }
        do_action(ctx, "add_term_relationship", &[json!(object_id), json!(tt_id), json!(taxonomy)]);
        db.insert(&db.term_relationships(), &[("object_id", DbValue::from(object_id)), ("term_taxonomy_id", DbValue::from(tt_id))])?;
        do_action(ctx, "added_term_relationship", &[json!(object_id), json!(tt_id), json!(taxonomy)]);
        new_tt_ids.push(tt_id);
    }
    if !new_tt_ids.is_empty() {
        wp_update_term_count(ctx, &new_tt_ids, taxonomy, false)?;
    }
    if !append {
        let delete: Vec<u64> = old_tt_ids.iter().copied().filter(|t| !tt_ids.contains(t)).collect();
        if !delete.is_empty() {
            let in_ = format!("'{}'", delete.iter().map(u64::to_string).collect::<Vec<_>>().join("', '"));
            let del_ids: Vec<Value> = db
                .get_col(&format!("SELECT tt.term_id FROM {} AS tt WHERE tt.taxonomy = ? AND tt.term_taxonomy_id IN ({in_})", db.term_taxonomy()), (taxonomy,))?
                .iter()
                .map(|s| json!(rf_core::php::intval(s)))
                .collect();
            if let Err(e) = wp_remove_object_terms(ctx, object_id, &del_ids, taxonomy)? {
                return Ok(Err(e));
            }
        }
    }
    let t = crate::taxonomies::get_taxonomy(ctx, taxonomy);
    if !append && t.as_ref().is_some_and(|t| t.sort == Some(true)) {
        let final_tt: Vec<u64> = match wp_get_object_terms(ctx, &[object_id], &[taxonomy], &json!({"fields": "tt_ids", "update_term_meta_cache": false}))? {
            Ok(TermsResult::Ids(i)) => i,
            _ => vec![],
        };
        let mut values = Vec::new();
        let mut order = 0;
        for tt in &tt_ids {
            if final_tt.contains(tt) {
                order += 1;
                values.push(format!("({object_id}, {tt}, {order})"));
            }
        }
        if !values.is_empty() {
            let sql = format!(
                "INSERT INTO {} (object_id, term_taxonomy_id, term_order) VALUES {} ON DUPLICATE KEY UPDATE term_order = VALUES(term_order)",
                db.term_relationships(),
                values.join(",")
            );
            if let Err(e) = db.query(&sql, ()) {
                return Ok(Err(WpError::with_data("db_insert_error", "Could not insert term relationship into the database.", json!(e.to_string()))));
            }
        }
    }
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &format!("{taxonomy}_relationships"));
    wp_cache_set_terms_last_changed(ctx);
    do_action(ctx, "set_object_terms", &[json!(object_id), json!(terms), json!(tt_ids), json!(taxonomy), json!(append), json!(old_tt_ids)]);
    Ok(Ok(tt_ids))
}

/// `wp_add_object_terms( $object_id, $terms, $taxonomy )`.
pub fn wp_add_object_terms(ctx: &Ctx, object_id: u64, terms: &[Value], taxonomy: &str) -> RfResult<Result<Vec<u64>, WpError>> {
    wp_set_object_terms(ctx, object_id, terms, taxonomy, true)
}

/// `wp_remove_object_terms( $object_id, $terms, $taxonomy )`.
pub fn wp_remove_object_terms(ctx: &Ctx, object_id: u64, terms: &[Value], taxonomy: &str) -> RfResult<Result<bool, WpError>> {
    if !crate::taxonomies::taxonomy_exists(ctx, taxonomy) {
        return Ok(Err(WpError::new("invalid_taxonomy", "Invalid taxonomy.")));
    }
    let mut tt_ids: Vec<u64> = Vec::new();
    for term in terms {
        if rf_core::php::to_php_string(term).trim().is_empty() {
            continue;
        }
        match term_info(ctx, term, taxonomy)? {
            Some(i) => tt_ids.push(i.term_taxonomy_id),
            None => {
                if matches!(term, Value::Number(_)) {
                    continue;
                }
                tt_ids.push(0);
            }
        }
    }
    if tt_ids.is_empty() {
        return Ok(Ok(false));
    }
    let db = ctx.db();
    let in_ = format!("'{}'", tt_ids.iter().map(|t| if *t == 0 { String::new() } else { t.to_string() }).collect::<Vec<_>>().join("', '"));
    do_action(ctx, "delete_term_relationships", &[json!(object_id), json!(tt_ids), json!(taxonomy)]);
    let deleted = db.query(&format!("DELETE FROM {} WHERE object_id = {object_id} AND term_taxonomy_id IN ({in_})", db.term_relationships()), ())?;
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &format!("{taxonomy}_relationships"));
    wp_cache_set_terms_last_changed(ctx);
    do_action(ctx, "deleted_term_relationships", &[json!(object_id), json!(tt_ids), json!(taxonomy)]);
    let real: Vec<u64> = tt_ids.iter().copied().filter(|t| *t > 0).collect();
    wp_update_term_count(ctx, &real, taxonomy, false)?;
    Ok(Ok(deleted > 0))
}

/// `wp_delete_object_term_relationships( $object_id, $taxonomies )`.
pub fn wp_delete_object_term_relationships(ctx: &Ctx, object_id: u64, taxonomies: &[String]) -> RfResult<()> {
    for tax in taxonomies {
        let ids = match wp_get_object_terms(ctx, &[object_id], &[tax.as_str()], &json!({"fields": "ids"}))? {
            Ok(TermsResult::Ids(i)) => i,
            _ => continue,
        };
        let vals: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
        let _ = wp_remove_object_terms(ctx, object_id, &vals, tax)?;
    }
    Ok(())
}

/// `is_object_in_term( $object_id, $taxonomy, $terms )`: terms are ints (IDs) or strings
/// (IDs, names or slugs); an empty list means "any term".
pub fn is_object_in_term(ctx: &Ctx, object_id: u64, taxonomy: &str, terms: &[Value]) -> RfResult<Result<bool, WpError>> {
    if object_id == 0 {
        return Ok(Err(WpError::new("invalid_object", "Invalid object ID.")));
    }
    let object_terms = match get_object_term_cache(ctx, object_id, taxonomy)? {
        Some(t) => t,
        None => {
            let t = match wp_get_object_terms(ctx, &[object_id], &[taxonomy], &json!({"update_term_meta_cache": false}))? {
                Ok(TermsResult::Terms(t)) => t,
                Ok(_) => vec![],
                Err(e) => return Ok(Err(e)),
            };
            let ids: Vec<u64> = t.iter().map(|x| x.term_id).collect();
            ctx.cache.borrow_mut().set(&object_id.to_string(), json!(ids), &format!("{taxonomy}_relationships"));
            t
        }
    };
    if object_terms.is_empty() {
        return Ok(Ok(false));
    }
    if terms.is_empty() {
        return Ok(Ok(true));
    }
    let ints: Vec<i64> = terms.iter().filter(|t| t.is_i64() || t.is_u64()).map(value_intval).collect();
    let strs: Vec<String> = terms.iter().filter(|t| !(t.is_i64() || t.is_u64())).map(vs).collect();
    for ot in &object_terms {
        if ints.contains(&(ot.term_id as i64)) {
            return Ok(Ok(true));
        }
        if !strs.is_empty() {
            let numeric: Vec<i64> = strs.iter().filter(|s| is_numeric(s)).map(|s| rf_core::php::intval(s)).collect();
            if numeric.contains(&(ot.term_id as i64)) || strs.contains(&ot.name) || strs.contains(&ot.slug) {
                return Ok(Ok(true));
            }
        }
    }
    Ok(Ok(false))
}

// ---------------------------------------------------------------------------------------
// Counting
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct DeferState {
    defer: bool,
    deferred: IndexMap<String, Vec<u64>>,
}

/// `wp_defer_term_counting( $defer )`.
pub fn wp_defer_term_counting(ctx: &Ctx, defer: Option<bool>) -> RfResult<bool> {
    if let Some(d) = defer {
        ctx.st::<DeferState>().borrow_mut().defer = d;
        if !d {
            wp_update_term_count(ctx, &[], "", true)?;
        }
    }
    Ok(ctx.st::<DeferState>().borrow().defer)
}

/// `wp_update_term_count( $terms, $taxonomy, $do_deferred )` (term_taxonomy IDs).
pub fn wp_update_term_count(ctx: &Ctx, tt_ids: &[u64], taxonomy: &str, do_deferred: bool) -> RfResult<bool> {
    if do_deferred {
        let deferred = std::mem::take(&mut ctx.st::<DeferState>().borrow_mut().deferred);
        for (tax, ids) in deferred {
            wp_update_term_count_now(ctx, &ids, &tax)?;
        }
    }
    if tt_ids.is_empty() {
        return Ok(false);
    }
    let st = ctx.st::<DeferState>();
    if st.borrow().defer {
        let mut s = st.borrow_mut();
        let e = s.deferred.entry(taxonomy.to_string()).or_default();
        for t in tt_ids {
            if !e.contains(t) {
                e.push(*t);
            }
        }
        return Ok(true);
    }
    wp_update_term_count_now(ctx, tt_ids, taxonomy)
}

/// `wp_update_term_count_now( $terms, $taxonomy )`. A custom `update_count_callback` other
/// than the two core ones is dispatched through the `rf_update_count_callback` filter
/// (return `true` when handled).
pub fn wp_update_term_count_now(ctx: &Ctx, tt_ids: &[u64], taxonomy: &str) -> RfResult<bool> {
    let Some(tax) = crate::taxonomies::get_taxonomy(ctx, taxonomy) else {
        return Ok(true);
    };
    let cb = tax.update_count_callback.clone();
    let mut handled = false;
    match cb.as_str() {
        "" => {}
        "_update_post_term_count" => {
            _update_post_term_count(ctx, tt_ids, &tax)?;
            handled = true;
        }
        "_update_generic_term_count" => {
            _update_generic_term_count(ctx, tt_ids, &tax)?;
            handled = true;
        }
        other => {
            handled = truthy(&apply_filters(ctx, "rf_update_count_callback", json!(false), &[json!(other), json!(tt_ids), json!(taxonomy)]));
        }
    }
    if !handled {
        let ots: Vec<String> = tax.object_type.iter().map(|o| o.split(':').next().unwrap_or("").to_string()).collect();
        let all_post_types = ots.iter().all(|o| crate::post_types::get_post_type_object(ctx, o).is_some());
        if all_post_types {
            _update_post_term_count(ctx, tt_ids, &tax)?;
        } else {
            _update_generic_term_count(ctx, tt_ids, &tax)?;
        }
    }
    clean_term_cache(ctx, tt_ids, "", false)?;
    Ok(true)
}

/// `_update_post_term_count( $terms, $taxonomy )`.
pub fn _update_post_term_count(ctx: &Ctx, tt_ids: &[u64], tax: &crate::types::Taxonomy) -> RfResult<()> {
    let mut object_types: Vec<String> = Vec::new();
    for o in &tax.object_type {
        let o = o.split(':').next().unwrap_or("").to_string();
        if !object_types.contains(&o) {
            object_types.push(o);
        }
    }
    let check_attachments = if let Some(pos) = object_types.iter().position(|o| o == "attachment") {
        object_types.remove(pos);
        true
    } else {
        false
    };
    let object_types: Vec<String> = object_types
        .into_iter()
        .filter(|o| crate::post_types::get_post_type_object(ctx, o).is_some())
        .map(|o| crate::users::util::esc_sql(&o))
        .collect();
    let statuses = apply_filters(ctx, "update_post_term_count_statuses", json!(["publish"]), &[crate::taxonomies::taxonomy_to_value(tax)]);
    let statuses: Vec<String> = crate::users::util::as_str_list(&statuses).iter().map(|s| crate::users::util::esc_sql(s)).collect();
    let st = statuses.join("', '");
    let db = ctx.db();
    let (tr, posts) = (db.term_relationships(), db.posts());
    for tt in tt_ids {
        let mut count: i64 = 0;
        if check_attachments {
            let sql = format!(
                "SELECT COUNT(*) FROM {tr}, {posts} p1 WHERE p1.ID = {tr}.object_id AND ( post_status IN ('{st}') OR ( post_status = 'inherit' AND post_parent > 0 AND ( SELECT post_status FROM {posts} WHERE ID = p1.post_parent ) IN ('{st}') ) ) AND post_type = 'attachment' AND term_taxonomy_id = {tt}"
            );
            count += db.get_var(&sql, ())?.map(|s| rf_core::php::intval(&s)).unwrap_or(0);
        }
        if !object_types.is_empty() {
            let sql = format!(
                "SELECT COUNT(*) FROM {tr}, {posts} WHERE {posts}.ID = {tr}.object_id AND post_status IN ('{st}') AND post_type IN ('{}') AND term_taxonomy_id = {tt}",
                object_types.join("', '")
            );
            count += db.get_var(&sql, ())?.map(|s| rf_core::php::intval(&s)).unwrap_or(0);
        }
        do_action(ctx, "update_term_count", &[json!(tt), json!(tax.name), json!(count)]);
        do_action(ctx, "edit_term_taxonomy", &[json!(tt), json!(tax.name), json!([])]);
        db.update(&db.term_taxonomy(), &[("count", DbValue::from(count))], &[("term_taxonomy_id", DbValue::from(*tt))])?;
        do_action(ctx, "edited_term_taxonomy", &[json!(tt), json!(tax.name), json!([])]);
    }
    Ok(())
}

/// `_update_generic_term_count( $terms, $taxonomy )`.
pub fn _update_generic_term_count(ctx: &Ctx, tt_ids: &[u64], tax: &crate::types::Taxonomy) -> RfResult<()> {
    let db = ctx.db();
    for tt in tt_ids {
        let count = db
            .get_var(&format!("SELECT COUNT(*) FROM {} WHERE term_taxonomy_id = ?", db.term_relationships()), (*tt,))?
            .unwrap_or_else(|| "0".into());
        do_action(ctx, "update_term_count", &[json!(tt), json!(tax.name), json!(count)]);
        do_action(ctx, "edit_term_taxonomy", &[json!(tt), json!(tax.name), json!([])]);
        db.update(&db.term_taxonomy(), &[("count", DbValue::from(rf_core::php::intval(&count)))], &[("term_taxonomy_id", DbValue::from(*tt))])?;
        do_action(ctx, "edited_term_taxonomy", &[json!(tt), json!(tax.name), json!([])]);
    }
    Ok(())
}

/// `_update_term_count_on_transition_post_status( $new_status, $old_status, $post )`.
pub fn _update_term_count_on_transition_post_status(ctx: &Ctx, new_status: &str, old_status: &str, post: &Post) -> RfResult<()> {
    if new_status == old_status {
        return Ok(());
    }
    for tax in crate::taxonomies::get_object_taxonomies_objects(ctx, &[post.post_type.as_str()]) {
        let counted = apply_filters(ctx, "update_post_term_count_statuses", json!(["publish"]), &[crate::taxonomies::taxonomy_to_value(&tax)]);
        let counted = crate::users::util::as_str_list(&counted);
        let (o, n) = (counted.iter().any(|s| s == old_status), counted.iter().any(|s| s == new_status));
        if (!o && !n) || (o && n) {
            continue;
        }
        let tt = match wp_get_object_terms(ctx, &[post.id], &[tax.name.as_str()], &json!({"fields": "tt_ids"}))? {
            Ok(TermsResult::Ids(i)) => i,
            _ => vec![],
        };
        wp_update_term_count(ctx, &tt, &tax.name, false)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Post terms (post.php / category-template.php)
// ---------------------------------------------------------------------------------------

/// `get_the_terms( $post, $taxonomy )`: `None` = PHP `false` (no post / no terms).
pub fn get_the_terms(ctx: &Ctx, post_id: u64, taxonomy: &str) -> RfResult<Result<Option<Vec<Term>>, WpError>> {
    let Some(post) = crate::posts::get_post(ctx, post_id)? else {
        return Ok(Ok(None));
    };
    let terms = match get_object_term_cache(ctx, post.id, taxonomy)? {
        Some(t) => Ok(t),
        None => match wp_get_object_terms(ctx, &[post.id], &[taxonomy], &json!({}))? {
            Ok(r) => {
                let t = match r {
                    TermsResult::Terms(t) => t,
                    _ => vec![],
                };
                let ids: Vec<u64> = t.iter().map(|x| x.term_id).collect();
                ctx.cache.borrow_mut().add(&post.id.to_string(), json!(ids), &format!("{taxonomy}_relationships"));
                Ok(t)
            }
            Err(e) => Err(e),
        },
    };
    let tv = match &terms {
        Ok(t) => Value::Array(t.iter().map(term_to_value).collect()),
        Err(_) => Value::Bool(false),
    };
    let filtered = apply_filters(ctx, "get_the_terms", tv.clone(), &[json!(post.id), json!(taxonomy)]);
    let terms = if filtered != tv {
        if let Some(e) = wp_error_from_value(&filtered) {
            return Ok(Err(e));
        }
        Ok(as_list(&filtered).iter().filter_map(term_from_value).collect::<Vec<_>>())
    } else {
        terms
    };
    match terms {
        Err(e) => Ok(Err(e)),
        Ok(t) if t.is_empty() => Ok(Ok(None)),
        Ok(t) => Ok(Ok(Some(t))),
    }
}

/// `has_term( $term, $taxonomy, $post )`.
pub fn has_term(ctx: &Ctx, terms: &[Value], taxonomy: &str, post_id: u64) -> RfResult<bool> {
    let Some(post) = crate::posts::get_post(ctx, post_id)? else { return Ok(false) };
    Ok(is_object_in_term(ctx, post.id, taxonomy, terms)?.unwrap_or(false))
}

/// `has_category( $category, $post )`.
pub fn has_category(ctx: &Ctx, terms: &[Value], post_id: u64) -> RfResult<bool> {
    has_term(ctx, terms, "category", post_id)
}

/// `has_tag( $tag, $post )`.
pub fn has_tag(ctx: &Ctx, terms: &[Value], post_id: u64) -> RfResult<bool> {
    has_term(ctx, terms, "post_tag", post_id)
}

/// `get_the_category( $post_id )` (filtered by `get_the_categories`; use
/// [`category_to_value`] for the compat properties).
pub fn get_the_category(ctx: &Ctx, post_id: u64) -> RfResult<Vec<Term>> {
    let cats = get_the_terms(ctx, post_id, "category")?.ok().flatten().unwrap_or_default();
    let v = Value::Array(cats.iter().map(category_to_value).collect());
    let f = apply_filters(ctx, "get_the_categories", v.clone(), &[json!(post_id)]);
    if f == v {
        return Ok(cats);
    }
    Ok(as_list(&f).iter().filter_map(term_from_value).collect())
}

/// `get_the_tags( $post )`.
pub fn get_the_tags(ctx: &Ctx, post_id: u64) -> RfResult<Option<Vec<Term>>> {
    let tags = get_the_terms(ctx, post_id, "post_tag")?.ok().flatten();
    let v = match &tags {
        Some(t) => Value::Array(t.iter().map(term_to_value).collect()),
        None => Value::Bool(false),
    };
    let f = apply_filters(ctx, "get_the_tags", v.clone(), &[]);
    if f == v {
        return Ok(tags);
    }
    let l: Vec<Term> = as_list(&f).iter().filter_map(term_from_value).collect();
    Ok(if l.is_empty() { None } else { Some(l) })
}

/// `wp_get_post_terms( $post_id, $taxonomy, $args )` (default `fields => all`).
pub fn wp_get_post_terms(ctx: &Ctx, post_id: u64, taxonomy: &str, args: &Value) -> RfResult<Result<TermsResult, WpError>> {
    let mut a = obj(args);
    if !a.contains_key("fields") {
        a.insert("fields".into(), json!("all"));
    }
    wp_get_object_terms(ctx, &[post_id], &[taxonomy], &Value::Object(a))
}

/// `wp_get_post_categories( $post_id, $args )` (default `fields => ids`).
pub fn wp_get_post_categories(ctx: &Ctx, post_id: u64, args: &Value) -> RfResult<Result<TermsResult, WpError>> {
    let mut a = obj(args);
    if !a.contains_key("fields") {
        a.insert("fields".into(), json!("ids"));
    }
    wp_get_object_terms(ctx, &[post_id], &["category"], &Value::Object(a))
}

/// `wp_get_post_tags( $post_id, $args )`.
pub fn wp_get_post_tags(ctx: &Ctx, post_id: u64, args: &Value) -> RfResult<Result<TermsResult, WpError>> {
    wp_get_post_terms(ctx, post_id, "post_tag", args)
}

/// `wp_set_post_terms( $post_id, $terms, $taxonomy, $append )`: `terms` is a list or a
/// comma-separated string. `Ok(Ok(None))` = PHP `false` (no post ID).
pub fn wp_set_post_terms(ctx: &Ctx, post_id: u64, terms: &Value, taxonomy: &str, append: bool) -> RfResult<Result<Option<Vec<u64>>, WpError>> {
    if post_id == 0 {
        return Ok(Ok(None));
    }
    let mut list: Vec<Value> = if !truthy(terms) {
        vec![]
    } else if terms.is_array() || terms.is_object() {
        as_list(terms)
    } else {
        let s = rf_core::php::to_php_string(terms);
        s.trim_matches(|c| " \n\t\r\0\x0B,".contains(c)).split(',').map(|p| json!(p)).collect()
    };
    if crate::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        let mut ids: Vec<i64> = Vec::new();
        for v in &list {
            let i = value_intval(v);
            if !ids.contains(&i) {
                ids.push(i);
            }
        }
        list = ids.into_iter().map(|i| json!(i)).collect();
    }
    Ok(wp_set_object_terms(ctx, post_id, &list, taxonomy, append)?.map(Some))
}

/// `wp_set_post_tags( $post_id, $tags, $append )`.
pub fn wp_set_post_tags(ctx: &Ctx, post_id: u64, tags: &Value, append: bool) -> RfResult<Result<Option<Vec<u64>>, WpError>> {
    wp_set_post_terms(ctx, post_id, tags, "post_tag", append)
}

/// `wp_set_post_categories( $post_id, $post_categories, $append )`. `Ok(Ok(None))` is the
/// PHP `true` early return (a single empty string) or `false` (no post ID).
pub fn wp_set_post_categories(ctx: &Ctx, post_id: u64, cats: &[Value], append: bool) -> RfResult<Result<Option<Vec<u64>>, WpError>> {
    let post = crate::posts::get_post(ctx, post_id)?;
    let post_type = post.as_ref().map(|p| p.post_type.clone()).unwrap_or_default();
    let post_status = match &post {
        Some(p) => crate::posts::get_post_status_of(ctx, p)?,
        None => String::new(),
    };
    let mut append = append;
    let cats: Vec<Value> = if cats.is_empty() {
        let types = apply_filters(ctx, "default_category_post_types", json!([]), &[]);
        let mut types = crate::users::util::as_str_list(&types);
        types.push("post".into());
        if types.contains(&post_type) && crate::taxonomies::is_object_in_taxonomy(ctx, &post_type, "category") && post_status != "auto-draft" {
            append = false;
            vec![get_option(ctx, "default_category")]
        } else {
            vec![]
        }
    } else if cats.len() == 1 && cats[0] == json!("") {
        return Ok(Ok(None));
    } else {
        cats.to_vec()
    };
    wp_set_post_terms(ctx, post_id, &Value::Array(cats), "category", append)
}

// ---------------------------------------------------------------------------------------
// category.php
// ---------------------------------------------------------------------------------------

/// `get_categories( $args )` (use [`category_to_value`] for the compat properties).
pub fn get_categories(ctx: &Ctx, args: &Value) -> RfResult<Vec<Term>> {
    let mut a = obj(args);
    if !a.contains_key("taxonomy") {
        a.insert("taxonomy".into(), json!("category"));
    }
    let t = apply_filters(ctx, "get_categories_taxonomy", a["taxonomy"].clone(), &[Value::Object(a.clone())]);
    a.insert("taxonomy".into(), t);
    if a.get("type").and_then(Value::as_str) == Some("link") {
        a.insert("taxonomy".into(), json!("link_category"));
    }
    Ok(match get_terms(ctx, &Value::Object(a))? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    })
}

/// `get_category( $category )`.
pub fn get_category(ctx: &Ctx, id: u64) -> RfResult<Option<Term>> {
    get_term(ctx, id, "category")
}

/// `get_category_by_path( $category_path, $full_match )`.
pub fn get_category_by_path(ctx: &Ctx, category_path: &str, full_match: bool) -> RfResult<Option<Term>> {
    let decoded = rf_core::util::urldecode(category_path);
    let mut p = rf_core::util::rawurlencode(&decoded);
    p = p.replace("%2F", "/").replace("%20", " ");
    let paths = format!("/{}", p.trim_matches('/'));
    let base = paths.rsplit('/').next().unwrap_or("");
    let leaf = sanitize_title(ctx, base, "", "save");
    let mut full_path = String::new();
    for dir in paths.split('/') {
        if !dir.is_empty() {
            full_path.push('/');
        }
        full_path.push_str(&sanitize_title(ctx, dir, "", "save"));
    }
    let cats = match get_terms(ctx, &json!({"taxonomy": "category", "get": "all", "slug": leaf}))? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    };
    if cats.is_empty() {
        return Ok(None);
    }
    for c in &cats {
        let mut path = format!("/{leaf}");
        let mut cur = c.clone();
        let mut guard = 0;
        while cur.parent != 0 && cur.parent != cur.term_id && guard < 1000 {
            guard += 1;
            let Some(n) = get_term(ctx, cur.parent, "category")? else { break };
            path = format!("/{}{path}", n.slug);
            cur = n;
        }
        if path == full_path {
            return get_term(ctx, c.term_id, "category");
        }
    }
    if !full_match {
        return get_term(ctx, cats[0].term_id, "category");
    }
    Ok(None)
}

/// `get_category_by_slug( $slug )`.
pub fn get_category_by_slug(ctx: &Ctx, slug: &str) -> RfResult<Option<Term>> {
    get_term_by(ctx, "slug", &json!(slug), "category")
}

/// `get_cat_ID( $cat_name )`.
#[allow(non_snake_case)]
pub fn get_cat_ID(ctx: &Ctx, cat_name: &str) -> RfResult<u64> {
    Ok(get_term_by(ctx, "name", &json!(cat_name), "category")?.map(|t| t.term_id).unwrap_or(0))
}

/// `get_cat_name( $cat_id )`.
pub fn get_cat_name(ctx: &Ctx, cat_id: u64) -> RfResult<String> {
    Ok(get_term(ctx, cat_id, "category")?.map(|t| t.name).unwrap_or_default())
}

/// `cat_is_ancestor_of( $cat1, $cat2 )`.
pub fn cat_is_ancestor_of(ctx: &Ctx, cat1: u64, cat2: u64) -> RfResult<bool> {
    term_is_ancestor_of(ctx, cat1, cat2, "category")
}

/// `get_tags( $args )`.
pub fn get_tags(ctx: &Ctx, args: &Value) -> RfResult<Vec<Term>> {
    let mut a = obj(args);
    if !a.contains_key("taxonomy") {
        a.insert("taxonomy".into(), json!("post_tag"));
    }
    let tags = match get_terms(ctx, &Value::Object(a.clone()))? {
        Ok(TermsResult::Terms(t)) => t,
        _ => vec![],
    };
    if tags.is_empty() {
        return Ok(tags);
    }
    let v = Value::Array(tags.iter().map(term_to_value).collect());
    let f = apply_filters(ctx, "get_tags", v.clone(), &[Value::Object(a)]);
    if f == v {
        return Ok(tags);
    }
    Ok(as_list(&f).iter().filter_map(term_from_value).collect())
}

/// `get_tag( $tag )`.
pub fn get_tag(ctx: &Ctx, id: u64) -> RfResult<Option<Term>> {
    get_term(ctx, id, "post_tag")
}

/// `clean_category_cache( $id )`.
pub fn clean_category_cache(ctx: &Ctx, id: u64) -> RfResult<()> {
    clean_term_cache(ctx, &[id], "category", true)
}

// ---------------------------------------------------------------------------------------
// Term meta
// ---------------------------------------------------------------------------------------

/// `add_term_meta( $term_id, $key, $value, $unique )`.
pub fn add_term_meta(ctx: &Ctx, term_id: u64, key: &str, value: Value, unique: bool) -> RfResult<Result<Option<u64>, WpError>> {
    if wp_term_is_shared(ctx, term_id)? {
        return Ok(Err(WpError::with_data(
            "ambiguous_term_id",
            "Term meta cannot be added to terms that are shared between taxonomies.",
            json!(term_id),
        )));
    }
    Ok(Ok(crate::meta::add_metadata(ctx, "term", term_id, key, value, unique)?))
}

/// `delete_term_meta( $term_id, $key, $value )`.
pub fn delete_term_meta(ctx: &Ctx, term_id: u64, key: &str, value: &Value) -> RfResult<bool> {
    crate::meta::delete_metadata(ctx, "term", term_id, key, value, false)
}

/// `get_term_meta( $term_id, $key, $single )`.
pub fn get_term_meta(ctx: &Ctx, term_id: u64, key: &str, single: bool) -> RfResult<Value> {
    crate::meta::get_metadata(ctx, "term", term_id, key, single)
}

/// `update_term_meta( $term_id, $key, $value, $prev_value )`.
pub fn update_term_meta(ctx: &Ctx, term_id: u64, key: &str, value: Value, prev: &Value) -> RfResult<Result<bool, WpError>> {
    if wp_term_is_shared(ctx, term_id)? {
        return Ok(Err(WpError::with_data(
            "ambiguous_term_id",
            "Term meta cannot be added to terms that are shared between taxonomies.",
            json!(term_id),
        )));
    }
    Ok(Ok(crate::meta::update_metadata(ctx, "term", term_id, key, value, prev)?))
}

/// `update_termmeta_cache( $term_ids )`.
pub fn update_termmeta_cache(ctx: &Ctx, term_ids: &[u64]) -> RfResult<()> {
    crate::meta::update_meta_cache(ctx, "term", term_ids)?;
    Ok(())
}

/// `has_term_meta( $term_id )`: rows of `meta_key`, `meta_value`, `meta_id`, `term_id`.
pub fn has_term_meta(ctx: &Ctx, term_id: u64) -> RfResult<Vec<Value>> {
    let db = ctx.db();
    let rows = db.get_results(
        &format!("SELECT meta_key, meta_value, meta_id, term_id FROM {} WHERE term_id = ? ORDER BY meta_key,meta_id", db.termmeta()),
        (term_id,),
    )?;
    Ok(rows.iter().map(|r| r.to_value()).collect())
}

// ---------------------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------------------

fn bridge_set_object_terms(ctx: &Ctx, object_id: u64, terms: &[Value], taxonomy: &str, append: bool) -> RfResult<Vec<u64>> {
    Ok(wp_set_object_terms(ctx, object_id, terms, taxonomy, append)?.unwrap_or_default())
}

fn bridge_update_term_count(ctx: &Ctx, tt_ids: &[u64], taxonomy: &str) -> RfResult<()> {
    wp_update_term_count(ctx, tt_ids, taxonomy, false)?;
    Ok(())
}

/// Default term hooks (default-filters.php) and the posts-layer bridge.
pub fn register(b: &mut AppBuilder) {
    for tag in ["added_term_meta", "updated_term_meta", "deleted_term_meta"] {
        b.hooks.add_action(tag, "wp_cache_set_terms_last_changed", 10, |ctx, _| wp_cache_set_terms_last_changed(ctx));
    }
    b.hooks.add_filter("wp_update_term_parent", "wp_check_term_hierarchy_for_loops", 10, |ctx, v, args| {
        let term_id = args.first().map(|x| value_intval(x).max(0) as u64).unwrap_or(0);
        let tax = args.get(1).map(vs).unwrap_or_default();
        let parent = value_intval(&v).max(0) as u64;
        match wp_check_term_hierarchy_for_loops(ctx, parent, term_id, &tax) {
            Ok(p) => json!(p),
            Err(e) => {
                tracing::error!("wp_check_term_hierarchy_for_loops: {e}");
                v
            }
        }
    });
    b.hooks.add_action("split_shared_term", "_wp_check_split_default_terms", 10, |ctx, args| {
        let g = |i: usize| args.get(i).map(|x| value_intval(x).max(0) as u64).unwrap_or(0);
        let tax = args.get(3).map(vs).unwrap_or_default();
        if let Err(e) = _wp_check_split_default_terms(ctx, g(0), g(1), &tax) {
            tracing::error!("_wp_check_split_default_terms: {e}");
        }
    });
    // wp-includes/default-filters.php: post-format term names.
    b.hooks.add_filter("get_post_format", "_post_format_get_term", 10, |ctx, v, _args| _post_format_get_term_ctx(ctx, v));
    b.hooks.add_filter("get_terms", "_post_format_get_terms", 10, |ctx, v, args| {
        _post_format_get_terms_ctx(ctx, v, args.first().unwrap_or(&Value::Null), args.get(1).unwrap_or(&Value::Null))
    });
    b.hooks.add_filter("wp_get_object_terms", "_post_format_wp_get_object_terms", 10, |ctx, v, _args| {
        _post_format_wp_get_object_terms_ctx(ctx, v)
    });
    let bridge = b.registry::<crate::posts::terms_bridge::TermsBridge>();
    bridge.set_object_terms = Some(bridge_set_object_terms);
    bridge.update_term_count = Some(bridge_update_term_count);
    bridge.delete_object_term_relationships = Some(wp_delete_object_term_relationships);
}

/// `get_post_format_string( str_replace( 'post-format-', '', $s ) )` (translated when a
/// request context is given).
fn post_format_label(ctx: Option<&Ctx>, s: &str) -> Value {
    let slug = s.replace("post-format-", "");
    match ctx {
        Some(ctx) => json!(crate::posts::formats::get_post_format_string_i18n(ctx, &slug)),
        None => json!(crate::posts::formats::get_post_format_string(&slug)),
    }
}

/// `$term->name = ...` for a `post_format` term object (`isset( $term->taxonomy )`).
fn post_format_rename_object(ctx: Option<&Ctx>, t: &mut Value) {
    let Some(o) = t.as_object_mut() else { return };
    if o.get("taxonomy").and_then(Value::as_str) != Some("post_format") {
        return;
    }
    let slug = o.get("slug").map(vs).unwrap_or_default();
    o.insert("name".into(), post_format_label(ctx, &slug));
}

/// Elements of `(array) $terms` that may be term objects (a lone object or scalar
/// casts to its properties / itself, none of which is a term).
fn php_array_values_mut(v: &mut Value) -> Vec<&mut Value> {
    match v {
        Value::Array(a) => a.iter_mut().collect(),
        Value::Object(o) if !o.contains_key("taxonomy") => o.values_mut().collect(),
        _ => vec![],
    }
}

/// `_post_format_get_term()` (the `get_post_format` filter), untranslated.
pub fn _post_format_get_term(term: Value) -> Value {
    post_format_get_term_impl(None, term)
}

/// `_post_format_get_term()` with translated names (the registered filter).
pub fn _post_format_get_term_ctx(ctx: &Ctx, term: Value) -> Value {
    post_format_get_term_impl(Some(ctx), term)
}

fn post_format_get_term_impl(ctx: Option<&Ctx>, mut term: Value) -> Value {
    if let Some(o) = term.as_object_mut()
        && let Some(slug) = o.get("slug").filter(|s| !s.is_null()).map(vs) {
            o.insert("name".into(), post_format_label(ctx, &slug));
        }
    term
}

/// `_post_format_get_terms()` (the `get_terms` filter), untranslated.
pub fn _post_format_get_terms(terms: Value, taxonomies: &Value, args: &Value) -> Value {
    post_format_get_terms_impl(None, terms, taxonomies, args)
}

/// `_post_format_get_terms()` with translated names (the registered filter).
pub fn _post_format_get_terms_ctx(ctx: &Ctx, terms: Value, taxonomies: &Value, args: &Value) -> Value {
    post_format_get_terms_impl(Some(ctx), terms, taxonomies, args)
}

fn post_format_get_terms_impl(ctx: Option<&Ctx>, mut terms: Value, taxonomies: &Value, args: &Value) -> Value {
    let has_pf = match taxonomies {
        Value::Array(a) => a.iter().any(|t| t.as_str() == Some("post_format")),
        Value::String(s) => s == "post_format",
        _ => false,
    };
    if !has_pf {
        return terms;
    }
    if args.get("fields").and_then(Value::as_str) == Some("names") {
        match &mut terms {
            Value::Array(a) => a.iter_mut().for_each(|n| *n = post_format_label(ctx, &vs(n))),
            Value::Object(o) => o.values_mut().for_each(|n| *n = post_format_label(ctx, &vs(n))),
            _ => {}
        }
    } else {
        for t in php_array_values_mut(&mut terms) {
            post_format_rename_object(ctx, t);
        }
    }
    terms
}

/// `_post_format_wp_get_object_terms()` (the `wp_get_object_terms` filter), untranslated.
pub fn _post_format_wp_get_object_terms(terms: Value) -> Value {
    post_format_wp_get_object_terms_impl(None, terms)
}

/// `_post_format_wp_get_object_terms()` with translated names (the registered filter).
pub fn _post_format_wp_get_object_terms_ctx(ctx: &Ctx, terms: Value) -> Value {
    post_format_wp_get_object_terms_impl(Some(ctx), terms)
}

fn post_format_wp_get_object_terms_impl(ctx: Option<&Ctx>, mut terms: Value) -> Value {
    for t in php_array_values_mut(&mut terms) {
        post_format_rename_object(ctx, t);
    }
    terms
}

/// Helper for tests / callers: a quoted SQL literal.
pub fn sql_quote(s: &str) -> String {
    q(s)
}
