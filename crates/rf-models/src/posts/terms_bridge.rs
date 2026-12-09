//! Term-relationship operations the posts layer needs (`wp_set_object_terms()`,
//! `wp_get_object_terms()` ids, `wp_update_term_count()`,
//! `wp_delete_object_term_relationships()`).
//!
//! The taxonomy module (people agent) can take these over at boot by installing a
//! [`TermsBridge`] registry; until then a direct-SQL fallback implements the WordPress
//! behaviour for the default case (existing terms by id / slug / name, new terms created,
//! `_update_post_term_count`).

use super::formatting::sanitize_title;
use crate::types::TaxonomyRegistry;
use rf_core::db::DbValue;
use rf_core::hooks::do_action;
use rf_core::php::{to_php_string, value_intval};
use rf_core::{Ctx, RfResult, Value, json};

/// Function-pointer overrides installed by the taxonomy/terms module.
#[derive(Default, Clone)]
pub struct TermsBridge {
    /// `wp_set_object_terms( $object_id, $terms, $taxonomy, $append )` → term_taxonomy ids.
    pub set_object_terms: Option<fn(&Ctx, u64, &[Value], &str, bool) -> RfResult<Vec<u64>>>,
    /// `wp_update_term_count( $tt_ids, $taxonomy )`.
    pub update_term_count: Option<fn(&Ctx, &[u64], &str) -> RfResult<()>>,
    /// `wp_delete_object_term_relationships( $object_id, $taxonomies )`.
    pub delete_object_term_relationships: Option<fn(&Ctx, u64, &[String]) -> RfResult<()>>,
}

fn bridge(ctx: &Ctx) -> TermsBridge {
    ctx.reg::<TermsBridge>().cloned().unwrap_or_default()
}

/// `wp_get_object_terms( $id, $tax, array( 'fields' => 'ids' ) )`.
pub fn get_object_term_ids(ctx: &Ctx, object_id: u64, taxonomy: &str) -> RfResult<Vec<u64>> {
    let db = ctx.db();
    let sql = format!(
        "SELECT tt.term_id FROM {} AS tt INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = ? AND tr.object_id = ? ORDER BY tt.term_id ASC",
        db.term_taxonomy(),
        db.term_relationships()
    );
    Ok(db.get_col(&sql, (taxonomy, object_id))?.iter().map(|s| rf_core::php::intval(s) as u64).collect())
}

/// `wp_get_object_terms( $id, $tax, array( 'fields' => 'tt_ids' ) )`.
pub fn get_object_tt_ids(ctx: &Ctx, object_id: u64, taxonomy: &str) -> RfResult<Vec<u64>> {
    let db = ctx.db();
    let sql = format!(
        "SELECT tr.term_taxonomy_id FROM {} AS tt INNER JOIN {} AS tr ON tr.term_taxonomy_id = tt.term_taxonomy_id WHERE tt.taxonomy = ? AND tr.object_id = ? ORDER BY tr.term_taxonomy_id ASC",
        db.term_taxonomy(),
        db.term_relationships()
    );
    Ok(db.get_col(&sql, (taxonomy, object_id))?.iter().map(|s| rf_core::php::intval(s) as u64).collect())
}

/// `term_exists()` + `wp_insert_term()` reduced: resolve a term (id, slug or name) to its
/// term_taxonomy_id, creating it when it is a name that does not exist yet.
fn resolve_or_create(ctx: &Ctx, term: &Value, taxonomy: &str) -> RfResult<Option<u64>> {
    let db = ctx.db();
    let (t, tt) = (db.terms(), db.term_taxonomy());
    let is_int = matches!(term, Value::Number(_));
    let s = to_php_string(term).trim().to_string();
    if s.is_empty() {
        return Ok(None);
    }
    if is_int {
        let id = value_intval(term);
        let r = db.get_var(&format!("SELECT term_taxonomy_id FROM {tt} WHERE term_id = ? AND taxonomy = ?"), (id, taxonomy))?;
        return Ok(r.map(|v| rf_core::php::intval(&v) as u64));
    }
    let slug = sanitize_title(ctx, &s, "", "save");
    let by_slug = db.get_var(
        &format!("SELECT tt.term_taxonomy_id FROM {t} AS t INNER JOIN {tt} AS tt ON t.term_id = tt.term_id WHERE t.slug = ? AND tt.taxonomy = ?"),
        (slug.as_str(), taxonomy),
    )?;
    if let Some(v) = by_slug {
        return Ok(Some(rf_core::php::intval(&v) as u64));
    }
    let by_name = db.get_var(
        &format!("SELECT tt.term_taxonomy_id FROM {t} AS t INNER JOIN {tt} AS tt ON t.term_id = tt.term_id WHERE t.name = ? AND tt.taxonomy = ?"),
        (s.as_str(), taxonomy),
    )?;
    if let Some(v) = by_name {
        return Ok(Some(rf_core::php::intval(&v) as u64));
    }
    // wp_insert_term( $term, $taxonomy ): unique slug among all terms.
    let mut unique = slug.clone();
    let mut n = 2;
    while db.get_var(&format!("SELECT term_id FROM {t} WHERE slug = ?"), (unique.as_str(),))?.is_some() {
        unique = format!("{slug}-{n}");
        n += 1;
    }
    let term_id = db.insert(
        &t,
        &[("name", DbValue::from(s.as_str())), ("slug", DbValue::from(unique.as_str())), ("term_group", DbValue::Int(0))],
    )?;
    let tt_id = db.insert(
        &tt,
        &[
            ("term_id", DbValue::from(term_id)),
            ("taxonomy", DbValue::from(taxonomy)),
            ("description", DbValue::from("")),
            ("parent", DbValue::Int(0)),
            ("count", DbValue::Int(0)),
        ],
    )?;
    super::wp_cache_set_last_changed(ctx, "terms");
    do_action(ctx, "created_term", &[json!(term_id), json!(tt_id), json!(taxonomy), json!({})]);
    Ok(Some(tt_id))
}

/// `wp_set_object_terms( $object_id, $terms, $taxonomy, $append )` — returns tt_ids.
pub fn set_object_terms(ctx: &Ctx, object_id: u64, terms: &[Value], taxonomy: &str, append: bool) -> RfResult<Vec<u64>> {
    if let Some(f) = bridge(ctx).set_object_terms {
        return f(ctx, object_id, terms, taxonomy, append);
    }
    if ctx.reg::<TaxonomyRegistry>().is_none_or(|r| !r.taxonomies.contains_key(taxonomy)) {
        return Ok(Vec::new());
    }
    let db = ctx.db();
    let tr = db.term_relationships();
    let old_tt_ids = get_object_tt_ids(ctx, object_id, taxonomy)?;
    let mut tt_ids: Vec<u64> = Vec::new();
    let mut new_tt_ids: Vec<u64> = Vec::new();
    for term in terms {
        let Some(tt_id) = resolve_or_create(ctx, term, taxonomy)? else { continue };
        if !tt_ids.contains(&tt_id) {
            tt_ids.push(tt_id);
        }
        if db
            .get_var(&format!("SELECT term_taxonomy_id FROM {tr} WHERE object_id = ? AND term_taxonomy_id = ?"), (object_id, tt_id))?
            .is_some()
        {
            continue;
        }
        do_action(ctx, "add_term_relationship", &[json!(object_id), json!(tt_id), json!(taxonomy)]);
        db.insert(
            &tr,
            &[("object_id", DbValue::from(object_id)), ("term_taxonomy_id", DbValue::from(tt_id)), ("term_order", DbValue::Int(0))],
        )?;
        do_action(ctx, "added_term_relationship", &[json!(object_id), json!(tt_id), json!(taxonomy)]);
        new_tt_ids.push(tt_id);
    }
    if !new_tt_ids.is_empty() {
        update_term_count(ctx, &new_tt_ids, taxonomy)?;
    }
    if !append {
        let delete: Vec<u64> = old_tt_ids.iter().copied().filter(|id| !tt_ids.contains(id)).collect();
        if !delete.is_empty() {
            do_action(ctx, "delete_term_relationships", &[json!(object_id), json!(delete), json!(taxonomy)]);
            let sql = format!(
                "DELETE FROM {tr} WHERE object_id = ? AND term_taxonomy_id IN ({})",
                rf_core::db::placeholders(delete.len())
            );
            let mut params: Vec<DbValue> = vec![DbValue::from(object_id)];
            params.extend(delete.iter().map(|d| DbValue::from(*d)));
            db.query(&sql, rf_core::db::DbParams::Positional(params))?;
            do_action(ctx, "deleted_term_relationships", &[json!(object_id), json!(delete), json!(taxonomy)]);
            update_term_count(ctx, &delete, taxonomy)?;
        }
    }
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &format!("{taxonomy}_relationships"));
    super::wp_cache_set_last_changed(ctx, "terms");
    do_action(
        ctx,
        "set_object_terms",
        &[json!(object_id), Value::Array(terms.to_vec()), json!(tt_ids), json!(taxonomy), json!(append), json!(old_tt_ids)],
    );
    Ok(tt_ids)
}

/// `wp_update_term_count_now( $tt_ids, $taxonomy )` with `_update_post_term_count()`.
pub fn update_term_count(ctx: &Ctx, tt_ids: &[u64], taxonomy: &str) -> RfResult<()> {
    if let Some(f) = bridge(ctx).update_term_count {
        return f(ctx, tt_ids, taxonomy);
    }
    if tt_ids.is_empty() {
        return Ok(());
    }
    let Some(tax) = ctx.reg::<TaxonomyRegistry>().and_then(|r| r.taxonomies.get(taxonomy)).cloned() else {
        return Ok(());
    };
    let db = ctx.db();
    let (posts, tr, ttt) = (db.posts(), db.term_relationships(), db.term_taxonomy());
    let mut object_types: Vec<String> = tax.object_type.iter().map(|t| t.split(':').next().unwrap_or("").to_string()).collect();
    object_types.dedup();
    let check_attachments = object_types.iter().any(|t| t == "attachment");
    if check_attachments {
        object_types.retain(|t| t != "attachment");
    }
    let statuses: Vec<String> = rf_core::hooks::apply_filters(ctx, "update_post_term_count_statuses", json!(["publish"]), &[json!(taxonomy)])
        .as_array()
        .map(|a| a.iter().map(to_php_string).collect())
        .unwrap_or_default();
    let esc = |v: &[String]| v.iter().map(|s| format!("'{}'", super::query::esc_sql(s))).collect::<Vec<_>>().join(", ");
    for &tt_id in tt_ids {
        let mut count: i64 = 0;
        if check_attachments && !statuses.is_empty() {
            let sql = format!(
                "SELECT COUNT(*) FROM {tr}, {posts} p1 WHERE p1.ID = {tr}.object_id AND ( post_status IN ({st}) OR ( post_status = 'inherit' AND post_parent > 0 AND ( SELECT post_status FROM {posts} WHERE ID = p1.post_parent ) IN ({st}) ) ) AND post_type = 'attachment' AND term_taxonomy_id = ?",
                st = esc(&statuses)
            );
            count += db.get_var(&sql, (tt_id,))?.map(|v| rf_core::php::intval(&v)).unwrap_or(0);
        }
        if !object_types.is_empty() && !statuses.is_empty() {
            let sql = format!(
                "SELECT COUNT(*) FROM {tr}, {posts} WHERE {posts}.ID = {tr}.object_id AND post_status IN ({}) AND post_type IN ({}) AND term_taxonomy_id = ?",
                esc(&statuses),
                esc(&object_types)
            );
            count += db.get_var(&sql, (tt_id,))?.map(|v| rf_core::php::intval(&v)).unwrap_or(0);
        }
        do_action(ctx, "edit_term_taxonomy", &[json!(tt_id), json!(taxonomy)]);
        db.update(&ttt, &[("count", DbValue::Int(count))], &[("term_taxonomy_id", DbValue::from(tt_id))])?;
        do_action(ctx, "edited_term_taxonomy", &[json!(tt_id), json!(taxonomy)]);
    }
    super::wp_cache_set_last_changed(ctx, "terms");
    Ok(())
}

/// `wp_delete_object_term_relationships( $object_id, $taxonomies )`.
pub fn delete_object_term_relationships(ctx: &Ctx, object_id: u64, taxonomies: &[String]) -> RfResult<()> {
    if let Some(f) = bridge(ctx).delete_object_term_relationships {
        return f(ctx, object_id, taxonomies);
    }
    let db = ctx.db();
    let tr = db.term_relationships();
    for tax in taxonomies {
        let ids = get_object_tt_ids(ctx, object_id, tax)?;
        if ids.is_empty() {
            continue;
        }
        do_action(ctx, "delete_term_relationships", &[json!(object_id), json!(ids), json!(tax)]);
        let sql = format!("DELETE FROM {tr} WHERE object_id = ? AND term_taxonomy_id IN ({})", rf_core::db::placeholders(ids.len()));
        let mut params: Vec<DbValue> = vec![DbValue::from(object_id)];
        params.extend(ids.iter().map(|d| DbValue::from(*d)));
        db.query(&sql, rf_core::db::DbParams::Positional(params))?;
        do_action(ctx, "deleted_term_relationships", &[json!(object_id), json!(ids), json!(tax)]);
        update_term_count(ctx, &ids, tax)?;
        ctx.cache.borrow_mut().delete(&object_id.to_string(), &format!("{tax}_relationships"));
    }
    super::wp_cache_set_last_changed(ctx, "terms");
    Ok(())
}
