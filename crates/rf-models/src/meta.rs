//! Metadata API — port of wp-includes/meta.php (`add_metadata`, `update_metadata`,
//! `delete_metadata`, `get_metadata`, `get_metadata_raw`, `get_metadata_default`,
//! `metadata_exists`, `*_metadata_by_mid`, `update_meta_cache`, `register_meta` &
//! friends, `sanitize_meta`, `is_protected_meta`, `get_object_subtype`) plus the post meta
//! wrappers from post.php (`add_post_meta`, `get_post_meta`, ...). OWNER: content agent.
//!
//! The generic functions take the meta type (`"post"`, `"term"`, `"user"`, `"comment"`)
//! like WordPress. Values are [`Value`]s: strings are stored verbatim, arrays/objects are
//! PHP-serialized (`maybe_serialize`), scalars stringified.
//!
//! Per-request cache: object cache group `{type}_meta`, key = object id, value = object of
//! meta key → array of raw (serialized) strings — the same shape WordPress caches.

use crate::types::{MetaRegistry, RegisteredMeta};
use indexmap::IndexMap;
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{maybe_serialize, maybe_unserialize, to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, json};

/// A row returned by [`get_metadata_by_mid`] (`meta_value` unserialized).
#[derive(Debug, Clone, PartialEq)]
pub struct MetaRow {
    pub meta_id: u64,
    pub object_id: u64,
    pub meta_key: String,
    pub meta_value: Value,
}

/// `_get_meta_table( $type )` — the prefixed meta table, `None` for unknown types.
pub fn get_meta_table(ctx: &Ctx, meta_type: &str) -> Option<String> {
    match meta_type {
        "post" | "comment" | "term" | "user" => Some(ctx.db().t(&format!("{meta_type}meta"))),
        _ => None,
    }
}

fn object_column(meta_type: &str) -> String {
    crate::posts::formatting::sanitize_key_raw(&format!("{meta_type}_id"))
}

fn id_column(meta_type: &str) -> &'static str {
    if meta_type == "user" { "umeta_id" } else { "meta_id" }
}

fn cache_group(meta_type: &str) -> String {
    format!("{meta_type}_meta")
}

/// PHP truthiness of a meta key (`! $meta_key` is true for `""` and `"0"`).
fn key_truthy(k: &str) -> bool {
    !k.is_empty() && k != "0"
}

fn is_null(v: &Value) -> bool {
    v.is_null()
}

/// `get_object_subtype( $object_type, $object_id )`.
pub fn get_object_subtype(ctx: &Ctx, object_type: &str, object_id: u64) -> String {
    let mut sub = String::new();
    match object_type {
        "post" => {
            if let Ok(Some(p)) = crate::posts::get_post(ctx, object_id) {
                sub = p.post_type;
            }
        }
        "term" => {
            let sql = format!("SELECT taxonomy FROM {} WHERE term_id = ? LIMIT 1", ctx.db().term_taxonomy());
            if let Ok(Some(t)) = ctx.db().get_var(&sql, (object_id,)) {
                sub = t;
            }
        }
        "comment" => {
            let sql = format!("SELECT comment_ID FROM {} WHERE comment_ID = ? LIMIT 1", ctx.db().comments());
            if let Ok(Some(_)) = ctx.db().get_var(&sql, (object_id,)) {
                sub = "comment".into();
            }
        }
        "user" => {
            let sql = format!("SELECT ID FROM {} WHERE ID = ? LIMIT 1", ctx.db().users());
            if let Ok(Some(_)) = ctx.db().get_var(&sql, (object_id,)) {
                sub = "user".into();
            }
        }
        _ => {}
    }
    let tag = format!("get_object_subtype_{object_type}");
    if !has_filter(ctx, &tag) {
        return sub;
    }
    to_php_string(&apply_filters(ctx, &tag, json!(sub), &[json!(object_id)]))
}

/// `sanitize_meta( $meta_key, $meta_value, $object_type, $object_subtype )`.
pub fn sanitize_meta(ctx: &Ctx, meta_key: &str, meta_value: Value, object_type: &str, object_subtype: &str) -> Value {
    if !object_subtype.is_empty() {
        let tag = format!("sanitize_{object_type}_meta_{meta_key}_for_{object_subtype}");
        if has_filter(ctx, &tag) {
            return apply_filters(ctx, &tag, meta_value, &[json!(meta_key), json!(object_type), json!(object_subtype)]);
        }
    }
    let tag = format!("sanitize_{object_type}_meta_{meta_key}");
    apply_filters(ctx, &tag, meta_value, &[json!(meta_key), json!(object_type)])
}

/// `preg_replace( "/[^\x20-\x7E\p{L}]/", '', $meta_key )[0] === '_'`. Without the `/u`
/// modifier PCRE works on bytes, each byte being the Latin-1 code point of the same value:
/// printable ASCII and the Latin-1 letters (ª µ º À-Ö Ø-ö ø-ÿ) are kept.
fn meta_key_is_protected(meta_key: &str) -> bool {
    let latin1_letter = |b: u8| matches!(b, 0xAA | 0xB5 | 0xBA | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0xFF);
    meta_key.bytes().find(|&b| (0x20..=0x7E).contains(&b) || latin1_letter(b)) == Some(b'_')
}

/// `is_protected_meta( $meta_key, $meta_type )`.
pub fn is_protected_meta(ctx: &Ctx, meta_key: &str, meta_type: &str) -> bool {
    let protected = meta_key_is_protected(meta_key);
    if !has_filter(ctx, "is_protected_meta") {
        return protected;
    }
    truthy(&apply_filters(ctx, "is_protected_meta", json!(protected), &[json!(meta_key), json!(meta_type)]))
}

/// Value equality used by `update_metadata()`'s `$old_value[0] === $meta_value` check.
fn php_identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|((k1, v1), (k2, v2))| k1 == k2 && php_identical(v1, v2))
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| php_identical(p, q)),
        (Value::Number(x), Value::Number(y)) => {
            (x.is_f64() == y.is_f64()) && x.as_f64() == y.as_f64()
        }
        _ => a == b,
    }
}

/// `add_metadata( $meta_type, $object_id, $meta_key, $meta_value, $unique )`.
/// Returns the new meta id, or `None` (PHP `false`).
pub fn add_metadata(
    ctx: &Ctx,
    meta_type: &str,
    object_id: u64,
    meta_key: &str,
    meta_value: Value,
    unique: bool,
) -> RfResult<Option<u64>> {
    if meta_type.is_empty() || !key_truthy(meta_key) || object_id == 0 {
        return Ok(None);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(None) };
    let subtype = get_object_subtype(ctx, meta_type, object_id);
    let column = object_column(meta_type);
    let meta_value = sanitize_meta(ctx, meta_key, meta_value, meta_type, &subtype);
    let check = apply_filters(
        ctx,
        &format!("add_{meta_type}_metadata"),
        Value::Null,
        &[json!(object_id), json!(meta_key), meta_value.clone(), json!(unique)],
    );
    if !is_null(&check) {
        return Ok(if truthy(&check) { Some(rf_core::php::absint(&check)) } else { None });
    }
    if unique {
        let n = ctx
            .db()
            .get_var(&format!("SELECT COUNT(*) FROM {table} WHERE meta_key = ? AND {column} = ?"), (meta_key, object_id))?;
        if n.is_some_and(|n| n != "0") {
            return Ok(None);
        }
    }
    let raw = maybe_serialize(&meta_value);
    do_action(ctx, &format!("add_{meta_type}_meta"), &[json!(object_id), json!(meta_key), meta_value.clone()]);
    let mid = ctx.db().insert(
        &table,
        &[
            (column.as_str(), DbValue::from(object_id)),
            ("meta_key", DbValue::from(meta_key)),
            ("meta_value", DbValue::from(raw)),
        ],
    )?;
    if mid == 0 {
        return Ok(None);
    }
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &cache_group(meta_type));
    do_action(ctx, &format!("added_{meta_type}_meta"), &[json!(mid), json!(object_id), json!(meta_key), meta_value]);
    Ok(Some(mid))
}

/// `update_metadata( $meta_type, $object_id, $meta_key, $meta_value, $prev_value )`.
/// `prev_value`: `Value::Null`/`""` = update all values of the key. Returns `true` when
/// the value was updated or added.
pub fn update_metadata(
    ctx: &Ctx,
    meta_type: &str,
    object_id: u64,
    meta_key: &str,
    meta_value: Value,
    prev_value: &Value,
) -> RfResult<bool> {
    if meta_type.is_empty() || !key_truthy(meta_key) || object_id == 0 {
        return Ok(false);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(false) };
    let subtype = get_object_subtype(ctx, meta_type, object_id);
    let column = object_column(meta_type);
    let idc = id_column(meta_type);
    let passed_value = meta_value.clone();
    let meta_value = sanitize_meta(ctx, meta_key, meta_value, meta_type, &subtype);
    let check = apply_filters(
        ctx,
        &format!("update_{meta_type}_metadata"),
        Value::Null,
        &[json!(object_id), json!(meta_key), meta_value.clone(), prev_value.clone()],
    );
    if !is_null(&check) {
        return Ok(truthy(&check));
    }
    if !truthy(prev_value)
        && let Some(Value::Array(old)) = get_metadata_raw(ctx, meta_type, object_id, meta_key, false)?
            && old.len() == 1 && php_identical(&old[0], &meta_value) {
                return Ok(false);
            }
    let meta_ids = ctx
        .db()
        .get_col(&format!("SELECT {idc} FROM {table} WHERE meta_key = ? AND {column} = ?"), (meta_key, object_id))?;
    if meta_ids.is_empty() {
        return Ok(add_metadata(ctx, meta_type, object_id, meta_key, passed_value, false)?.is_some());
    }
    let raw = maybe_serialize(&meta_value);
    for mid in &meta_ids {
        let mid = json!(rf_core::php::intval(mid));
        do_action(ctx, &format!("update_{meta_type}_meta"), &[mid.clone(), json!(object_id), json!(meta_key), meta_value.clone()]);
        if meta_type == "post" {
            do_action(ctx, "update_postmeta", &[mid, json!(object_id), json!(meta_key), json!(raw)]);
        }
    }
    let mut wh: Vec<(&str, DbValue)> =
        vec![(column.as_str(), DbValue::from(object_id)), ("meta_key", DbValue::from(meta_key))];
    let prev_raw;
    if truthy(prev_value) {
        prev_raw = maybe_serialize(prev_value);
        wh.push(("meta_value", DbValue::from(prev_raw.as_str())));
    }
    let n = ctx.db().update(&table, &[("meta_value", DbValue::from(raw.as_str()))], &wh)?;
    if n == 0 {
        return Ok(false);
    }
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &cache_group(meta_type));
    for mid in &meta_ids {
        let mid = json!(rf_core::php::intval(mid));
        do_action(ctx, &format!("updated_{meta_type}_meta"), &[mid.clone(), json!(object_id), json!(meta_key), meta_value.clone()]);
        if meta_type == "post" {
            do_action(ctx, "updated_postmeta", &[mid, json!(object_id), json!(meta_key), json!(raw)]);
        }
    }
    Ok(true)
}

/// `delete_metadata( $meta_type, $object_id, $meta_key, $meta_value, $delete_all )`.
/// `meta_value`: `Value::Null`, `""` or `false` = any value.
pub fn delete_metadata(
    ctx: &Ctx,
    meta_type: &str,
    object_id: u64,
    meta_key: &str,
    meta_value: &Value,
    delete_all: bool,
) -> RfResult<bool> {
    if meta_type.is_empty() || !key_truthy(meta_key) || (object_id == 0 && !delete_all) {
        return Ok(false);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(false) };
    let type_column = object_column(meta_type);
    let idc = id_column(meta_type);
    let check = apply_filters(
        ctx,
        &format!("delete_{meta_type}_metadata"),
        Value::Null,
        &[json!(object_id), json!(meta_key), meta_value.clone(), json!(delete_all)],
    );
    if !is_null(&check) {
        return Ok(truthy(&check));
    }
    let raw = maybe_serialize(meta_value);
    let has_value = !matches!(meta_value, Value::Null | Value::Bool(false)) && !(raw.is_empty() && meta_value.is_string());
    let mut sql = format!("SELECT {idc} FROM {table} WHERE meta_key = ?");
    let mut params: Vec<DbValue> = vec![DbValue::from(meta_key)];
    if !delete_all {
        sql.push_str(&format!(" AND {type_column} = ?"));
        params.push(DbValue::from(object_id));
    }
    if has_value {
        sql.push_str(" AND meta_value = ?");
        params.push(DbValue::from(raw.as_str()));
    }
    let meta_ids = ctx.db().get_col(&sql, rf_core::db::DbParams::Positional(params))?;
    if meta_ids.is_empty() {
        return Ok(false);
    }
    let object_ids: Vec<String> = if delete_all {
        if has_value {
            ctx.db().get_col(
                &format!("SELECT {type_column} FROM {table} WHERE meta_key = ? AND meta_value = ?"),
                (meta_key, raw.as_str()),
            )?
        } else {
            ctx.db().get_col(&format!("SELECT {type_column} FROM {table} WHERE meta_key = ?"), (meta_key,))?
        }
    } else {
        vec![object_id.to_string()]
    };
    let ids_val: Vec<Value> = meta_ids.iter().map(|m| json!(m)).collect();
    do_action(
        ctx,
        &format!("delete_{meta_type}_meta"),
        &[Value::Array(ids_val.clone()), json!(object_id), json!(meta_key), meta_value.clone()],
    );
    if meta_type == "post" {
        do_action(ctx, "delete_postmeta", &[Value::Array(ids_val.clone())]);
    }
    let list: Vec<String> = meta_ids.iter().map(|m| rf_core::php::intval(m).to_string()).collect();
    let count = ctx.db().query(&format!("DELETE FROM {table} WHERE {idc} IN( {} )", list.join(",")), ())?;
    if count == 0 {
        return Ok(false);
    }
    {
        let mut c = ctx.cache.borrow_mut();
        for oid in &object_ids {
            c.delete(&rf_core::php::intval(oid).to_string(), &cache_group(meta_type));
        }
    }
    do_action(
        ctx,
        &format!("deleted_{meta_type}_meta"),
        &[Value::Array(ids_val.clone()), json!(object_id), json!(meta_key), meta_value.clone()],
    );
    if meta_type == "post" {
        do_action(ctx, "deleted_postmeta", &[Value::Array(ids_val)]);
    }
    Ok(true)
}

/// `get_metadata( $meta_type, $object_id, $meta_key, $single )`.
///
/// * `meta_key` empty → object of key → array of raw values (like WordPress).
/// * `single` → the unserialized first value or the default (`""`).
/// * otherwise → array of unserialized values (or the default, `[]`).
pub fn get_metadata(ctx: &Ctx, meta_type: &str, object_id: u64, meta_key: &str, single: bool) -> RfResult<Value> {
    match get_metadata_raw(ctx, meta_type, object_id, meta_key, single)? {
        Some(v) => Ok(v),
        None => Ok(get_metadata_default(ctx, meta_type, object_id, meta_key, single)),
    }
}

/// `get_metadata_raw()` — `None` is PHP `null` (no value stored).
pub fn get_metadata_raw(
    ctx: &Ctx,
    meta_type: &str,
    object_id: u64,
    meta_key: &str,
    single: bool,
) -> RfResult<Option<Value>> {
    if meta_type.is_empty() || object_id == 0 {
        return Ok(Some(Value::Bool(false)));
    }
    let tag = format!("get_{meta_type}_metadata");
    if has_filter(ctx, &tag) {
        let check = apply_filters(
            ctx,
            &tag,
            Value::Null,
            &[json!(object_id), json!(meta_key), json!(single), json!(meta_type)],
        );
        if !is_null(&check) {
            if single
                && let Value::Array(a) = &check {
                    return Ok(Some(a.first().cloned().unwrap_or(Value::Null)));
                }
            return Ok(Some(check));
        }
    }
    let cache = object_meta_cache(ctx, meta_type, object_id)?;
    if !key_truthy(meta_key) {
        return Ok(Some(Value::Object(cache)));
    }
    match cache.get(meta_key) {
        Some(Value::Array(vals)) => {
            if single {
                Ok(Some(maybe_unserialize(vals.first().and_then(|v| v.as_str()).unwrap_or(""))))
            } else {
                Ok(Some(Value::Array(vals.iter().map(|v| maybe_unserialize(v.as_str().unwrap_or(""))).collect())))
            }
        }
        _ => Ok(None),
    }
}

fn object_meta_cache(ctx: &Ctx, meta_type: &str, object_id: u64) -> RfResult<Map<String, Value>> {
    let group = cache_group(meta_type);
    if let Some(Value::Object(m)) = ctx.cache.borrow_mut().get(&object_id.to_string(), &group) {
        return Ok(m);
    }
    let mut all = update_meta_cache(ctx, meta_type, &[object_id])?;
    Ok(all.shift_remove(&object_id).unwrap_or_default())
}

/// `get_metadata_default()`.
pub fn get_metadata_default(ctx: &Ctx, meta_type: &str, object_id: u64, meta_key: &str, single: bool) -> Value {
    let value = if single { json!("") } else { json!([]) };
    let value = apply_filters(
        ctx,
        &format!("default_{meta_type}_metadata"),
        value,
        &[json!(object_id), json!(meta_key), json!(single), json!(meta_type)],
    );
    if !single && !matches!(value, Value::Array(_)) {
        return Value::Array(vec![value]);
    }
    value
}

/// `metadata_exists( $meta_type, $object_id, $meta_key )`.
pub fn metadata_exists(ctx: &Ctx, meta_type: &str, object_id: u64, meta_key: &str) -> RfResult<bool> {
    if meta_type.is_empty() || object_id == 0 {
        return Ok(false);
    }
    let tag = format!("get_{meta_type}_metadata");
    if has_filter(ctx, &tag) {
        let check =
            apply_filters(ctx, &tag, Value::Null, &[json!(object_id), json!(meta_key), json!(true), json!(meta_type)]);
        if !is_null(&check) {
            return Ok(truthy(&check));
        }
    }
    Ok(object_meta_cache(ctx, meta_type, object_id)?.contains_key(meta_key))
}

/// `get_metadata_by_mid( $meta_type, $meta_id )`.
pub fn get_metadata_by_mid(ctx: &Ctx, meta_type: &str, meta_id: u64) -> RfResult<Option<MetaRow>> {
    if meta_type.is_empty() || meta_id == 0 {
        return Ok(None);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(None) };
    let tag = format!("get_{meta_type}_metadata_by_mid");
    if has_filter(ctx, &tag) {
        let check = apply_filters(ctx, &tag, Value::Null, &[json!(meta_id)]);
        if !is_null(&check) {
            return Ok(row_from_value(meta_type, &check));
        }
    }
    let idc = id_column(meta_type);
    let row = ctx.db().get_row(&format!("SELECT * FROM {table} WHERE {idc} = ?"), (meta_id,))?;
    Ok(row.map(|r| MetaRow {
        meta_id: r.u64(idc),
        object_id: r.u64(&object_column(meta_type)),
        meta_key: r.s("meta_key").to_string(),
        meta_value: maybe_unserialize(r.s("meta_value")),
    }))
}

fn row_from_value(meta_type: &str, v: &Value) -> Option<MetaRow> {
    let m = v.as_object()?;
    Some(MetaRow {
        meta_id: m.get(id_column(meta_type)).map(rf_core::php::absint).unwrap_or(0),
        object_id: m.get(&object_column(meta_type)).map(rf_core::php::absint).unwrap_or(0),
        meta_key: m.get("meta_key").map(to_php_string).unwrap_or_default(),
        meta_value: m.get("meta_value").cloned().unwrap_or(Value::Null),
    })
}

/// `update_metadata_by_mid( $meta_type, $meta_id, $meta_value, $meta_key )`.
pub fn update_metadata_by_mid(
    ctx: &Ctx,
    meta_type: &str,
    meta_id: u64,
    meta_value: Value,
    meta_key: Option<&str>,
) -> RfResult<bool> {
    if meta_type.is_empty() || meta_id == 0 {
        return Ok(false);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(false) };
    let idc = id_column(meta_type);
    let check = apply_filters(
        ctx,
        &format!("update_{meta_type}_metadata_by_mid"),
        Value::Null,
        &[json!(meta_id), meta_value.clone(), meta_key.map(|k| json!(k)).unwrap_or(json!(false))],
    );
    if !is_null(&check) {
        return Ok(truthy(&check));
    }
    let Some(meta) = get_metadata_by_mid(ctx, meta_type, meta_id)? else { return Ok(false) };
    let object_id = meta.object_id;
    let meta_key = meta_key.map(str::to_string).unwrap_or(meta.meta_key);
    let subtype = get_object_subtype(ctx, meta_type, object_id);
    // The actions receive the value as passed in (`$_meta_value`), before sanitizing.
    let passed_value = meta_value.clone();
    let meta_value = sanitize_meta(ctx, &meta_key, meta_value, meta_type, &subtype);
    let raw = maybe_serialize(&meta_value);
    do_action(
        ctx,
        &format!("update_{meta_type}_meta"),
        &[json!(meta_id), json!(object_id), json!(meta_key), passed_value.clone()],
    );
    if meta_type == "post" {
        do_action(ctx, "update_postmeta", &[json!(meta_id), json!(object_id), json!(meta_key), json!(raw)]);
    }
    let n = ctx.db().update(
        &table,
        &[("meta_key", DbValue::from(meta_key.as_str())), ("meta_value", DbValue::from(raw.as_str()))],
        &[(idc, DbValue::from(meta_id))],
    )?;
    if n == 0 {
        return Ok(false);
    }
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &cache_group(meta_type));
    do_action(
        ctx,
        &format!("updated_{meta_type}_meta"),
        &[json!(meta_id), json!(object_id), json!(meta_key), passed_value],
    );
    if meta_type == "post" {
        do_action(ctx, "updated_postmeta", &[json!(meta_id), json!(object_id), json!(meta_key), json!(raw)]);
    }
    Ok(true)
}

/// `delete_metadata_by_mid( $meta_type, $meta_id )`.
pub fn delete_metadata_by_mid(ctx: &Ctx, meta_type: &str, meta_id: u64) -> RfResult<bool> {
    if meta_type.is_empty() || meta_id == 0 {
        return Ok(false);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(false) };
    let idc = id_column(meta_type);
    let check = apply_filters(ctx, &format!("delete_{meta_type}_metadata_by_mid"), Value::Null, &[json!(meta_id)]);
    if !is_null(&check) {
        return Ok(truthy(&check));
    }
    let Some(meta) = get_metadata_by_mid(ctx, meta_type, meta_id)? else { return Ok(false) };
    let object_id = meta.object_id;
    let args = [json!([meta_id]), json!(object_id), json!(meta.meta_key), meta.meta_value.clone()];
    do_action(ctx, &format!("delete_{meta_type}_meta"), &args);
    if meta_type == "post" || meta_type == "comment" {
        do_action(ctx, &format!("delete_{meta_type}meta"), &[json!(meta_id)]);
    }
    let result = ctx.db().delete(&table, &[(idc, DbValue::from(meta_id))])? > 0;
    ctx.cache.borrow_mut().delete(&object_id.to_string(), &cache_group(meta_type));
    do_action(ctx, &format!("deleted_{meta_type}_meta"), &args);
    if meta_type == "post" || meta_type == "comment" {
        do_action(ctx, &format!("deleted_{meta_type}meta"), &[json!(meta_id)]);
    }
    Ok(result)
}

/// `update_meta_cache( $meta_type, $object_ids )`: primes the per-request cache and
/// returns object id → (meta key → array of raw values).
pub fn update_meta_cache(
    ctx: &Ctx,
    meta_type: &str,
    object_ids: &[u64],
) -> RfResult<IndexMap<u64, Map<String, Value>>> {
    let mut cache: IndexMap<u64, Map<String, Value>> = IndexMap::new();
    if meta_type.is_empty() || object_ids.is_empty() {
        return Ok(cache);
    }
    let Some(table) = get_meta_table(ctx, meta_type) else { return Ok(cache) };
    let tag = format!("update_{meta_type}_metadata_cache");
    if has_filter(ctx, &tag) {
        let ids: Vec<Value> = object_ids.iter().map(|i| json!(i)).collect();
        let check = apply_filters(ctx, &tag, Value::Null, &[Value::Array(ids)]);
        if !is_null(&check) {
            return Ok(cache);
        }
    }
    let group = cache_group(meta_type);
    let mut non_cached: Vec<u64> = Vec::new();
    {
        let mut c = ctx.cache.borrow_mut();
        for id in object_ids {
            match c.get(&id.to_string(), &group) {
                Some(Value::Object(m)) => {
                    cache.insert(*id, m);
                }
                _ => {
                    if !non_cached.contains(id) {
                        non_cached.push(*id);
                    }
                }
            }
        }
    }
    if non_cached.is_empty() {
        return Ok(cache);
    }
    let column = object_column(meta_type);
    let idc = id_column(meta_type);
    let list: Vec<String> = non_cached.iter().map(u64::to_string).collect();
    let rows = ctx.db().get_results(
        &format!(
            "SELECT {column}, meta_key, meta_value FROM {table} WHERE {column} IN ({}) ORDER BY {idc} ASC",
            list.join(",")
        ),
        (),
    )?;
    for r in rows {
        let id = r.u64(&column);
        let entry = cache.entry(id).or_default();
        let key = r.s("meta_key").to_string();
        let slot = entry.entry(key).or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(a) = slot {
            a.push(Value::String(r.s("meta_value").to_string()));
        }
    }
    let mut c = ctx.cache.borrow_mut();
    for id in &non_cached {
        let m = cache.entry(*id).or_default().clone();
        c.add(&id.to_string(), Value::Object(m), &group);
    }
    Ok(cache)
}

// ---------------------------------------------------------------------------------------
// Registered meta
// ---------------------------------------------------------------------------------------

/// Callback type for `sanitize_callback` / `auth_callback` (a filter callback).
pub type MetaCallback = rf_core::hooks::FilterFn;

/// `register_meta()` arguments.
#[derive(Clone, Default)]
pub struct RegisterMetaArgs {
    pub object_subtype: String,
    /// "string" (default), "boolean", "integer", "number", "array", "object".
    pub r#type: String,
    pub label: String,
    pub description: String,
    /// `Some` when a default is registered (`array_key_exists( 'default', $args )`).
    pub default: Option<Value>,
    pub single: bool,
    pub sanitize_callback: Option<MetaCallback>,
    pub auth_callback: Option<MetaCallback>,
    /// false, true, or REST schema args.
    pub show_in_rest: Value,
    pub revisions_enabled: bool,
}

/// `register_meta( $object_type, $meta_key, $args )` at boot. Returns false on invalid args.
pub fn register_meta(b: &mut AppBuilder, object_type: &str, meta_key: &str, args: RegisterMetaArgs) -> bool {
    let ty = if args.r#type.is_empty() { "string".to_string() } else { args.r#type.clone() };
    let show_in_rest = if args.show_in_rest.is_null() { Value::Bool(false) } else { args.show_in_rest.clone() };
    if show_in_rest != Value::Bool(false) && ty == "array" && show_in_rest.pointer("/schema/items").is_none() {
        tracing::warn!(
            "register_meta: When registering an \"array\" meta type to show in the REST API, you must specify the schema for each array item in \"show_in_rest.schema.items\"."
        );
        return false;
    }
    let subtype = args.object_subtype.clone();
    if args.revisions_enabled {
        if object_type != "post" {
            tracing::warn!("register_meta: Meta keys cannot enable revisions support unless the object type supports revisions.");
            return false;
        }
        if !subtype.is_empty() {
            let supported = b
                .registry::<crate::post_types::PostTypeFeatures>()
                .features
                .get(&subtype)
                .is_some_and(|f| f.contains_key("revisions"));
            if !supported {
                tracing::warn!("register_meta: Meta keys cannot enable revisions support unless the object subtype supports revisions.");
                return false;
            }
        }
    }
    let protected = meta_key_is_protected(meta_key);
    let suffix = if subtype.is_empty() { String::new() } else { format!("_for_{subtype}") };
    if let Some(cb) = args.sanitize_callback.clone() {
        b.hooks.add_filter_arc(&format!("sanitize_{object_type}_meta_{meta_key}{suffix}"), &format!("register_meta::{meta_key}"), 10, cb);
    }
    let auth_tag = format!("auth_{object_type}_meta_{meta_key}{suffix}");
    match args.auth_callback.clone() {
        Some(cb) => b.hooks.add_filter_arc(&auth_tag, &format!("register_meta::{meta_key}"), 10, cb),
        None => {
            let ret = !protected;
            b.hooks.add_filter(&auth_tag, if ret { "__return_true" } else { "__return_false" }, 10, move |_, _, _| {
                Value::Bool(ret)
            });
        }
    }
    if args.default.is_some() {
        let tag = format!("default_{object_type}_metadata");
        if b.hooks.has_filter(&tag, Some("filter_default_metadata")).is_none() {
            b.hooks.add_filter(&tag, "filter_default_metadata", 10, filter_default_metadata);
        }
    }
    let rm = RegisteredMeta {
        r#type: ty,
        description: args.description.clone(),
        single: args.single,
        default: args.default.clone().unwrap_or(Value::Null),
        show_in_rest,
        revisions_enabled: args.revisions_enabled,
        label: args.label.clone(),
        has_default: args.default.is_some(),
    };
    b.registry::<MetaRegistry>()
        .keys
        .entry(object_type.to_string())
        .or_default()
        .entry(subtype)
        .or_default()
        .insert(meta_key.to_string(), rm);
    true
}

/// `filter_default_metadata( $value, $object_id, $meta_key, $single, $meta_type )`.
pub fn filter_default_metadata(ctx: &Ctx, value: Value, args: &[Value]) -> Value {
    let object_id = args.first().map(rf_core::php::absint).unwrap_or(0);
    let meta_key = args.get(1).map(to_php_string).unwrap_or_default();
    let single = args.get(2).is_some_and(truthy);
    let meta_type = args.get(3).map(to_php_string).unwrap_or_default();
    let Some(reg) = ctx.reg::<MetaRegistry>() else { return value };
    let Some(by_sub) = reg.keys.get(&meta_type) else { return value };
    let mut defaults: IndexMap<&str, &RegisteredMeta> = IndexMap::new();
    for (sub, keys) in by_sub {
        if let Some(m) = keys.get(&meta_key)
            && m.has_default {
                defaults.insert(sub.as_str(), m);
            }
    }
    if defaults.is_empty() {
        return value;
    }
    let meta = if let Some(m) = defaults.get("") {
        *m
    } else {
        let sub = get_object_subtype(ctx, &meta_type, object_id);
        match defaults.get(sub.as_str()) {
            Some(m) => *m,
            None => return value,
        }
    };
    if single { meta.default.clone() } else { Value::Array(vec![meta.default.clone()]) }
}

/// `get_registered_meta_keys( $object_type, $object_subtype )`.
pub fn get_registered_meta_keys(ctx: &Ctx, object_type: &str, object_subtype: &str) -> IndexMap<String, RegisteredMeta> {
    ctx.reg::<MetaRegistry>()
        .and_then(|r| r.keys.get(object_type))
        .and_then(|m| m.get(object_subtype))
        .cloned()
        .unwrap_or_default()
}

/// `registered_meta_key_exists( $object_type, $meta_key, $object_subtype )`.
pub fn registered_meta_key_exists(ctx: &Ctx, object_type: &str, meta_key: &str, object_subtype: &str) -> bool {
    ctx.reg::<MetaRegistry>()
        .and_then(|r| r.keys.get(object_type))
        .and_then(|m| m.get(object_subtype))
        .is_some_and(|m| m.contains_key(meta_key))
}

/// `unregister_meta_key( $object_type, $meta_key, $object_subtype )` at boot.
pub fn unregister_meta_key(b: &mut AppBuilder, object_type: &str, meta_key: &str, object_subtype: &str) -> bool {
    let reg = b.registry::<MetaRegistry>();
    let Some(by_sub) = reg.keys.get_mut(object_type) else { return false };
    let Some(keys) = by_sub.get_mut(object_subtype) else { return false };
    if keys.shift_remove(meta_key).is_none() {
        return false;
    }
    if keys.is_empty() {
        by_sub.shift_remove(object_subtype);
    }
    if by_sub.is_empty() {
        reg.keys.shift_remove(object_type);
    }
    let suffix = if object_subtype.is_empty() { String::new() } else { format!("_for_{object_subtype}") };
    let id = format!("register_meta::{meta_key}");
    b.hooks.remove_filter(&format!("sanitize_{object_type}_meta_{meta_key}{suffix}"), &id, None);
    let auth = format!("auth_{object_type}_meta_{meta_key}{suffix}");
    b.hooks.remove_filter(&auth, &id, None);
    b.hooks.remove_filter(&auth, "__return_true", None);
    b.hooks.remove_filter(&auth, "__return_false", None);
    true
}

/// `get_registered_metadata( $object_type, $object_id, $meta_key )`. `None` = PHP false.
pub fn get_registered_metadata(ctx: &Ctx, object_type: &str, object_id: u64, meta_key: &str) -> RfResult<Option<Value>> {
    let mut subtype = get_object_subtype(ctx, object_type, object_id);
    if !meta_key.is_empty() {
        if !subtype.is_empty() && !registered_meta_key_exists(ctx, object_type, meta_key, &subtype) {
            subtype = String::new();
        }
        if !registered_meta_key_exists(ctx, object_type, meta_key, &subtype) {
            return Ok(None);
        }
        let keys = get_registered_meta_keys(ctx, object_type, &subtype);
        let single = keys.get(meta_key).is_some_and(|m| m.single);
        return Ok(Some(get_metadata(ctx, object_type, object_id, meta_key, single)?));
    }
    let data = get_metadata(ctx, object_type, object_id, "", false)?;
    let Value::Object(data) = data else { return Ok(Some(json!([]))) };
    if data.is_empty() {
        return Ok(Some(json!([])));
    }
    let mut keys = get_registered_meta_keys(ctx, object_type, "");
    if !subtype.is_empty() {
        keys.extend(get_registered_meta_keys(ctx, object_type, &subtype));
    }
    let out: Map<String, Value> = data.into_iter().filter(|(k, _)| keys.contains_key(k)).collect();
    Ok(Some(Value::Object(out)))
}

/// `wp_create_initial_post_meta()`: registers `wp_pattern_sync_status` for `wp_block`.
pub fn wp_create_initial_post_meta(b: &mut AppBuilder) {
    register_post_meta(
        b,
        "wp_block",
        "wp_pattern_sync_status",
        RegisterMetaArgs {
            sanitize_callback: Some(std::sync::Arc::new(|_ctx, v, _| {
                Value::String(sanitize_text_field_basic(&to_php_string(&v)))
            })),
            single: true,
            r#type: "string".into(),
            show_in_rest: json!({"schema": {"type": "string", "enum": ["partial", "unsynced"]}}),
            ..Default::default()
        },
    );
}

/// Minimal `sanitize_text_field()` (strip tags, collapse whitespace, trim) for
/// `wp_pattern_sync_status`.
fn sanitize_text_field_basic(s: &str) -> String {
    let s = crate::posts::formatting::wp_strip_all_tags(s, false);
    let mut out = String::new();
    let mut ws = false;
    for c in s.chars() {
        if matches!(c, '\n' | '\r' | '\t' | ' ') {
            if !ws {
                out.push(' ');
            }
            ws = true;
        } else {
            ws = false;
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// Default meta hooks (`wp_cache_set_posts_last_changed` on post meta changes).
pub(crate) fn register_default_hooks(b: &mut AppBuilder) {
    for tag in ["added_post_meta", "updated_post_meta", "deleted_post_meta"] {
        b.hooks.add_action(tag, "wp_cache_set_posts_last_changed", 10, |ctx, _| {
            crate::posts::wp_cache_set_posts_last_changed(ctx);
        });
    }
}

// ---------------------------------------------------------------------------------------
// Post meta wrappers (post.php)
// ---------------------------------------------------------------------------------------

/// `add_post_meta( $post_id, $meta_key, $meta_value, $unique )` (revisions resolve to their parent).
pub fn add_post_meta(ctx: &Ctx, post_id: u64, meta_key: &str, meta_value: Value, unique: bool) -> RfResult<Option<u64>> {
    let id = crate::revisions::wp_is_post_revision(ctx, post_id)?.unwrap_or(post_id);
    add_metadata(ctx, "post", id, meta_key, meta_value, unique)
}

/// `delete_post_meta( $post_id, $meta_key, $meta_value )`.
pub fn delete_post_meta(ctx: &Ctx, post_id: u64, meta_key: &str, meta_value: &Value) -> RfResult<bool> {
    let id = crate::revisions::wp_is_post_revision(ctx, post_id)?.unwrap_or(post_id);
    delete_metadata(ctx, "post", id, meta_key, meta_value, false)
}

/// `get_post_meta( $post_id, $key, $single )`.
pub fn get_post_meta(ctx: &Ctx, post_id: u64, key: &str, single: bool) -> RfResult<Value> {
    get_metadata(ctx, "post", post_id, key, single)
}

/// `get_post_meta( $post_id, $key, true )` as a string (PHP string cast of the value).
pub fn get_post_meta_str(ctx: &Ctx, post_id: u64, key: &str) -> RfResult<String> {
    Ok(to_php_string(&get_metadata(ctx, "post", post_id, key, true)?))
}

/// `update_post_meta( $post_id, $meta_key, $meta_value, $prev_value )`.
pub fn update_post_meta(ctx: &Ctx, post_id: u64, meta_key: &str, meta_value: Value, prev_value: &Value) -> RfResult<bool> {
    let id = crate::revisions::wp_is_post_revision(ctx, post_id)?.unwrap_or(post_id);
    update_metadata(ctx, "post", id, meta_key, meta_value, prev_value)
}

/// `delete_post_meta_by_key( $post_meta_key )`.
pub fn delete_post_meta_by_key(ctx: &Ctx, post_meta_key: &str) -> RfResult<bool> {
    delete_metadata(ctx, "post", 0, post_meta_key, &json!(""), true)
}

/// `register_post_meta( $post_type, $meta_key, $args )` at boot.
pub fn register_post_meta(b: &mut AppBuilder, post_type: &str, meta_key: &str, mut args: RegisterMetaArgs) -> bool {
    args.object_subtype = post_type.to_string();
    register_meta(b, "post", meta_key, args)
}

/// `unregister_post_meta( $post_type, $meta_key )` at boot.
pub fn unregister_post_meta(b: &mut AppBuilder, post_type: &str, meta_key: &str) -> bool {
    unregister_meta_key(b, "post", meta_key, post_type)
}

/// `get_post_custom( $post_id )`: meta key → array of raw values. `0` means the current
/// post (`get_the_ID()`, the global `$post` installed through
/// `posts::ContentBridges::global_post`).
pub fn get_post_custom(ctx: &Ctx, post_id: u64) -> RfResult<Map<String, Value>> {
    let post_id = if post_id == 0 { crate::posts::global_post(ctx).map(|p| p.id).unwrap_or(0) } else { post_id };
    if post_id == 0 {
        return Ok(Map::new());
    }
    match get_post_meta(ctx, post_id, "", false)? {
        Value::Object(m) => Ok(m),
        _ => Ok(Map::new()),
    }
}

/// `get_post_custom_keys( $post_id )` (`None` when there are none).
pub fn get_post_custom_keys(ctx: &Ctx, post_id: u64) -> RfResult<Option<Vec<String>>> {
    let c = get_post_custom(ctx, post_id)?;
    Ok(if c.is_empty() { None } else { Some(c.keys().cloned().collect()) })
}

/// `get_post_custom_values( $key, $post_id )`.
pub fn get_post_custom_values(ctx: &Ctx, key: &str, post_id: u64) -> RfResult<Option<Vec<String>>> {
    if key.is_empty() {
        return Ok(None);
    }
    let c = get_post_custom(ctx, post_id)?;
    Ok(c.get(key).and_then(|v| v.as_array()).map(|a| a.iter().map(to_php_string).collect()))
}


// ---------------------------------------------------------------------------------------
// WP_Metadata_Lazyloader
// ---------------------------------------------------------------------------------------

/// `WP_Metadata_Lazyloader` pending objects (per request): meta type → object ids.
#[derive(Default)]
struct LazyloadQueue {
    pending: IndexMap<String, IndexMap<u64, ()>>,
}

fn lazyload_filter(meta_type: &str) -> Option<String> {
    matches!(meta_type, "term" | "comment" | "blog").then(|| format!("get_{meta_type}_metadata"))
}

/// `wp_metadata_lazyloader()->queue_objects( $object_type, $object_ids )` (`term`,
/// `comment` or `blog`): the meta of all queued objects is loaded with one query the first
/// time any of their meta is read (the `lazyload_meta_callback` filter on
/// `get_{$type}_metadata`). Returns false for an invalid object type.
pub fn wp_metadata_lazyloader_queue_objects(ctx: &Ctx, object_type: &str, object_ids: &[u64]) -> bool {
    let Some(tag) = lazyload_filter(object_type) else { return false };
    {
        let st = ctx.st::<LazyloadQueue>();
        let mut q = st.borrow_mut();
        let pending = q.pending.entry(object_type.to_string()).or_default();
        for id in object_ids {
            pending.entry(*id).or_insert(());
        }
    }
    if rf_core::hooks::has_filter_id(ctx, &tag, "lazyload_meta_callback").is_none() {
        rf_core::hooks::add_filter(ctx, &tag, "lazyload_meta_callback", 10, lazyload_meta_callback);
    }
    let ids: Vec<Value> = object_ids.iter().map(|i| json!(i)).collect();
    rf_core::hooks::do_action(
        ctx,
        "metadata_lazyloader_queued_objects",
        &[Value::Array(ids), json!(object_type), Value::Null],
    );
    true
}

/// `WP_Metadata_Lazyloader::reset_queue( $object_type )`.
pub fn wp_metadata_lazyloader_reset_queue(ctx: &Ctx, object_type: &str) -> bool {
    let Some(tag) = lazyload_filter(object_type) else { return false };
    rf_core::hooks::remove_filter(ctx, &tag, "lazyload_meta_callback", Some(10));
    ctx.st::<LazyloadQueue>().borrow_mut().pending.insert(object_type.to_string(), IndexMap::new());
    true
}

/// `WP_Metadata_Lazyloader::lazyload_meta_callback( $check, $object_id, $meta_key, $single, $meta_type )`.
fn lazyload_meta_callback(ctx: &Ctx, check: Value, args: &[Value]) -> Value {
    let object_id = args.first().map(rf_core::php::absint).unwrap_or(0);
    let meta_type = args.get(3).map(to_php_string).unwrap_or_default();
    let mut ids: Vec<u64> = {
        let st = ctx.st::<LazyloadQueue>();
        let q = st.borrow();
        match q.pending.get(&meta_type) {
            Some(p) if !p.is_empty() => p.keys().copied().collect(),
            _ => return check,
        }
    };
    if object_id != 0 && !ids.contains(&object_id) {
        ids.push(object_id);
    }
    if let Err(e) = update_meta_cache(ctx, &meta_type, &ids) {
        tracing::error!("lazyload_meta_callback: {e}");
    }
    wp_metadata_lazyloader_reset_queue(ctx, &meta_type);
    check
}
