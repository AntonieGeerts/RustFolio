//! Post revisions — port of wp-includes/revision.php: `_wp_post_revision_fields()`,
//! `_wp_post_revision_data()`, `wp_save_post_revision()`,
//! `wp_save_post_revision_on_insert()`, `_wp_put_post_revision()`,
//! `wp_get_post_revision()`, `wp_is_post_revision()`, `wp_is_post_autosave()`,
//! `wp_get_post_autosave()`, `wp_restore_post_revision()`, `wp_delete_post_revision()`,
//! `wp_get_post_revisions()`, `wp_get_latest_revision_id_and_total_count()`,
//! `wp_revisions_enabled()`, `wp_revisions_to_keep()`, and revisioned meta
//! (`wp_post_revision_meta_keys()`, `wp_save_revisioned_meta_fields()`,
//! `wp_restore_post_revision_meta()`, `_wp_copy_post_meta()`,
//! `wp_check_revisioned_meta_fields_have_changed()`).
//! OWNER: content agent.

use crate::meta::{add_metadata, delete_post_meta, get_post_meta, get_registered_meta_keys, metadata_exists, update_post_meta};
use crate::post_types::post_type_supports;
use crate::posts::{get_children, get_post, get_post_type, post_from_value};
use crate::types::Post;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_i64, do_action};
use rf_core::php::{maybe_serialize, to_php_string};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, WpError, json};

/// `_wp_post_revision_fields( $post )` — field → label of the revisioned fields.
pub fn _wp_post_revision_fields(ctx: &Ctx, post: &Value) -> IndexMap<String, String> {
    let fields = json!({"post_title": "Title", "post_content": "Content", "post_excerpt": "Excerpt"});
    let v = apply_filters(ctx, "_wp_post_revision_fields", fields, std::slice::from_ref(post));
    let mut out: IndexMap<String, String> =
        v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default();
    for p in [
        "ID",
        "post_name",
        "post_parent",
        "post_date",
        "post_date_gmt",
        "post_status",
        "post_type",
        "comment_count",
        "post_author",
    ] {
        out.shift_remove(p);
    }
    out
}

/// `_wp_post_revision_data( $post, $autosave )` — the `wp_insert_post()` array for a revision.
pub fn _wp_post_revision_data(ctx: &Ctx, post: &Map<String, Value>, autosave: bool) -> Map<String, Value> {
    let fields = _wp_post_revision_fields(ctx, &Value::Object(post.clone()));
    let mut data = Map::new();
    for (k, v) in post {
        if fields.contains_key(k) {
            data.insert(k.clone(), v.clone());
        }
    }
    let id = post.get("ID").map(to_php_string).unwrap_or_default();
    data.insert("post_parent".into(), post.get("ID").cloned().unwrap_or(json!(0)));
    data.insert("post_status".into(), json!("inherit"));
    data.insert("post_type".into(), json!("revision"));
    data.insert(
        "post_name".into(),
        json!(if autosave { format!("{id}-autosave-v1") } else { format!("{id}-revision-v1") }),
    );
    data.insert("post_date".into(), post.get("post_modified").cloned().unwrap_or(json!("")));
    data.insert("post_date_gmt".into(), post.get("post_modified_gmt").cloned().unwrap_or(json!("")));
    data
}

/// `normalize_whitespace( $str )`.
pub fn normalize_whitespace(s: &str) -> String {
    static NL: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\n+").unwrap());
    static SP: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"[ \t]+").unwrap());
    let s = s.trim_matches(|c| " \t\n\r\0\x0B".contains(c)).replace('\r', "\n");
    let s = NL.replace_all(&s, "\n");
    SP.replace_all(&s, " ").into_owned()
}

/// `wp_save_post_revision_on_insert( $post_id, $post, $update )`.
pub fn wp_save_post_revision_on_insert(ctx: &Ctx, post_id: u64, update: bool) -> RfResult<()> {
    if !update {
        return Ok(());
    }
    if ctx.hooks.borrow().has_filter("post_updated", Some("wp_save_post_revision")).is_none() {
        return Ok(());
    }
    wp_save_post_revision(ctx, post_id).map(|_| ())
}

/// `wp_save_post_revision( $post_id )` — the new revision id, `None` when none was saved.
pub fn wp_save_post_revision(ctx: &Ctx, post_id: u64) -> RfResult<Option<Result<u64, WpError>>> {
    if ctx.constant_bool("DOING_AUTOSAVE", false) {
        return Ok(None);
    }
    if rf_core::hooks::doing_filter(ctx, Some("post_updated"))
        && ctx.hooks.borrow().has_filter("wp_after_insert_post", Some("wp_save_post_revision_on_insert")).is_some()
    {
        return Ok(None);
    }
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    if !post_type_supports(ctx, &post.post_type, "revisions") || post.post_status == "auto-draft" {
        return Ok(None);
    }
    if !wp_revisions_enabled(ctx, &post) {
        return Ok(None);
    }
    let revisions = wp_get_post_revisions(ctx, post_id, &json!({}))?;
    if !revisions.is_empty() {
        let latest = revisions.values().find(|r| r.post_name.contains(&format!("{}-revision", r.post_parent))).cloned();
        if let Some(latest) = latest
            && apply_filters_bool(
                ctx,
                "wp_save_post_revision_check_for_changes",
                true,
                &[latest.to_value(), post.to_value()],
            ) {
                let pv = post.to_value();
                let lv = latest.to_value();
                let mut changed = false;
                for field in _wp_post_revision_fields(ctx, &pv).keys() {
                    let a = normalize_whitespace(&maybe_serialize(pv.get(field).unwrap_or(&Value::Null)));
                    let b = normalize_whitespace(&maybe_serialize(lv.get(field).unwrap_or(&Value::Null)));
                    if a != b {
                        changed = true;
                        break;
                    }
                }
                let changed = apply_filters_bool(ctx, "wp_save_post_revision_post_has_changed", changed, &[lv, pv]);
                if !changed {
                    return Ok(None);
                }
            }
    }
    let ret = _wp_put_post_revision(ctx, &post, false)?;
    let keep = wp_revisions_to_keep(ctx, &post);
    if keep < 0 {
        return Ok(Some(ret));
    }
    let revisions = wp_get_post_revisions(ctx, post_id, &json!({"order": "ASC"}))?;
    let list: Vec<Value> = revisions.values().map(Post::to_value).collect();
    let filtered =
        apply_filters(ctx, "wp_save_post_revision_revisions_before_deletion", Value::Array(list), &[json!(post_id)]);
    let revisions: Vec<Post> =
        filtered.as_array().map(|a| a.iter().filter_map(post_from_value).collect()).unwrap_or_default();
    let delete = revisions.len() as i64 - keep;
    if delete < 1 {
        return Ok(Some(ret));
    }
    for r in revisions.iter().take(delete as usize) {
        if r.post_name.contains("autosave") {
            continue;
        }
        wp_delete_post_revision(ctx, r.id)?;
    }
    Ok(Some(ret))
}

/// `wp_get_post_autosave( $post_id, $user_id )`.
pub fn wp_get_post_autosave(ctx: &Ctx, post_id: u64, user_id: u64) -> RfResult<Option<Post>> {
    let mut args = json!({
        "post_type": "revision", "post_status": "inherit", "post_parent": post_id,
        "name": format!("{post_id}-autosave-v1"), "posts_per_page": 1, "orderby": "date", "order": "DESC",
    });
    if user_id != 0 {
        args["author"] = json!(user_id);
    }
    let ids = crate::posts::query::PostQuery::new(args).get_ids(ctx)?;
    match ids.first() {
        Some(id) => get_post(ctx, *id),
        None => Ok(None),
    }
}

/// `wp_get_post_revision( $post )` — the post when it is a revision.
pub fn wp_get_post_revision(ctx: &Ctx, post_id: u64) -> RfResult<Option<Post>> {
    Ok(get_post(ctx, post_id)?.filter(|p| p.post_type == "revision"))
}

/// `wp_is_post_revision( $post )` — the parent id, `None` for `false`.
pub fn wp_is_post_revision(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    Ok(wp_get_post_revision(ctx, post_id)?.map(|p| p.post_parent))
}

/// `wp_is_post_autosave( $post )` — the parent id, `None` for `false`.
pub fn wp_is_post_autosave(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    Ok(wp_get_post_revision(ctx, post_id)?
        .filter(|p| p.post_name.contains(&format!("{}-autosave", p.post_parent)))
        .map(|p| p.post_parent))
}

/// `_wp_put_post_revision( $post, $autosave )`.
pub fn _wp_put_post_revision(ctx: &Ctx, post: &Post, autosave: bool) -> RfResult<Result<u64, WpError>> {
    _wp_put_post_revision_array(ctx, &post.to_value(), autosave)
}

/// `_wp_put_post_revision( $post, $autosave )` for a post given as a PHP array/object
/// (e.g. the REST autosave controller's prepared post): `ID` must be set, and the fields of
/// `_wp_post_revision_fields()` present in `post` are copied.
pub fn _wp_put_post_revision_array(ctx: &Ctx, post: &Value, autosave: bool) -> RfResult<Result<u64, WpError>> {
    let pv = post.as_object().cloned().unwrap_or_default();
    if pv.is_empty() || !pv.get("ID").is_some_and(rf_core::php::truthy) {
        return Ok(Err(WpError::new("invalid_post", rf_core::l10n::__(ctx, "Invalid post ID.", "default"))));
    }
    if pv.get("post_type").map(to_php_string).as_deref() == Some("revision") {
        return Ok(Err(WpError::new("post_type", rf_core::l10n::__(ctx, "Cannot create a revision of a revision", "default"))));
    }
    let data = _wp_post_revision_data(ctx, &pv, autosave);
    let parent = data.get("post_parent").cloned().unwrap_or(json!(0));
    let id = match crate::posts::wp_insert_post(ctx, &Value::Object(data), true)? {
        Ok(id) => id,
        Err(e) => return Ok(Err(e)),
    };
    if id > 0 {
        do_action(ctx, "_wp_put_post_revision", &[json!(id), parent]);
    }
    Ok(Ok(id))
}

/// `wp_save_revisioned_meta_fields( $revision_id, $post_id )`.
pub fn wp_save_revisioned_meta_fields(ctx: &Ctx, revision_id: u64, post_id: u64) -> RfResult<()> {
    let Some(pt) = get_post_type(ctx, post_id)? else { return Ok(()) };
    for key in wp_post_revision_meta_keys(ctx, &pt) {
        if metadata_exists(ctx, "post", post_id, &key)? {
            _wp_copy_post_meta(ctx, post_id, revision_id, &key)?;
        }
    }
    Ok(())
}

/// `wp_restore_post_revision( $revision, $fields )` — the updated post id; `Ok(None)` for
/// `false`/`null`.
pub fn wp_restore_post_revision(
    ctx: &Ctx,
    revision_id: u64,
    fields: Option<&[&str]>,
) -> RfResult<Option<Result<u64, WpError>>> {
    let Some(rev) = wp_get_post_revision(ctx, revision_id)? else { return Ok(None) };
    let rv = rev.to_value().as_object().cloned().unwrap_or_default();
    let fields: Vec<String> = match fields {
        Some(f) => f.iter().map(|s| s.to_string()).collect(),
        None => _wp_post_revision_fields(ctx, &Value::Object(rv.clone())).keys().cloned().collect(),
    };
    let mut update = Map::new();
    for (k, v) in &rv {
        if fields.contains(k) {
            update.insert(k.clone(), v.clone());
        }
    }
    if update.is_empty() {
        return Ok(None);
    }
    update.insert("ID".into(), json!(rev.post_parent));
    let post_id = match crate::posts::wp_update_post(ctx, &Value::Object(update), true)? {
        Ok(0) => return Ok(None),
        Ok(id) => id,
        Err(e) => return Ok(Some(Err(e))),
    };
    update_post_meta(ctx, post_id, "_edit_last", json!(ctx.current_user_id()), &json!(""))?;
    do_action(ctx, "wp_restore_post_revision", &[json!(post_id), json!(rev.id)]);
    Ok(Some(Ok(post_id)))
}

/// `wp_restore_post_revision_meta( $post_id, $revision_id )`.
pub fn wp_restore_post_revision_meta(ctx: &Ctx, post_id: u64, revision_id: u64) -> RfResult<()> {
    let Some(pt) = get_post_type(ctx, post_id)? else { return Ok(()) };
    for key in wp_post_revision_meta_keys(ctx, &pt) {
        delete_post_meta(ctx, post_id, &key, &json!(""))?;
        _wp_copy_post_meta(ctx, revision_id, post_id, &key)?;
    }
    Ok(())
}

/// `_wp_copy_post_meta( $source_post_id, $target_post_id, $meta_key )`.
pub fn _wp_copy_post_meta(ctx: &Ctx, source: u64, target: u64, meta_key: &str) -> RfResult<()> {
    if let Value::Array(values) = get_post_meta(ctx, source, meta_key, false)? {
        for v in values {
            add_metadata(ctx, "post", target, meta_key, v, false)?;
        }
    }
    Ok(())
}

/// `wp_post_revision_meta_keys( $post_type )`.
pub fn wp_post_revision_meta_keys(ctx: &Ctx, post_type: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for sub in ["", post_type] {
        for (name, args) in get_registered_meta_keys(ctx, "post", sub) {
            if args.revisions_enabled && !keys.contains(&name) {
                keys.push(name);
            } else if !args.revisions_enabled {
                keys.retain(|k| k != &name);
            }
        }
    }
    let v = apply_filters(ctx, "wp_post_revision_meta_keys", json!(keys), &[json!(post_type)]);
    v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()
}

/// `wp_check_revisioned_meta_fields_have_changed( $post_has_changed, $last_revision, $post )`.
pub fn wp_check_revisioned_meta_fields_have_changed(
    ctx: &Ctx,
    post_has_changed: bool,
    last_revision: &Post,
    post: &Post,
) -> RfResult<bool> {
    for key in wp_post_revision_meta_keys(ctx, &post.post_type) {
        if get_post_meta(ctx, post.id, &key, false)? != get_post_meta(ctx, last_revision.id, &key, false)? {
            return Ok(true);
        }
    }
    Ok(post_has_changed)
}

/// `wp_delete_post_revision( $revision )`.
pub fn wp_delete_post_revision(ctx: &Ctx, revision_id: u64) -> RfResult<Option<Post>> {
    let Some(rev) = wp_get_post_revision(ctx, revision_id)? else { return Ok(None) };
    let deleted = crate::posts::wp_delete_post(ctx, rev.id, false)?;
    if deleted.is_some() {
        do_action(ctx, "wp_delete_post_revision", &[json!(rev.id), rev.to_value()]);
    }
    Ok(deleted)
}

/// `wp_get_post_revisions( $post, $args )` — id → revision, newest first by default.
pub fn wp_get_post_revisions(ctx: &Ctx, post_id: u64, args: &Value) -> RfResult<IndexMap<u64, Post>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(IndexMap::new()) };
    if post.id == 0 {
        return Ok(IndexMap::new());
    }
    let mut a = rf_core::util::wp_parse_args(args, &json!({"order": "DESC", "orderby": "date ID", "check_enabled": true}));
    if rf_core::php::truthy(&a["check_enabled"]) && !wp_revisions_enabled(ctx, &post) {
        return Ok(IndexMap::new());
    }
    a["post_parent"] = json!(post.id);
    a["post_type"] = json!("revision");
    a["post_status"] = json!("inherit");
    get_children(ctx, &a)
}

/// `wp_get_latest_revision_id_and_total_count( $post )` → `(latest_id, count)`.
pub fn wp_get_latest_revision_id_and_total_count(ctx: &Ctx, post_id: u64) -> RfResult<Result<(u64, u64), WpError>> {
    let Some(post) = get_post(ctx, post_id)? else {
        return Ok(Err(WpError::new("invalid_post", "Invalid post.")));
    };
    if !wp_revisions_enabled(ctx, &post) {
        return Ok(Err(WpError::new("revisions_not_enabled", "Revisions not enabled.")));
    }
    let db = ctx.db();
    let count = db
        .get_var(
            &format!("SELECT COUNT(*) FROM {} WHERE post_parent = ? AND post_type = 'revision' AND post_status = 'inherit'", db.posts()),
            (post.id,),
        )?
        .map(|s| rf_core::php::intval(&s) as u64)
        .unwrap_or(0);
    if count == 0 {
        return Ok(Ok((0, 0)));
    }
    let ids = crate::posts::query::PostQuery::new(json!({
        "post_parent": post.id, "post_type": "revision", "post_status": "inherit",
        "order": "DESC", "orderby": "date ID", "posts_per_page": 1,
    }))
    .get_ids(ctx)?;
    Ok(Ok((ids.first().copied().unwrap_or(0), count)))
}

/// `WP_POST_REVISIONS` as an integer (`true` → -1, `false` → 0; default `true`).
fn wp_post_revisions_constant(ctx: &Ctx) -> i64 {
    match ctx.cfg().constant("WP_POST_REVISIONS") {
        None => -1,
        Some(v) => match v.trim().to_ascii_lowercase().as_str() {
            "true" => -1,
            "false" | "" => 0,
            other => rf_core::php::intval(other),
        },
    }
}

/// `wp_revisions_to_keep( $post )`.
pub fn wp_revisions_to_keep(ctx: &Ctx, post: &Post) -> i64 {
    let mut num = wp_post_revisions_constant(ctx);
    if !post_type_supports(ctx, &post.post_type, "revisions") {
        num = 0;
    }
    let pv = post.to_value();
    let num = apply_filters_i64(ctx, "wp_revisions_to_keep", num, std::slice::from_ref(&pv));
    apply_filters_i64(ctx, &format!("wp_{}_revisions_to_keep", post.post_type), num, &[pv])
}

/// `wp_revisions_enabled( $post )`.
pub fn wp_revisions_enabled(ctx: &Ctx, post: &Post) -> bool {
    wp_revisions_to_keep(ctx, post) != 0
}

fn log_err<T>(what: &str, r: RfResult<T>) {
    if let Err(e) = r {
        tracing::error!("{what}: {e}");
    }
}

/// `default-filters.php` revision hooks.
pub(crate) fn register_default_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    h.add_action("wp_after_insert_post", "wp_save_post_revision_on_insert", 9, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        let update = args.get(2).is_some_and(rf_core::php::truthy);
        log_err("wp_save_post_revision_on_insert", wp_save_post_revision_on_insert(ctx, id, update));
    });
    h.add_action("post_updated", "wp_save_post_revision", 10, |ctx, args| {
        let id = args.first().map(rf_core::php::absint).unwrap_or(0);
        log_err("wp_save_post_revision", wp_save_post_revision(ctx, id));
    });
    h.add_filter("wp_save_post_revision_post_has_changed", "wp_check_revisioned_meta_fields_have_changed", 10, |ctx, v, args| {
        let (Some(last), Some(post)) = (args.first().and_then(post_from_value), args.get(1).and_then(post_from_value)) else {
            return v;
        };
        match wp_check_revisioned_meta_fields_have_changed(ctx, rf_core::php::truthy(&v), &last, &post) {
            Ok(b) => json!(b),
            Err(e) => {
                tracing::error!("wp_check_revisioned_meta_fields_have_changed: {e}");
                v
            }
        }
    });
    h.add_action("_wp_put_post_revision", "wp_save_revisioned_meta_fields", 10, |ctx, args| {
        let rid = args.first().map(rf_core::php::absint).unwrap_or(0);
        let pid = args.get(1).map(rf_core::php::absint).unwrap_or(0);
        log_err("wp_save_revisioned_meta_fields", wp_save_revisioned_meta_fields(ctx, rid, pid));
    });
    h.add_action("wp_restore_post_revision", "wp_restore_post_revision_meta", 10, |ctx, args| {
        let pid = args.first().map(rf_core::php::absint).unwrap_or(0);
        let rid = args.get(1).map(rf_core::php::absint).unwrap_or(0);
        log_err("wp_restore_post_revision_meta", wp_restore_post_revision_meta(ctx, pid, rid));
    });
}
