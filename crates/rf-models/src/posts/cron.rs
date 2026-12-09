//! The WP-Cron event API used by the post lifecycle (`publish_future_post`, `do_pings`).
//!
//! Thin, signature-compatible wrappers over [`rf_core::cron`] (the complete port of
//! wp-includes/cron.php): `wp_schedule_single_event`, `wp_unschedule_event`,
//! `wp_clear_scheduled_hook`, `wp_next_scheduled`, `_get_cron_array`, `_set_cron_array`.
//! New code should call `rf_core::cron` directly; these remain for existing callers.

use rf_core::cron::{self, CronResult};
use rf_core::php::value_intval;
use rf_core::{Ctx, Map, RfResult, Value, json};

/// `_get_cron_array()` — timestamp → (hook → (key → event)), without `version`.
pub fn _get_cron_array(ctx: &Ctx) -> Map<String, Value> {
    cron::_get_cron_array(ctx).unwrap_or_default()
}

/// `_set_cron_array( $cron )`.
pub fn _set_cron_array(ctx: &Ctx, crons: Map<String, Value>) -> RfResult<bool> {
    Ok(cron::_set_cron_array(ctx, crons, false)?.ok())
}

/// `wp_schedule_single_event( $timestamp, $hook, $args )`. Returns false for duplicates
/// (same hook and args within 10 minutes) or when a filter vetoes the event.
pub fn wp_schedule_single_event(ctx: &Ctx, timestamp: i64, hook: &str, args: Value) -> RfResult<bool> {
    Ok(cron::wp_schedule_single_event(ctx, &json!(timestamp), hook, &args, false)?.ok())
}

/// `wp_unschedule_event( $timestamp, $hook, $args )`.
pub fn wp_unschedule_event(ctx: &Ctx, timestamp: i64, hook: &str, args: &Value) -> RfResult<bool> {
    Ok(cron::wp_unschedule_event(ctx, &json!(timestamp), hook, args, false)?.ok())
}

/// `wp_clear_scheduled_hook( $hook, $args )` — number of events removed.
pub fn wp_clear_scheduled_hook(ctx: &Ctx, hook: &str, args: &Value) -> RfResult<usize> {
    Ok(match cron::wp_clear_scheduled_hook(ctx, hook, args, false)? {
        CronResult::Value(v) => value_intval(&v).max(0) as usize,
        CronResult::Bool(true) => 1,
        _ => 0,
    })
}

/// `wp_next_scheduled( $hook, $args )` — timestamp of the next event, if any.
pub fn wp_next_scheduled(ctx: &Ctx, hook: &str, args: &Value) -> Option<i64> {
    match cron::wp_next_scheduled(ctx, hook, args) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("wp_next_scheduled({hook}): {e}");
            None
        }
    }
}
