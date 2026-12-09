//! Deleting and trashing posts — ports of `wp_delete_post()`, `wp_trash_post()`,
//! `wp_untrash_post()`, `wp_trash_post_comments()`, `wp_untrash_post_comments()`,
//! `_reset_front_page_settings_for_post()`, `_reset_privacy_policy_page_for_post()`,
//! `wp_delete_auto_drafts()` and `wp_untrash_post_set_previous_status()`.
//!
//! WordPress returns `WP_Post|false|null`; here `Ok(Some(post))` is the deleted/trashed post
//! and `Ok(None)` stands for both `false` and `null`.

use super::{
    clean_post_cache_for, get_object_taxonomies, get_post, get_post_status, get_post_type, unstick_post,
};
use crate::meta::{add_post_meta, delete_metadata_by_mid, delete_post_meta, get_post_meta};
use crate::post_types::is_post_type_hierarchical;
use crate::types::Post;
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::options::{get_option_i64, update_option};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// `EMPTY_TRASH_DAYS` (wp-config constant, default 30).
pub fn empty_trash_days(ctx: &Ctx) -> i64 {
    ctx.cfg().constant("EMPTY_TRASH_DAYS").map(rf_core::php::intval).unwrap_or(30)
}

fn filter_result(v: Value, post: &Post) -> Option<Post> {
    match v {
        Value::Object(_) => super::post_from_value(&v).or_else(|| Some(post.clone())),
        other if truthy(&other) => Some(post.clone()),
        _ => None,
    }
}

/// `wp_delete_comment( $comment_id, true )` reduced to what deleting a post needs: fires
/// `delete_comment` / `deleted_comment`, re-parents children, removes the comment and its meta.
fn delete_comment_for_post(ctx: &Ctx, comment_id: u64) -> RfResult<()> {
    let db = ctx.db();
    let (c, cm) = (db.comments(), db.commentmeta());
    let Some(row) = db.get_row(&format!("SELECT * FROM {c} WHERE comment_ID = ?"), (comment_id,))? else {
        return Ok(());
    };
    let comment = row.to_value();
    do_action(ctx, "delete_comment", &[json!(comment_id), comment.clone()]);
    let parent = row.u64("comment_parent");
    let children: Vec<String> = db.get_col(&format!("SELECT comment_ID FROM {c} WHERE comment_parent = ?"), (comment_id,))?;
    if !children.is_empty() {
        db.update(&c, &[("comment_parent", DbValue::from(parent))], &[("comment_parent", DbValue::from(comment_id))])?;
        let mut cache = ctx.cache.borrow_mut();
        for ch in &children {
            cache.delete(ch, "comment");
        }
    }
    let mids = db.get_col(&format!("SELECT meta_id FROM {cm} WHERE comment_id = ?"), (comment_id,))?;
    for mid in mids {
        delete_metadata_by_mid(ctx, "comment", rf_core::php::intval(&mid) as u64)?;
    }
    db.delete(&c, &[("comment_ID", DbValue::from(comment_id))])?;
    do_action(ctx, "deleted_comment", &[json!(comment_id), comment]);
    ctx.cache.borrow_mut().delete(&comment_id.to_string(), "comment");
    super::wp_cache_set_last_changed(ctx, "comment");
    Ok(())
}

/// `wp_update_comment_count_now( $post_id )`: recounts approved comments, stores
/// `comment_count`, cleans the post cache and fires `wp_update_comment_count`,
/// `edit_post_{$post_type}` and `edit_post`. `false` when the post does not exist.
pub fn wp_update_comment_count_now(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    if post_id == 0 {
        return Ok(false);
    }
    {
        let mut c = ctx.cache.borrow_mut();
        c.delete("comments-0", "counts");
        c.delete(&format!("comments-{post_id}"), "counts");
    }
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let old = post.comment_count;
    let pre = apply_filters(ctx, "pre_wp_update_comment_count_now", Value::Null, &[json!(old), json!(post_id)]);
    let db = ctx.db();
    let new = if pre.is_null() {
        db.get_var(
            &format!("SELECT COUNT(*) FROM {} WHERE comment_post_ID = ? AND comment_approved = '1'", db.comments()),
            (post_id,),
        )?
        .map(|v| rf_core::php::intval(&v))
        .unwrap_or(0)
    } else {
        rf_core::php::value_intval(&pre)
    };
    db.update(&db.posts(), &[("comment_count", DbValue::Int(new))], &[("ID", DbValue::from(post_id))])?;
    clean_post_cache_for(ctx, &post);
    do_action(ctx, "wp_update_comment_count", &[json!(post_id), json!(new), json!(old)]);
    // PHP passes the post object fetched before the update.
    let pv = post.to_value();
    do_action(ctx, &format!("edit_post_{}", post.post_type), &[json!(post_id), pv.clone()]);
    do_action(ctx, "edit_post", &[json!(post_id), pv]);
    Ok(true)
}

/// `wp_delete_post( $post_id, $force_delete )`.
pub fn wp_delete_post(ctx: &Ctx, post_id: u64, force_delete: bool) -> RfResult<Option<Post>> {
    if post_id == 0 {
        tracing::warn!("wp_delete_post: The post ID must be greater than 0.");
        return Ok(None);
    }
    let db = ctx.db();
    let posts = db.posts();
    if db.get_row(&format!("SELECT * FROM {posts} WHERE ID = ?"), (post_id,))?.is_none() {
        return Ok(None);
    }
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    if !force_delete
        && (post.post_type == "post" || post.post_type == "page")
        && get_post_status(ctx, post_id)?.as_deref() != Some("trash")
        && empty_trash_days(ctx) != 0
    {
        return wp_trash_post(ctx, post_id);
    }
    if post.post_type == "attachment" {
        return crate::attachments::wp_delete_attachment(ctx, post_id, force_delete);
    }
    let check = apply_filters(ctx, "pre_delete_post", Value::Null, &[post.to_value(), json!(force_delete)]);
    if !check.is_null() {
        return Ok(filter_result(check, &post));
    }
    let pv = post.to_value();
    do_action(ctx, "before_delete_post", &[json!(post_id), pv.clone()]);
    delete_post_meta(ctx, post_id, "_wp_trash_meta_status", &json!(""))?;
    delete_post_meta(ctx, post_id, "_wp_trash_meta_time", &json!(""))?;
    super::terms_bridge::delete_object_term_relationships(ctx, post_id, &get_object_taxonomies(ctx, &post.post_type))?;
    let hierarchical = is_post_type_hierarchical(ctx, &post.post_type);
    let mut children: Vec<Post> = Vec::new();
    if hierarchical {
        children = db
            .get_results(&format!("SELECT * FROM {posts} WHERE post_parent = ? AND post_type = ?"), (post_id, post.post_type.as_str()))?
            .iter()
            .map(Post::from_row)
            .collect();
        if !children.is_empty() {
            db.update(
                &posts,
                &[("post_parent", DbValue::from(post.post_parent))],
                &[("post_parent", DbValue::from(post_id)), ("post_type", DbValue::from(post.post_type.as_str()))],
            )?;
        }
    }
    let revision_ids =
        db.get_col(&format!("SELECT ID FROM {posts} WHERE post_parent = ? AND post_type = 'revision'"), (post_id,))?;
    for rid in revision_ids {
        crate::revisions::wp_delete_post_revision(ctx, rf_core::php::intval(&rid) as u64)?;
    }
    db.update(
        &posts,
        &[("post_parent", DbValue::from(post.post_parent))],
        &[("post_parent", DbValue::from(post_id)), ("post_type", DbValue::from("attachment"))],
    )?;
    let comment_ids = db.get_col(
        &format!("SELECT comment_ID FROM {} WHERE comment_post_ID = ? ORDER BY comment_ID DESC", db.comments()),
        (post_id,),
    )?;
    // Comment counting is deferred while the comments are deleted
    // (`wp_defer_comment_counting( true )`), then flushed once for the post.
    let had_comments = !comment_ids.is_empty();
    for cid in comment_ids {
        delete_comment_for_post(ctx, rf_core::php::intval(&cid) as u64)?;
    }
    if had_comments {
        wp_update_comment_count_now(ctx, post_id)?;
    }
    let mids = db.get_col(&format!("SELECT meta_id FROM {} WHERE post_id = ? ", db.postmeta()), (post_id,))?;
    for mid in mids {
        delete_metadata_by_mid(ctx, "post", rf_core::php::intval(&mid) as u64)?;
    }
    do_action(ctx, &format!("delete_post_{}", post.post_type), &[json!(post_id), pv.clone()]);
    do_action(ctx, "delete_post", &[json!(post_id), pv.clone()]);
    let result = db.delete(&posts, &[("ID", DbValue::from(post_id))])?;
    if result == 0 {
        return Ok(None);
    }
    do_action(ctx, &format!("deleted_post_{}", post.post_type), &[json!(post_id), pv.clone()]);
    do_action(ctx, "deleted_post", &[json!(post_id), pv.clone()]);
    clean_post_cache_for(ctx, &post);
    if hierarchical {
        for ch in &children {
            clean_post_cache_for(ctx, ch);
        }
    }
    super::cron::wp_clear_scheduled_hook(ctx, "publish_future_post", &json!([post_id]))?;
    do_action(ctx, "after_delete_post", &[json!(post_id), pv]);
    Ok(Some(post))
}

/// `_reset_front_page_settings_for_post( $post_id )`.
pub fn _reset_front_page_settings_for_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(()) };
    if post.post_type == "page" {
        if get_option_i64(ctx, "page_on_front") == post.id as i64 {
            update_option(ctx, "show_on_front", json!("posts"), None)?;
            update_option(ctx, "page_on_front", json!(0), None)?;
        }
        if get_option_i64(ctx, "page_for_posts") == post.id as i64 {
            update_option(ctx, "page_for_posts", json!(0), None)?;
        }
    }
    unstick_post(ctx, post.id)
}

/// `_reset_privacy_policy_page_for_post( $post_id )`.
pub fn _reset_privacy_policy_page_for_post(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    if get_post_type(ctx, post_id)?.as_deref() == Some("page")
        && get_option_i64(ctx, "wp_page_for_privacy_policy") == post_id as i64
    {
        update_option(ctx, "wp_page_for_privacy_policy", json!(0), None)?;
    }
    Ok(())
}

/// `wp_trash_post( $post_id )`.
pub fn wp_trash_post(ctx: &Ctx, post_id: u64) -> RfResult<Option<Post>> {
    if empty_trash_days(ctx) == 0 {
        return wp_delete_post(ctx, post_id, true);
    }
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    if post.post_status == "trash" {
        return Ok(None);
    }
    let previous_status = post.post_status.clone();
    let check = apply_filters(ctx, "pre_trash_post", Value::Null, &[post.to_value(), json!(previous_status)]);
    if !check.is_null() {
        return Ok(filter_result(check, &post));
    }
    do_action(ctx, "wp_trash_post", &[json!(post_id), json!(previous_status)]);
    add_post_meta(ctx, post_id, "_wp_trash_meta_status", json!(previous_status), false)?;
    add_post_meta(ctx, post_id, "_wp_trash_meta_time", json!(ctx.time()), false)?;
    match super::insert::wp_update_post(ctx, &json!({"ID": post_id, "post_status": "trash"}), true)? {
        Ok(id) if id > 0 => {}
        _ => return Ok(None),
    }
    wp_trash_post_comments(ctx, post_id)?;
    do_action(ctx, "trashed_post", &[json!(post_id), json!(previous_status)]);
    Ok(Some(post))
}

/// `wp_untrash_post( $post_id )`.
pub fn wp_untrash_post(ctx: &Ctx, post_id: u64) -> RfResult<Option<Post>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let post_id = post.id;
    if post.post_status != "trash" {
        return Ok(None);
    }
    let previous_status = to_php_string(&get_post_meta(ctx, post_id, "_wp_trash_meta_status", true)?);
    let check = apply_filters(ctx, "pre_untrash_post", Value::Null, &[post.to_value(), json!(previous_status)]);
    if !check.is_null() {
        return Ok(filter_result(check, &post));
    }
    do_action(ctx, "untrash_post", &[json!(post_id), json!(previous_status)]);
    let new_status = if post.post_type == "attachment" { "inherit" } else { "draft" };
    let post_status =
        apply_filters_str(ctx, "wp_untrash_post_status", new_status, &[json!(post_id), json!(previous_status)]);
    delete_post_meta(ctx, post_id, "_wp_trash_meta_status", &json!(""))?;
    delete_post_meta(ctx, post_id, "_wp_trash_meta_time", &json!(""))?;
    match super::insert::wp_update_post(ctx, &json!({"ID": post_id, "post_status": post_status}), true)? {
        Ok(id) if id > 0 => {}
        _ => return Ok(None),
    }
    wp_untrash_post_comments(ctx, post_id)?;
    do_action(ctx, "untrashed_post", &[json!(post_id), json!(previous_status)]);
    Ok(Some(post))
}

/// `wp_trash_post_comments( $post )` — number of comments updated (`None` = null).
pub fn wp_trash_post_comments(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let post_id = post.id;
    do_action(ctx, "trash_post_comments", &[json!(post_id)]);
    let db = ctx.db();
    let c = db.comments();
    let rows = db.get_results(&format!("SELECT comment_ID, comment_approved FROM {c} WHERE comment_post_ID = ?"), (post_id,))?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut statuses = Map::new();
    for r in &rows {
        statuses.insert(r.s("comment_ID").to_string(), json!(r.s("comment_approved")));
    }
    add_post_meta(ctx, post_id, "_wp_trash_meta_comments_status", Value::Object(statuses.clone()), false)?;
    let n = db.update(&c, &[("comment_approved", DbValue::from("post-trashed"))], &[("comment_post_ID", DbValue::from(post_id))])?;
    {
        let mut cache = ctx.cache.borrow_mut();
        for k in statuses.keys() {
            cache.delete(k, "comment");
        }
    }
    super::wp_cache_set_last_changed(ctx, "comment");
    do_action(ctx, "trashed_post_comments", &[json!(post_id), Value::Object(statuses)]);
    Ok(Some(n))
}

/// `wp_untrash_post_comments( $post )` — `Some(true)` when there was nothing to restore.
pub fn wp_untrash_post_comments(ctx: &Ctx, post_id: u64) -> RfResult<Option<bool>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let post_id = post.id;
    let statuses = get_post_meta(ctx, post_id, "_wp_trash_meta_comments_status", true)?;
    let Some(map) = statuses.as_object().filter(|m| !m.is_empty()).cloned() else {
        return Ok(Some(true));
    };
    do_action(ctx, "untrash_post_comments", &[json!(post_id)]);
    let mut groups: indexmap::IndexMap<String, Vec<i64>> = indexmap::IndexMap::new();
    for (cid, st) in &map {
        groups.entry(to_php_string(st)).or_default().push(rf_core::php::intval(cid));
    }
    let db = ctx.db();
    for (status, ids) in groups {
        let status = if status == "post-trashed" { "0".to_string() } else { status };
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
        db.query(&format!("UPDATE {} SET comment_approved = ? WHERE comment_ID IN ({list})", db.comments()), (status,))?;
    }
    {
        let mut cache = ctx.cache.borrow_mut();
        for k in map.keys() {
            cache.delete(k, "comment");
        }
    }
    super::wp_cache_set_last_changed(ctx, "comment");
    delete_post_meta(ctx, post_id, "_wp_trash_meta_comments_status", &json!(""))?;
    do_action(ctx, "untrashed_post_comments", &[json!(post_id)]);
    Ok(None)
}

/// `wp_delete_auto_drafts()` — force-deletes auto-drafts older than 7 days.
pub fn wp_delete_auto_drafts(ctx: &Ctx) -> RfResult<()> {
    let db = ctx.db();
    let ids = db.get_col(
        &format!("SELECT ID FROM {} WHERE post_status = 'auto-draft' AND DATE_SUB( NOW(), INTERVAL 7 DAY ) > post_date", db.posts()),
        (),
    )?;
    for id in ids {
        wp_delete_post(ctx, rf_core::php::intval(&id) as u64, true)?;
    }
    Ok(())
}

/// `wp_untrash_post_set_previous_status( $new_status, $post_id, $previous_status )`.
pub fn wp_untrash_post_set_previous_status(_new_status: &str, _post_id: u64, previous_status: &str) -> String {
    previous_status.to_string()
}

