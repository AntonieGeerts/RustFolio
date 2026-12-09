//! The parts of wp-includes/post-thumbnail-template.php the blocks need:
//! `update_post_thumbnail_cache()` and `get_the_post_thumbnail()`.

use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};
use rf_query::WpQuery;
use std::rc::Rc;

/// `update_post_thumbnail_cache( $wp_query )` (`None` = the global `$wp_query`).
pub fn update_post_thumbnail_cache(ctx: &Ctx, wp_query: Option<&Rc<WpQuery>>) {
    let q = match wp_query {
        Some(q) => q.clone(),
        None => rf_query::main_query(ctx),
    };
    if q.data().thumbnails_cached {
        return;
    }
    let parent_post_ids: Vec<u64> = q.posts().iter().map(|p| p.id).collect();
    if let Err(e) = rf_query::query::prime_post_caches(ctx, &parent_post_ids, false, true) {
        tracing::warn!("update_post_thumbnail_cache: {e}");
    }
    let mut thumb_ids: Vec<u64> = Vec::new();
    for id in &parent_post_ids {
        if let Ok(Some(t)) = rf_models::attachments::get_post_thumbnail_id(ctx, *id)
            && t > 0
        {
            thumb_ids.push(t as u64);
        }
    }
    if !thumb_ids.is_empty()
        && let Err(e) = rf_query::query::prime_post_caches(ctx, &thumb_ids, false, true)
    {
        tracing::warn!("update_post_thumbnail_cache: {e}");
    }
    q.data_mut().thumbnails_cached = true;
}

/// `get_the_post_thumbnail( $post, $size, $attr )`. `post` = `None` (or `Some(0)`) for the
/// global post;
/// `size` is a PHP size value (`'post-thumbnail'` or `array( w, h )`); `attr` an array or
/// query string.
pub fn get_the_post_thumbnail(ctx: &Ctx, post: Option<u64>, size: &Value, attr: &Value) -> String {
    let post = match post {
        Some(id) => rf_query::post_template::post_by_id(ctx, id),
        None => rf_query::global_post(ctx),
    };
    let Some(post) = post else { return String::new() };
    let post_thumbnail_id = rf_models::attachments::get_post_thumbnail_id(ctx, post.id).ok().flatten().unwrap_or(0);
    let size = apply_filters(ctx, "post_thumbnail_size", size.clone(), &[json!(post.id)]);
    let html = if post_thumbnail_id != 0 {
        do_action(ctx, "begin_fetch_post_thumbnail_html", &[json!(post.id), json!(post_thumbnail_id), size.clone()]);
        if rf_query::conditionals::in_the_loop(ctx) {
            update_post_thumbnail_cache(ctx, None);
        }
        let sz = rf_media::sizes::size_from_value(&size);
        let html = rf_media::img::wp_get_attachment_image(ctx, post_thumbnail_id.max(0) as u64, &sz, false, attr).unwrap_or_default();
        do_action(ctx, "end_fetch_post_thumbnail_html", &[json!(post.id), json!(post_thumbnail_id), size.clone()]);
        html
    } else {
        String::new()
    };
    to_php_string(&apply_filters(
        ctx,
        "post_thumbnail_html",
        Value::String(html),
        &[json!(post.id), json!(post_thumbnail_id), size, attr.clone()],
    ))
}
