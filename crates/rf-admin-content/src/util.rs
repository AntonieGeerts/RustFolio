//! Small shared helpers (thin wrappers over the wave-1/2 crates).

pub use rf_admin::util::*;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};
use rf_models::types::Post;

/// `get_post( $id )` (`None` for 0 / missing).
pub fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    if id == 0 {
        return None;
    }
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

/// `get_the_title( $post )` (rf-query).
pub fn get_the_title(ctx: &Ctx, id: u64) -> String {
    let p = get_post(ctx, id);
    rf_query::post_template::get_the_title(ctx, p.as_ref())
}

/// `get_edit_post_link( $id, $context )` (rf-rewrite); `None` = PHP `null`.
pub fn get_edit_post_link(ctx: &Ctx, id: u64, context: &str) -> Option<String> {
    rf_rewrite::links::get_edit_post_link(ctx, rf_rewrite::links::PostArg::Id(id), context)
}

/// `get_permalink( $id )` (rf-rewrite); empty string for `false`.
pub fn get_permalink(ctx: &Ctx, id: u64) -> String {
    rf_rewrite::links::get_permalink(ctx, rf_rewrite::links::PostArg::Id(id), false).unwrap_or_default()
}

/// `wp_nonce_url( $url, $action )` with the default `_wpnonce` name.
pub fn wp_nonce_url(ctx: &Ctx, url: &str, action: &str) -> String {
    rf_auth::nonces::wp_nonce_url(ctx, url, action, "_wpnonce")
}

/// `wp_create_nonce( $action )`.
pub fn wp_create_nonce(ctx: &Ctx, action: &str) -> String {
    rf_auth::nonces::wp_create_nonce(ctx, action)
}

/// PHP `printf( __( $fmt ), ... )` helper returning the string.
pub fn sprintf_s(fmt: &str, args: &[String]) -> String {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    sprintf(fmt, &refs)
}

/// `EMPTY_TRASH_DAYS` (default 30).
pub fn empty_trash_days(ctx: &Ctx) -> i64 {
    ctx.constant("EMPTY_TRASH_DAYS").map(|v| rf_core::php::value_intval(&v)).unwrap_or(30)
}

/// `(string) $value` of an optional JSON value.
pub fn vs(v: Option<&Value>) -> String {
    v.map(to_php_string).unwrap_or_default()
}

/// The post as a PHP `WP_Post`-like value for hook arguments.
pub fn post_value(p: &Post) -> Value {
    p.to_value()
}

/// A JSON string value.
pub fn js(s: &str) -> Value {
    json!(s)
}
