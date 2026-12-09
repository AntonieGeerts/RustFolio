//! The WP-Cron functions `wp_install()` and the upgrade routines use, as thin wrappers over
//! rf-core's complete port of `wp-includes/cron.php` ([`rf_core::cron`]) that keep this
//! crate's original signatures (`bool` / count results instead of `CronResult`). New code
//! should call [`rf_core::cron`] directly.
//!
//! The cron array is the PHP structure stored in the `cron` option:
//! `{ "<timestamp>": { "<hook>": { "<md5(serialize(args))>": { schedule, args[, interval] } } }, "version": 2 }`.

use rf_core::cron::{self as core_cron, CronResult};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// `MINUTE_IN_SECONDS`.
pub const MINUTE_IN_SECONDS: i64 = 60;
/// `HOUR_IN_SECONDS`.
pub const HOUR_IN_SECONDS: i64 = 3600;
/// `DAY_IN_SECONDS`.
pub const DAY_IN_SECONDS: i64 = 86400;
/// `WEEK_IN_SECONDS`.
pub const WEEK_IN_SECONDS: i64 = 604800;
/// `MONTH_IN_SECONDS` (30 days).
pub const MONTH_IN_SECONDS: i64 = 2592000;

/// `wp_get_schedules()` — core recurrences plus the `cron_schedules` filter
/// ([`rf_core::cron::wp_get_schedules`]).
pub fn wp_get_schedules(ctx: &Ctx) -> Map<String, Value> {
    core_cron::wp_get_schedules(ctx)
}

/// `md5( serialize( $args ) )` — the event key ([`rf_core::cron::cron_key`]).
pub fn event_key(args: &Value) -> String {
    core_cron::cron_key(args)
}

/// `_get_cron_array()` — the cron option without its `version` key (empty if unset or on
/// a database error, which is logged).
pub fn get_cron_array(ctx: &Ctx) -> Map<String, Value> {
    core_cron::_get_cron_array(ctx).unwrap_or_else(|e| {
        tracing::warn!("_get_cron_array: {e}");
        Map::new()
    })
}

/// `_set_cron_array( $cron )` — stores the array with `version => 2`, autoloaded.
pub fn set_cron_array(ctx: &Ctx, mut cron: Map<String, Value>) -> RfResult<bool> {
    cron.shift_remove("version");
    Ok(core_cron::_set_cron_array(ctx, cron, false)?.ok())
}

/// A count result (`int|false|WP_Error` in PHP) as a number (0 for `false` / errors).
fn count(r: CronResult) -> u64 {
    match r {
        CronResult::Value(v) => rf_core::php::absint(&v),
        CronResult::Bool(b) => b as u64,
        CronResult::Error(_) => 0,
    }
}

/// `wp_schedule_event( $timestamp, $recurrence, $hook, $args )`. Returns `Ok(false)` when
/// the recurrence is unknown or a `pre_schedule_event`/`schedule_event` filter vetoes it.
pub fn wp_schedule_event(
    ctx: &Ctx,
    timestamp: i64,
    recurrence: &str,
    hook: &str,
    args: Value,
) -> RfResult<bool> {
    Ok(core_cron::wp_schedule_event(ctx, &json!(timestamp), recurrence, hook, &args, false)?.ok())
}

/// `wp_schedule_single_event( $timestamp, $hook, $args )` (with the 10-minute duplicate
/// check).
pub fn wp_schedule_single_event(
    ctx: &Ctx,
    timestamp: i64,
    hook: &str,
    args: Value,
) -> RfResult<bool> {
    Ok(core_cron::wp_schedule_single_event(ctx, &json!(timestamp), hook, &args, false)?.ok())
}

/// `wp_unschedule_event( $timestamp, $hook, $args )`.
pub fn wp_unschedule_event(ctx: &Ctx, timestamp: i64, hook: &str, args: &Value) -> RfResult<bool> {
    Ok(core_cron::wp_unschedule_event(ctx, &json!(timestamp), hook, args, false)?.ok())
}

/// `wp_clear_scheduled_hook( $hook, $args )` — returns the number of unscheduled events.
pub fn wp_clear_scheduled_hook(ctx: &Ctx, hook: &str, args: &Value) -> RfResult<u64> {
    Ok(count(core_cron::wp_clear_scheduled_hook(ctx, hook, args, false)?))
}

/// `wp_unschedule_hook( $hook )` — removes every event of a hook regardless of args;
/// returns the number of removed events.
pub fn wp_unschedule_hook(ctx: &Ctx, hook: &str) -> RfResult<u64> {
    Ok(count(core_cron::wp_unschedule_hook(ctx, hook, false)?))
}

/// `wp_get_scheduled_event( $hook, $args )` (next occurrence) — the event object
/// (`hook`, `timestamp`, `schedule`, `args`[, `interval`]) or `None` (database errors are
/// logged and give `None`).
pub fn wp_get_scheduled_event(ctx: &Ctx, hook: &str, args: &Value) -> Option<Value> {
    match core_cron::wp_get_scheduled_event(ctx, hook, args, None) {
        Ok(ev) => ev.map(|e| e.to_value()),
        Err(e) => {
            tracing::warn!("wp_get_scheduled_event: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_args_key() {
        assert_eq!(event_key(&json!([])), "40cd750bba9870f18aada2478b24840a");
    }
}
