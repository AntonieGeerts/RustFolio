//! Links (bookmarks) — `get_bookmark()`, `get_bookmark_field()`, `sanitize_bookmark()`,
//! `sanitize_bookmark_field()` and `clean_bookmark_cache()` from wp-includes/bookmark.php.
//!
//! A bookmark is returned as the PHP object (`Value` map of the `wp_links` row plus
//! `link_category`, the ids of its `link_category` terms).

use crate::terms::query::TermsResult;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// `sanitize_bookmark()` fields, in order.
pub const BOOKMARK_FIELDS: [&str; 14] = [
    "link_id",
    "link_url",
    "link_name",
    "link_image",
    "link_target",
    "link_category",
    "link_description",
    "link_visible",
    "link_owner",
    "link_rating",
    "link_updated",
    "link_rel",
    "link_notes",
    "link_rss",
];

/// The `$GLOBALS['link']` of the links loop (per request), used by `get_bookmark( 0 )`.
#[derive(Debug, Clone, Default)]
pub struct GlobalLink(pub Option<Value>);

/// `get_bookmark( $bookmark, OBJECT, $filter )` by id. `link_id = 0` means the global
/// `$link` ([`GlobalLink`]). `None` when the link does not exist.
pub fn get_bookmark(ctx: &Ctx, link_id: u64, filter: &str) -> RfResult<Option<Value>> {
    let global = ctx.st::<GlobalLink>().borrow().0.clone();
    let bookmark = if link_id == 0 {
        global
    } else if global.as_ref().is_some_and(|g| g.get("link_id").map(value_intval) == Some(link_id as i64)) {
        global
    } else {
        let cached = ctx.cache.borrow_mut().get(&link_id.to_string(), "bookmark");
        match cached.filter(rf_core::php::truthy) {
            Some(v) => Some(v),
            None => {
                let sql = format!("SELECT * FROM {} WHERE link_id = ? LIMIT 1", ctx.db().links());
                match ctx.db().get_row(&sql, (link_id,))? {
                    Some(row) => {
                        let mut m = match row.to_value() {
                            Value::Object(m) => m,
                            _ => Map::new(),
                        };
                        let cats = match crate::terms::wp_get_object_terms(
                            ctx,
                            &[link_id],
                            &["link_category"],
                            &json!({"fields": "ids"}),
                        )? {
                            Ok(TermsResult::Ids(ids)) => {
                                let mut u: Vec<u64> = Vec::new();
                                for i in ids {
                                    if !u.contains(&i) {
                                        u.push(i);
                                    }
                                }
                                u
                            }
                            _ => Vec::new(),
                        };
                        m.insert("link_category".into(), json!(cats));
                        let v = Value::Object(m);
                        ctx.cache.borrow_mut().add(&link_id.to_string(), v.clone(), "bookmark");
                        Some(v)
                    }
                    None => None,
                }
            }
        }
    };
    Ok(bookmark.map(|b| sanitize_bookmark(ctx, b, filter)))
}

/// `get_bookmark_field( $field, $bookmark, $context )` — `None` for a missing link, an
/// empty string for an unknown field.
pub fn get_bookmark_field(ctx: &Ctx, field: &str, link_id: u64, context: &str) -> RfResult<Option<Value>> {
    let Some(b) = get_bookmark(ctx, link_id, "raw")? else { return Ok(None) };
    let Some(v) = b.get(field).cloned() else { return Ok(Some(json!(""))) };
    if context == "raw" {
        return Ok(Some(v));
    }
    Ok(Some(sanitize_bookmark_field(ctx, field, v, link_id, context)))
}

/// `sanitize_bookmark( $bookmark, $context )`.
pub fn sanitize_bookmark(ctx: &Ctx, bookmark: Value, context: &str) -> Value {
    let Value::Object(mut m) = bookmark else { return bookmark };
    let link_id = m.get("link_id").map(value_intval).unwrap_or(0).max(0) as u64;
    for f in BOOKMARK_FIELDS {
        if let Some(v) = m.get(f).filter(|v| !v.is_null()).cloned() {
            m.insert(f.into(), sanitize_bookmark_field(ctx, f, v, link_id, context));
        }
    }
    Value::Object(m)
}

/// `sanitize_bookmark_field( $field, $value, $bookmark_id, $context )`.
pub fn sanitize_bookmark_field(ctx: &Ctx, field: &str, value: Value, bookmark_id: u64, context: &str) -> Value {
    let int_field = matches!(field, "link_id" | "link_rating");
    let mut value = if int_field { json!(value_intval(&value)) } else { value };
    match field {
        "link_category" => {
            let list: Vec<Value> = match value {
                Value::Array(a) => a,
                Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
                Value::Null => Vec::new(),
                other => vec![other],
            };
            return Value::Array(list.iter().map(|v| json!(rf_core::php::absint(v))).collect());
        }
        "link_visible" => {
            value = json!(to_php_string(&value).chars().filter(|c| matches!(c, 'Y' | 'N' | 'y' | 'n')).collect::<String>());
        }
        "link_target" => {
            let s = to_php_string(&value);
            if !(value.is_string() && (s == "_top" || s == "_blank")) {
                value = json!("");
            }
        }
        _ => {}
    }
    if context == "raw" {
        return value;
    }
    if context == "edit" {
        value = apply_filters(ctx, &format!("edit_{field}"), value, &[json!(bookmark_id)]);
        let s = to_php_string(&value);
        value = json!(crate::users::util::esc_attr(ctx, &s));
        if field == "link_notes" {
            value = json!(crate::users::util::esc_html(ctx, &s));
        }
    } else if context == "db" {
        value = apply_filters(ctx, &format!("pre_{field}"), value, &[]);
    } else {
        value = apply_filters(ctx, field, value, &[json!(bookmark_id), json!(context)]);
        if context == "attribute" {
            value = json!(crate::users::util::esc_attr(ctx, &to_php_string(&value)));
        } else if context == "js" {
            value = json!(crate::users::util::esc_js(ctx, &to_php_string(&value)));
        }
    }
    if int_field {
        value = json!(value_intval(&value));
    }
    value
}

/// `clean_bookmark_cache( $bookmark_id )`.
pub fn clean_bookmark_cache(ctx: &Ctx, link_id: u64) {
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete(&link_id.to_string(), "bookmark");
        c.delete("get_bookmarks", "bookmark");
    }
    crate::terms::clean_object_term_cache(ctx, &[link_id], "link");
}
