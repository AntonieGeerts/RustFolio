//! `WP_REST_Blocks_Controller` (class-wp-rest-blocks-controller.php): the `wp_block`
//! (synced patterns) controller, a [`PostsController`] variant.

use super::posts::PostsController;
use rf_core::{Ctx, Value, json};

/// `get_item_schema()`: raw title/content readable in every context, no `rendered`.
pub fn item_schema(c: &PostsController, ctx: &Ctx) -> Value {
    let mut schema = c.posts_item_schema(ctx);
    for prop in ["title", "content"] {
        if let Some(Value::Object(p)) =
            schema.pointer_mut(&format!("/properties/{prop}/properties"))
        {
            if let Some(Value::Object(raw)) = p.get_mut("raw") {
                raw.insert("context".into(), json!(["view", "edit"]));
            }
            p.shift_remove("rendered");
        }
    }
    schema
}

/// `filter_response_by_context( $data, $context )` additions.
pub fn filter_response_by_context(mut data: Value) -> Value {
    let Value::Object(m) = &mut data else {
        return data;
    };
    for prop in ["title", "content"] {
        if let Some(Value::Object(p)) = m.get_mut(prop) {
            p.shift_remove("rendered");
            if p.is_empty() {
                m.insert(prop.into(), json!([]));
            }
        }
    }
    let status = m
        .get("meta")
        .and_then(|x| x.get("wp_pattern_sync_status"))
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!(""));
    m.insert("wp_pattern_sync_status".into(), status);
    if let Some(Value::Object(meta)) = m.get_mut("meta") {
        meta.shift_remove("wp_pattern_sync_status");
        if meta.is_empty() {
            m.insert("meta".into(), json!([]));
        }
    }
    data
}
