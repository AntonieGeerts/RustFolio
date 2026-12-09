//! WP-Cron: a complete port of `wp-includes/cron.php` plus the body of `wp-cron.php`
//! ([`run_cron_jobs`]; the route handler lives in rf-login).
//!
//! The `cron` option keeps PHP's layout, `[timestamp => [hook => [md5(serialize(args)) =>
//! ['schedule' => string|false, 'args' => array, 'interval'?]]], 'version' => 2]`, so events
//! scheduled by PHP WordPress and by RustFolio are interchangeable.
//!
//! `spawn_cron()` fires a non-blocking loopback `wp_remote_post()` to
//! `wp-cron.php?doing_wp_cron=<lock>` (through [`CronBridges::http_post`] when installed);
//! `wp_cron()` (hooked to `init` by the entry-script crate) schedules `_wp_cron()` for the
//! `shutdown` action like PHP.

use crate::hooks::{add_action, apply_filters, apply_filters_bool, current_filter, did_action, do_action};
use crate::links::site_url;
use crate::options::{delete_transient, get_option, get_transient, set_transient, update_option};
use crate::php::{serialize, to_php_string, truthy, value_intval};
use crate::util::sprintf;
use crate::{Ctx, Map, RfResult, Value, WpError, json};
use std::cmp::Ordering;
use std::sync::Arc;

/// `__( $text )` in the default domain.
fn __(ctx: &Ctx, text: &str) -> String {
    crate::l10n::__(ctx, text, "default")
}

/// `(ctx, url, timeout, sslverify) -> Some(sent)`; `None` = not handled (use
/// `wp_remote_post()`).
pub type CronHttpPostFn = Arc<dyn Fn(&Ctx, &str, f64, bool) -> Option<bool> + Send + Sync>;
/// `(ctx, location, status) -> wp_redirect()` result.
pub type CronRedirectFn = Arc<dyn Fn(&Ctx, &str, u16) -> RfResult<bool> + Send + Sync>;

/// Pluggable parts of the cron runner (app registry slot).
#[derive(Default, Clone)]
pub struct CronBridges {
    /// The loopback request of `spawn_cron()`. Default: non-blocking `wp_remote_post()`.
    pub http_post: Option<CronHttpPostFn>,
    /// `wp_redirect()` for `ALTERNATE_WP_CRON` (rf-auth's). Default: a minimal port
    /// (`wp_redirect` / `wp_redirect_status` / `x_redirect_by` filters, `Location` header).
    pub redirect: Option<CronRedirectFn>,
}

/// `MINUTE_IN_SECONDS`.
const MINUTE_IN_SECONDS: i64 = 60;
/// `HOUR_IN_SECONDS`.
const HOUR_IN_SECONDS: i64 = 3600;
/// `DAY_IN_SECONDS`.
const DAY_IN_SECONDS: i64 = 86_400;
/// `WEEK_IN_SECONDS`.
const WEEK_IN_SECONDS: i64 = 604_800;

/// The cron array without its `version` key: `timestamp => hook => key => event data`.
pub type CronArray = Map<String, Value>;

/// A cron event (`stdClass` with `hook`, `timestamp`, `schedule`, `args` and `interval`).
#[derive(Debug, Clone, PartialEq)]
pub struct CronEvent {
    pub hook: String,
    pub timestamp: i64,
    /// `false` for single events.
    pub schedule: Option<String>,
    pub args: Value,
    pub interval: Option<i64>,
}

impl CronEvent {
    /// The `stdClass` passed to filters.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("hook".into(), json!(self.hook));
        m.insert("timestamp".into(), json!(self.timestamp));
        m.insert("schedule".into(), self.schedule.as_ref().map(|s| json!(s)).unwrap_or(Value::Bool(false)));
        m.insert("args".into(), self.args.clone());
        if let Some(i) = self.interval {
            m.insert("interval".into(), json!(i));
        }
        Value::Object(m)
    }

    /// Back from a filtered `stdClass`; `None` for a falsy value.
    pub fn from_value(v: &Value) -> Option<CronEvent> {
        if !truthy(v) || !v.is_object() {
            return None;
        }
        let schedule = match v.get("schedule") {
            Some(s) if truthy(s) => Some(to_php_string(s)),
            _ => None,
        };
        Some(CronEvent {
            hook: v.get("hook").map(to_php_string).unwrap_or_default(),
            timestamp: v.get("timestamp").map(value_intval).unwrap_or(0),
            schedule,
            args: v.get("args").cloned().unwrap_or(json!([])),
            interval: v.get("interval").filter(|i| !i.is_null()).map(value_intval),
        })
    }
}

/// Result of the scheduling functions: PHP's `bool|WP_Error` (or a `pre_*` filter value).
#[derive(Debug, Clone, PartialEq)]
pub enum CronResult {
    Bool(bool),
    Error(WpError),
    /// A non-boolean value returned by a `pre_*` short-circuit filter (or a count).
    Value(Value),
}

impl CronResult {
    /// Truthiness of the PHP return value.
    pub fn ok(&self) -> bool {
        match self {
            CronResult::Bool(b) => *b,
            CronResult::Error(_) => false,
            CronResult::Value(v) => truthy(v),
        }
    }
}

/// `md5( serialize( $args ) )`.
pub fn cron_key(args: &Value) -> String {
    crate::util::md5_hex(serialize(args).as_bytes())
}

fn is_numeric_ts(ts: &Value) -> Option<i64> {
    match ts {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let t = s.trim();
            t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().map(|f| f as i64))
        }
        _ => None,
    }
}

fn invalid_ts(ctx: &Ctx, wp_error: bool) -> CronResult {
    if wp_error {
        CronResult::Error(WpError::new("invalid_timestamp", __(ctx, "Event timestamp must be a valid Unix timestamp.")))
    } else {
        CronResult::Bool(false)
    }
}

/// The shared `pre_*` short-circuit handling.
fn handle_pre(ctx: &Ctx, pre: Value, wp_error: bool, code: &str, message: &str) -> CronResult {
    if wp_error && pre == Value::Bool(false) {
        return CronResult::Error(WpError::new(code, __(ctx, message)));
    }
    if let Some(e) = WpError::from_value(&pre) {
        if !wp_error {
            return CronResult::Bool(false);
        }
        return CronResult::Error(e);
    }
    match pre {
        Value::Bool(b) => CronResult::Bool(b),
        other => CronResult::Value(other),
    }
}

/// `strnatcasecmp()` for cron timestamps.
fn natcmp(a: &str, b: &str) -> Ordering {
    match (a.parse::<i64>(), b.parse::<i64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

fn sort_crons(crons: &mut CronArray) {
    let mut entries: Vec<(String, Value)> = std::mem::take(crons).into_iter().collect();
    entries.sort_by(|a, b| natcmp(&a.0, &b.0));
    crons.extend(entries);
}

fn obj_mut<'a>(m: &'a mut Map<String, Value>, k: &str) -> &'a mut Map<String, Value> {
    let e = m.entry(k.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !e.is_object() {
        *e = Value::Object(Map::new());
    }
    e.as_object_mut().expect("object")
}

fn has_event(crons: &CronArray, ts: &str, hook: &str, key: &str) -> bool {
    crons.get(ts).and_then(|c| c.get(hook)).and_then(|h| h.get(key)).is_some_and(|v| !v.is_null())
}

/// `wp_schedule_single_event( $timestamp, $hook, $args, $wp_error )`. Hooks:
/// `pre_schedule_event`, `schedule_event`.
pub fn wp_schedule_single_event(ctx: &Ctx, timestamp: &Value, hook: &str, args: &Value, wp_error: bool) -> RfResult<CronResult> {
    let Some(ts) = is_numeric_ts(timestamp).filter(|t| *t > 0) else { return Ok(invalid_ts(ctx, wp_error)) };
    let event = CronEvent { hook: hook.to_string(), timestamp: ts, schedule: None, args: args.clone(), interval: None };
    let pre = apply_filters(ctx, "pre_schedule_event", Value::Null, &[event.to_value(), json!(wp_error)]);
    if !pre.is_null() {
        return Ok(handle_pre(ctx, pre, wp_error, "pre_schedule_event_false", "A plugin prevented the event from being scheduled."));
    }
    let mut crons = _get_cron_array(ctx)?;
    let key = cron_key(&event.args);
    let now = ctx.time();
    let min_timestamp = if event.timestamp < now + 10 * MINUTE_IN_SECONDS { 0 } else { event.timestamp - 10 * MINUTE_IN_SECONDS };
    let max_timestamp = if event.timestamp < now { now + 10 * MINUTE_IN_SECONDS } else { event.timestamp + 10 * MINUTE_IN_SECONDS };
    let mut duplicate = false;
    for (event_ts, cron) in &crons {
        let ets = event_ts.parse::<i64>().unwrap_or(0);
        if ets < min_timestamp {
            continue;
        }
        if ets > max_timestamp {
            break;
        }
        if cron.get(&event.hook).and_then(|h| h.get(&key)).is_some_and(|v| !v.is_null()) {
            duplicate = true;
            break;
        }
    }
    if duplicate {
        return Ok(if wp_error {
            CronResult::Error(WpError::new("duplicate_event", __(ctx, "A duplicate event already exists.")))
        } else {
            CronResult::Bool(false)
        });
    }
    let filtered = apply_filters(ctx, "schedule_event", event.to_value(), &[]);
    let Some(event) = CronEvent::from_value(&filtered) else {
        return Ok(if wp_error {
            CronResult::Error(WpError::new("schedule_event_false", __(ctx, "A plugin disallowed this event.")))
        } else {
            CronResult::Bool(false)
        });
    };
    let mut data = Map::new();
    data.insert("schedule".into(), event.schedule.as_ref().map(|s| json!(s)).unwrap_or(Value::Bool(false)));
    data.insert("args".into(), event.args.clone());
    if let Some(i) = event.interval {
        data.insert("interval".into(), json!(i));
    }
    obj_mut(obj_mut(&mut crons, &event.timestamp.to_string()), &event.hook).insert(key, Value::Object(data));
    sort_crons(&mut crons);
    _set_cron_array(ctx, crons, wp_error)
}

/// `wp_schedule_event( $timestamp, $recurrence, $hook, $args, $wp_error )`. Hooks:
/// `pre_schedule_event`, `schedule_event`.
pub fn wp_schedule_event(
    ctx: &Ctx,
    timestamp: &Value,
    recurrence: &str,
    hook: &str,
    args: &Value,
    wp_error: bool,
) -> RfResult<CronResult> {
    let Some(ts) = is_numeric_ts(timestamp).filter(|t| *t > 0) else { return Ok(invalid_ts(ctx, wp_error)) };
    let schedules = wp_get_schedules(ctx);
    let Some(sched) = schedules.get(recurrence) else {
        return Ok(if wp_error {
            CronResult::Error(WpError::new("invalid_schedule", __(ctx, "Event schedule does not exist.")))
        } else {
            CronResult::Bool(false)
        });
    };
    let interval = sched.get("interval").map(value_intval).unwrap_or(0);
    let event = CronEvent {
        hook: hook.to_string(),
        timestamp: ts,
        schedule: Some(recurrence.to_string()),
        args: args.clone(),
        interval: Some(interval),
    };
    let pre = apply_filters(ctx, "pre_schedule_event", Value::Null, &[event.to_value(), json!(wp_error)]);
    if !pre.is_null() {
        return Ok(handle_pre(ctx, pre, wp_error, "pre_schedule_event_false", "A plugin prevented the event from being scheduled."));
    }
    let filtered = apply_filters(ctx, "schedule_event", event.to_value(), &[]);
    let Some(event) = CronEvent::from_value(&filtered) else {
        return Ok(if wp_error {
            CronResult::Error(WpError::new("schedule_event_false", __(ctx, "A plugin disallowed this event.")))
        } else {
            CronResult::Bool(false)
        });
    };
    let key = cron_key(&event.args);
    let mut crons = _get_cron_array(ctx)?;
    let mut data = Map::new();
    data.insert("schedule".into(), event.schedule.as_ref().map(|s| json!(s)).unwrap_or(Value::Bool(false)));
    data.insert("args".into(), event.args.clone());
    data.insert("interval".into(), event.interval.map(|i| json!(i)).unwrap_or(Value::Null));
    obj_mut(obj_mut(&mut crons, &event.timestamp.to_string()), &event.hook).insert(key, Value::Object(data));
    sort_crons(&mut crons);
    _set_cron_array(ctx, crons, wp_error)
}

/// `wp_reschedule_event( $timestamp, $recurrence, $hook, $args, $wp_error )`. Hook:
/// `pre_reschedule_event`.
pub fn wp_reschedule_event(
    ctx: &Ctx,
    timestamp: &Value,
    recurrence: &str,
    hook: &str,
    args: &Value,
    wp_error: bool,
) -> RfResult<CronResult> {
    let Some(ts) = is_numeric_ts(timestamp).filter(|t| *t > 0) else { return Ok(invalid_ts(ctx, wp_error)) };
    let schedules = wp_get_schedules(ctx);
    let mut interval = schedules.get(recurrence).and_then(|s| s.get("interval")).map(value_intval).unwrap_or(0);
    if interval == 0
        && let Some(ev) = wp_get_scheduled_event(ctx, hook, args, Some(ts))?
            && let Some(i) = ev.interval {
                interval = i;
            }
    let event = CronEvent {
        hook: hook.to_string(),
        timestamp: ts,
        schedule: Some(recurrence.to_string()),
        args: args.clone(),
        interval: Some(interval),
    };
    let pre = apply_filters(ctx, "pre_reschedule_event", Value::Null, &[event.to_value(), json!(wp_error)]);
    if !pre.is_null() {
        return Ok(handle_pre(
            ctx,
            pre,
            wp_error,
            "pre_reschedule_event_false",
            "A plugin prevented the event from being rescheduled.",
        ));
    }
    if interval == 0 {
        return Ok(if wp_error {
            CronResult::Error(WpError::new("invalid_schedule", __(ctx, "Event schedule does not exist.")))
        } else {
            CronResult::Bool(false)
        });
    }
    let now = ctx.time();
    let next = if ts >= now { now + interval } else { now + (interval - ((now - ts) % interval)) };
    wp_schedule_event(ctx, &json!(next), recurrence, hook, args, wp_error)
}

/// `wp_unschedule_event( $timestamp, $hook, $args, $wp_error )`. Hook: `pre_unschedule_event`.
pub fn wp_unschedule_event(ctx: &Ctx, timestamp: &Value, hook: &str, args: &Value, wp_error: bool) -> RfResult<CronResult> {
    let Some(ts) = is_numeric_ts(timestamp).filter(|t| *t > 0) else { return Ok(invalid_ts(ctx, wp_error)) };
    let pre = apply_filters(
        ctx,
        "pre_unschedule_event",
        Value::Null,
        &[json!(ts), json!(hook), args.clone(), json!(wp_error)],
    );
    if !pre.is_null() {
        return Ok(handle_pre(
            ctx,
            pre,
            wp_error,
            "pre_unschedule_event_false",
            "A plugin prevented the event from being unscheduled.",
        ));
    }
    let mut crons = _get_cron_array(ctx)?;
    let key = cron_key(args);
    let tss = ts.to_string();
    if let Some(Value::Object(at)) = crons.get_mut(&tss) {
        if let Some(Value::Object(h)) = at.get_mut(hook) {
            h.shift_remove(&key);
        }
        if at.get(hook).is_some_and(|h| !truthy(h)) {
            at.shift_remove(hook);
        }
    }
    if crons.get(&tss).is_some_and(|c| !truthy(c)) {
        crons.shift_remove(&tss);
    }
    _set_cron_array(ctx, crons, wp_error)
}

/// `wp_clear_scheduled_hook( $hook, $args, $wp_error )`: unschedules every event of the hook
/// with these arguments; returns the number of events removed. Hook: `pre_clear_scheduled_hook`.
pub fn wp_clear_scheduled_hook(ctx: &Ctx, hook: &str, args: &Value, wp_error: bool) -> RfResult<CronResult> {
    let pre = apply_filters(ctx, "pre_clear_scheduled_hook", Value::Null, &[json!(hook), args.clone(), json!(wp_error)]);
    if !pre.is_null() {
        return Ok(handle_pre(ctx, pre, wp_error, "pre_clear_scheduled_hook_false", "A plugin prevented the hook from being cleared."));
    }
    let crons = _get_cron_array(ctx)?;
    if crons.is_empty() {
        return Ok(CronResult::Value(json!(0)));
    }
    let key = cron_key(args);
    let mut results = vec![];
    for (ts, cron) in &crons {
        if cron.get(hook).and_then(|h| h.get(&key)).is_some_and(|v| !v.is_null()) {
            results.push(wp_unschedule_event(ctx, &json!(ts), hook, args, true)?);
        }
    }
    let errors: Vec<&WpError> = results.iter().filter_map(|r| if let CronResult::Error(e) = r { Some(e) } else { None }).collect();
    if !errors.is_empty() {
        if wp_error {
            let mut error = WpError::default();
            for e in errors {
                error.merge_from(e);
            }
            return Ok(CronResult::Error(error));
        }
        return Ok(CronResult::Bool(false));
    }
    Ok(CronResult::Value(json!(results.len())))
}

/// `wp_unschedule_hook( $hook, $wp_error )`: removes every event of the hook regardless of
/// arguments; returns the number removed. Hook: `pre_unschedule_hook`.
pub fn wp_unschedule_hook(ctx: &Ctx, hook: &str, wp_error: bool) -> RfResult<CronResult> {
    let pre = apply_filters(ctx, "pre_unschedule_hook", Value::Null, &[json!(hook), json!(wp_error)]);
    if !pre.is_null() {
        return Ok(handle_pre(ctx, pre, wp_error, "pre_unschedule_hook_false", "A plugin prevented the hook from being cleared."));
    }
    let mut crons = _get_cron_array(ctx)?;
    if crons.is_empty() {
        return Ok(CronResult::Value(json!(0)));
    }
    let mut results: Vec<usize> = vec![];
    let keys: Vec<String> = crons.keys().cloned().collect();
    for ts in keys {
        if let Some(Value::Object(at)) = crons.get_mut(&ts) {
            if let Some(h) = at.get(hook).filter(|h| truthy(h)) {
                results.push(h.as_object().map(|o| o.len()).or_else(|| h.as_array().map(|a| a.len())).unwrap_or(1));
            }
            at.shift_remove(hook);
        }
        if crons.get(&ts).is_some_and(|c| !truthy(c)) {
            crons.shift_remove(&ts);
        }
    }
    // If the results are empty (zero events to unschedule), no attempt to update the cron
    // array is made.
    if results.is_empty() {
        return Ok(CronResult::Value(json!(0)));
    }
    let set = _set_cron_array(ctx, crons, wp_error)?;
    if set == CronResult::Bool(true) {
        return Ok(CronResult::Value(json!(results.iter().sum::<usize>())));
    }
    Ok(set)
}

/// `wp_get_scheduled_event( $hook, $args, $timestamp )`. Hook: `pre_get_scheduled_event`
/// (a non-event filter value yields `None`).
pub fn wp_get_scheduled_event(ctx: &Ctx, hook: &str, args: &Value, timestamp: Option<i64>) -> RfResult<Option<CronEvent>> {
    let pre = apply_filters(
        ctx,
        "pre_get_scheduled_event",
        Value::Null,
        &[json!(hook), args.clone(), timestamp.map(|t| json!(t)).unwrap_or(Value::Null)],
    );
    if !pre.is_null() {
        return Ok(CronEvent::from_value(&pre));
    }
    let crons = _get_cron_array(ctx)?;
    if crons.is_empty() {
        return Ok(None);
    }
    let key = cron_key(args);
    let ts = match timestamp.filter(|t| *t != 0) {
        None => {
            let next = crons
                .iter()
                .find(|(_, cron)| cron.get(hook).and_then(|h| h.get(&key)).is_some_and(|v| !v.is_null()))
                .map(|(ts, _)| ts.clone());
            match next {
                Some(n) if n != "0" => n,
                _ => return Ok(None),
            }
        }
        Some(t) => {
            let t = t.to_string();
            if !has_event(&crons, &t, hook, &key) {
                return Ok(None);
            }
            t
        }
    };
    let data = &crons[&ts][hook][&key];
    let schedule = data.get("schedule").filter(|s| truthy(s)).map(to_php_string);
    Ok(Some(CronEvent {
        hook: hook.to_string(),
        timestamp: ts.parse().unwrap_or(0),
        schedule,
        args: args.clone(),
        interval: data.get("interval").filter(|i| !i.is_null()).map(value_intval),
    }))
}

/// `wp_next_scheduled( $hook, $args )`: the next timestamp or `None` (PHP `false`). Hook:
/// `wp_next_scheduled`.
pub fn wp_next_scheduled(ctx: &Ctx, hook: &str, args: &Value) -> RfResult<Option<i64>> {
    let Some(ev) = wp_get_scheduled_event(ctx, hook, args, None)? else { return Ok(None) };
    let v = apply_filters(ctx, "wp_next_scheduled", json!(ev.timestamp), &[ev.to_value(), json!(hook), args.clone()]);
    Ok(if truthy(&v) { Some(value_intval(&v)) } else { None })
}

/// Per-request cron flags: `DOING_CRON` and the `doing_wp_cron` lock value.
#[derive(Debug, Clone, Default)]
pub struct CronRequest {
    /// `define( 'DOING_CRON', true )` (set by the `wp-cron.php` runner).
    pub doing_cron: bool,
}

/// `wp_doing_cron()`. Hook: `wp_doing_cron`.
pub fn wp_doing_cron(ctx: &Ctx) -> bool {
    let doing = wp_doing_cron_constant(ctx);
    apply_filters_bool(ctx, "wp_doing_cron", doing, &[])
}

fn now_micro() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn lock_timeout(ctx: &Ctx) -> f64 {
    ctx.constant("WP_CRON_LOCK_TIMEOUT").map(|v| value_intval(&v) as f64).unwrap_or(MINUTE_IN_SECONDS as f64)
}

/// PHP `(float)` cast of a transient string.
fn floatval(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => {
            let t = s.trim_start();
            let end = t
                .char_indices()
                .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || ((*c == '-' || *c == '+') && *i == 0) || *c == 'e' || *c == 'E')
                .map(|(i, c)| i + c.len_utf8())
                .last()
                .unwrap_or(0);
            t[..end].parse().unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

/// `sprintf( '%.22F', $gmt_time )`.
pub fn cron_lock_value(gmt_time: f64) -> String {
    format!("{gmt_time:.22}")
}

/// `wp_remote_post( $url, array( 'timeout' => $timeout, 'blocking' => false, 'sslverify' => ... ) )`
/// (`! is_wp_error( $result )`), or [`CronBridges::http_post`].
fn remote_post_nonblocking(ctx: &Ctx, url: &str, timeout: f64, sslverify: bool) -> bool {
    if let Some(f) = ctx.reg::<CronBridges>().and_then(|b| b.http_post.clone())
        && let Some(sent) = f(ctx, url, timeout, sslverify)
    {
        return sent;
    }
    let args = crate::http_api::HttpArgs { timeout: Some(timeout), blocking: false, sslverify, ..Default::default() };
    crate::http_api::wp_remote_post(ctx, url, args).is_ok()
}

/// `wp_redirect( $location, $status )` for `ALTERNATE_WP_CRON` (see [`CronBridges::redirect`]).
fn cron_redirect(ctx: &Ctx, location: &str, status: u16) -> RfResult<bool> {
    if let Some(f) = ctx.reg::<CronBridges>().and_then(|b| b.redirect.clone()) {
        return f(ctx, location, status);
    }
    let location = crate::hooks::apply_filters_str(ctx, "wp_redirect", location, &[json!(status)]);
    let status = crate::hooks::apply_filters_i64(ctx, "wp_redirect_status", i64::from(status), &[json!(location)]);
    if location.is_empty() {
        return Ok(false);
    }
    ctx.status(u16::try_from(status).unwrap_or(302));
    let by = apply_filters(ctx, "x_redirect_by", json!("WordPress"), &[json!(status), json!(location)]);
    if let Value::String(by) = by {
        ctx.header("X-Redirect-By", &by);
    }
    ctx.header("Location", &location);
    Ok(true)
}

/// `spawn_cron( $gmt_time )`: starts the runner with a loopback request when an event is
/// due and no other runner holds the lock. Hooks: `cron_request`, `https_local_ssl_verify`.
pub fn spawn_cron(ctx: &Ctx, gmt_time: f64) -> RfResult<bool> {
    let gmt_time = if gmt_time == 0.0 { now_micro() } else { gmt_time };
    if wp_doing_cron_constant(ctx) || ctx.req.get.get("doing_wp_cron").is_some() {
        return Ok(false);
    }
    // Get the cron lock, which is a Unix timestamp of when the last cron was spawned and
    // has not finished running. Multiple processes on multiple web servers can run this.
    let mut lock = floatval(&get_transient(ctx, "doing_cron"));
    if lock > gmt_time + 10.0 * MINUTE_IN_SECONDS as f64 {
        lock = 0.0;
    }
    // Don't run if another process is currently running it or more than once every 60 sec.
    if lock + lock_timeout(ctx) > gmt_time {
        return Ok(false);
    }
    let crons = wp_get_ready_cron_jobs(ctx)?;
    if crons.is_empty() {
        return Ok(false);
    }
    if crons.keys().next().and_then(|k| k.parse::<f64>().ok()).is_some_and(|k| k > gmt_time) {
        return Ok(false);
    }
    let doing_wp_cron = cron_lock_value(gmt_time);
    if ctx.constant_bool("ALTERNATE_WP_CRON", false) {
        if ctx.req.method != "GET" || ctx.constant_bool("DOING_AJAX", false) || ctx.constant_bool("XMLRPC_REQUEST", false) {
            return Ok(false);
        }
        set_transient(ctx, "doing_cron", json!(doing_wp_cron), 0)?;
        let location = crate::util::add_query_arg(&[("doing_wp_cron", Some(doing_wp_cron.as_str()))], &ctx.request_uri());
        cron_redirect(ctx, &location, 302)?;
        ctx.echo(" ");
        // The rest of the request is the cron run (PHP flushes the redirect first).
        run_cron_jobs(ctx, Some(doing_wp_cron))?;
        ctx.exit(None);
        return Ok(true);
    }
    set_transient(ctx, "doing_cron", json!(doing_wp_cron), 0)?;
    let cron_url = crate::util::add_query_arg(&[("doing_wp_cron", Some(doing_wp_cron.as_str()))], &site_url(ctx, "wp-cron.php"));
    let sslverify = apply_filters_bool(ctx, "https_local_ssl_verify", false, &[json!(cron_url)]);
    let request = apply_filters(
        ctx,
        "cron_request",
        json!({
            "url": cron_url,
            "key": doing_wp_cron,
            "args": {"timeout": 0.01, "blocking": false, "sslverify": sslverify},
        }),
        &[json!(doing_wp_cron)],
    );
    let url = request.get("url").map(to_php_string).unwrap_or_default();
    let timeout = request.pointer("/args/timeout").and_then(Value::as_f64).unwrap_or(0.01);
    let sslverify = request.pointer("/args/sslverify").is_some_and(truthy);
    Ok(remote_post_nonblocking(ctx, &url, timeout, sslverify))
}

/// `defined( 'DOING_CRON' )`: the `wp-cron.php` request (`ReqEnv::doing_cron`), the runner
/// flag or a wp-config constant.
pub fn wp_doing_cron_constant(ctx: &Ctx) -> bool {
    ctx.env().doing_cron || ctx.st::<CronRequest>().borrow().doing_cron || ctx.defined("DOING_CRON")
}

/// `wp_cron()` (hooked to `init` unless `DOING_CRON`): runs `_wp_cron()` on `wp_loaded`
/// (`ALTERNATE_WP_CRON`) or on `shutdown`.
pub fn wp_cron(ctx: &Ctx) {
    if ctx.constant_bool("ALTERNATE_WP_CRON", false) {
        if did_action(ctx, "wp_loaded") > 0 {
            run_wp_cron_hook(ctx);
        } else {
            add_action(ctx, "wp_loaded", "_wp_cron", 20, |c, _| run_wp_cron_hook(c));
        }
    } else if current_filter(ctx).as_deref() == Some("shutdown") {
        run_wp_cron_hook(ctx);
    } else {
        add_action(ctx, "shutdown", "_wp_cron", 10, |c, _| run_wp_cron_hook(c));
    }
}

fn run_wp_cron_hook(ctx: &Ctx) {
    if let Err(e) = _wp_cron(ctx) {
        tracing::warn!("_wp_cron: {e}");
    }
}

/// `_wp_cron()`: spawns the runner when an event is due. Returns PHP's `int|false`
/// (`None` for `false`).
pub fn _wp_cron(ctx: &Ctx) -> RfResult<Option<usize>> {
    if ctx.request_uri().contains("/wp-cron.php") || ctx.constant_bool("DISABLE_WP_CRON", false) {
        return Ok(Some(0));
    }
    let crons = wp_get_ready_cron_jobs(ctx)?;
    if crons.is_empty() {
        return Ok(Some(0));
    }
    let gmt_time = now_micro();
    if crons.keys().next().and_then(|k| k.parse::<f64>().ok()).is_some_and(|k| k > gmt_time) {
        return Ok(Some(0));
    }
    let schedules = wp_get_schedules(ctx);
    let mut results = vec![];
    'outer: for (ts, cronhooks) in &crons {
        if ts.parse::<f64>().unwrap_or(0.0) > gmt_time {
            break;
        }
        let hooks: Vec<&String> = match cronhooks {
            Value::Object(m) => m.keys().collect(),
            _ => vec![],
        };
        for hook in hooks {
            // `$schedules[ $hook ]['callback']`: RustFolio schedules carry no PHP callables;
            // a `rf_cron_schedule_callback` filter can veto spawning for a hook.
            if schedules.get(hook).is_some_and(|s| s.get("callback").is_some())
                && !apply_filters_bool(ctx, "rf_cron_schedule_callback", true, &[json!(hook)])
            {
                continue;
            }
            results.push(spawn_cron(ctx, gmt_time)?);
            break 'outer;
        }
    }
    if results.contains(&false) {
        return Ok(None);
    }
    Ok(Some(results.len()))
}

/// `wp_get_schedules()`: `name => ['interval' => seconds, 'display' => label]`. Hook:
/// `cron_schedules`.
pub fn wp_get_schedules(ctx: &Ctx) -> Map<String, Value> {
    let mut core = Map::new();
    core.insert("hourly".into(), json!({"interval": HOUR_IN_SECONDS, "display": __(ctx, "Once Hourly")}));
    core.insert("twicedaily".into(), json!({"interval": 12 * HOUR_IN_SECONDS, "display": __(ctx, "Twice Daily")}));
    core.insert("daily".into(), json!({"interval": DAY_IN_SECONDS, "display": __(ctx, "Once Daily")}));
    core.insert("weekly".into(), json!({"interval": WEEK_IN_SECONDS, "display": __(ctx, "Once Weekly")}));
    // array_merge( apply_filters( 'cron_schedules', array() ), $schedules ).
    let mut out = match apply_filters(ctx, "cron_schedules", json!({}), &[]) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    for (k, v) in core {
        out.insert(k, v);
    }
    out
}

/// `wp_get_schedule( $hook, $args )`: the recurrence name or `false`. Hook: `get_schedule`.
pub fn wp_get_schedule(ctx: &Ctx, hook: &str, args: &Value) -> RfResult<Value> {
    let schedule = match wp_get_scheduled_event(ctx, hook, args, None)? {
        Some(ev) => ev.schedule.map(|s| json!(s)).unwrap_or(Value::Bool(false)),
        None => Value::Bool(false),
    };
    Ok(apply_filters(ctx, "get_schedule", schedule, &[json!(hook), args.clone()]))
}

/// `wp_get_ready_cron_jobs()`: the due part of the cron array. Hook: `pre_get_ready_cron_jobs`.
pub fn wp_get_ready_cron_jobs(ctx: &Ctx) -> RfResult<CronArray> {
    let pre = apply_filters(ctx, "pre_get_ready_cron_jobs", Value::Null, &[]);
    if !pre.is_null() {
        return Ok(match pre {
            Value::Object(m) => m,
            _ => Map::new(),
        });
    }
    let crons = _get_cron_array(ctx)?;
    let gmt_time = now_micro();
    let mut results = Map::new();
    for (ts, hooks) in crons {
        if ts.parse::<f64>().unwrap_or(0.0) > gmt_time {
            break;
        }
        results.insert(ts, hooks);
    }
    Ok(results)
}

/// `_get_cron_array()`: the `cron` option without `version` (upgraded when needed).
pub fn _get_cron_array(ctx: &Ctx) -> RfResult<CronArray> {
    let cron = get_option(ctx, "cron");
    let mut cron = match cron {
        Value::Object(m) => m,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => return Ok(Map::new()),
    };
    if !cron.contains_key("version") {
        cron = _upgrade_cron_array(ctx, Value::Object(cron))?;
    }
    cron.shift_remove("version");
    Ok(cron)
}

/// `_set_cron_array( $cron, $wp_error )`: stores the array with `version => 2` (autoloaded).
pub fn _set_cron_array(ctx: &Ctx, mut cron: CronArray, wp_error: bool) -> RfResult<CronResult> {
    cron.insert("version".into(), json!(2));
    let result = update_option(ctx, "cron", Value::Object(cron), Some(true))?;
    if wp_error && !result {
        return Ok(CronResult::Error(WpError::new("could_not_set", __(ctx, "The cron event list could not be saved."))));
    }
    Ok(CronResult::Bool(result))
}

/// `_upgrade_cron_array( $cron )`: converts a version-1 array (events keyed by hook only).
pub fn _upgrade_cron_array(ctx: &Ctx, cron: Value) -> RfResult<CronArray> {
    if cron.get("version") == Some(&json!(2)) {
        return Ok(cron.as_object().cloned().unwrap_or_default());
    }
    let mut new_cron = Map::new();
    if let Value::Object(m) = &cron {
        for (ts, hooks) in m {
            if let Value::Object(hm) = hooks {
                for (hook, args) in hm {
                    let key = cron_key(args.get("args").unwrap_or(&json!([])));
                    obj_mut(obj_mut(&mut new_cron, ts), hook).insert(key, args.clone());
                }
            }
        }
    }
    new_cron.insert("version".into(), json!(2));
    update_option(ctx, "cron", Value::Object(new_cron.clone()), Some(true))?;
    Ok(new_cron)
}

/// `_get_cron_lock()` of `wp-cron.php`: the `doing_cron` transient read straight from the
/// database (bypassing caches); `None` for PHP's `0`.
fn _get_cron_lock(ctx: &Ctx) -> RfResult<Option<String>> {
    let db = ctx.db();
    Ok(db
        .get_row(&format!("SELECT option_value FROM {} WHERE option_name = ? LIMIT 1", db.options()), ("_transient_doing_cron",))?
        .map(|r| r.s("option_value").to_string()))
}

/// The body of `wp-cron.php` after `wp-load.php`: runs the due events (rescheduling the
/// recurring ones) while this process holds the `doing_cron` lock. `doing_wp_cron` is the
/// lock value already set by the caller (`ALTERNATE_WP_CRON`); otherwise `$_GET['doing_wp_cron']`
/// or a fresh lock is used. Hooks: each event hook, `cron_reschedule_event_error`,
/// `cron_unschedule_event_error`.
pub fn run_cron_jobs(ctx: &Ctx, doing_wp_cron: Option<String>) -> RfResult<()> {
    ctx.st::<CronRequest>().borrow_mut().doing_cron = true;
    let crons = wp_get_ready_cron_jobs(ctx)?;
    if crons.is_empty() {
        return Ok(());
    }
    let gmt_time = now_micro();
    let transient = get_transient(ctx, "doing_cron");
    let mut doing_cron_transient: Option<String> = if truthy(&transient) { Some(to_php_string(&transient)) } else { None };
    let doing_wp_cron = match doing_wp_cron.filter(|s| !s.is_empty() && s != "0") {
        Some(d) => d,
        None => match ctx.req.query("doing_wp_cron").filter(|s| !s.is_empty() && *s != "0") {
            Some(g) => g.to_string(),
            None => {
                if let Some(t) = &doing_cron_transient
                    && floatval(&json!(t)) + lock_timeout(ctx) > gmt_time {
                        return Ok(());
                    }
                let d = cron_lock_value(now_micro());
                doing_cron_transient = Some(d.clone());
                set_transient(ctx, "doing_cron", json!(d), 0)?;
                d
            }
        },
    };
    // The cron lock: a Unix timestamp from when the cron was spawned.
    if doing_cron_transient.as_deref() != Some(doing_wp_cron.as_str()) {
        return Ok(());
    }
    for (ts, cronhooks) in &crons {
        if ts.parse::<f64>().unwrap_or(0.0) > gmt_time {
            break;
        }
        let Value::Object(hooks) = cronhooks else { continue };
        for (hook, keys) in hooks {
            let Value::Object(keys) = keys else { continue };
            for v in keys.values() {
                let args = v.get("args").cloned().unwrap_or(json!([]));
                if let Some(schedule) = v.get("schedule").filter(|s| truthy(s)).map(to_php_string)
                    && let CronResult::Error(e) = wp_reschedule_event(ctx, &json!(ts), &schedule, hook, &args, true)? {
                        log_cron_error(ctx, "Cron reschedule event error for hook: %1$s, Error code: %2$s, Error message: %3$s, Data: %4$s", hook, &e, v);
                        do_action(ctx, "cron_reschedule_event_error", &[e.to_value(), json!(hook), v.clone()]);
                    }
                if let CronResult::Error(e) = wp_unschedule_event(ctx, &json!(ts), hook, &args, true)? {
                    log_cron_error(ctx, "Cron unschedule event error for hook: %1$s, Error code: %2$s, Error message: %3$s, Data: %4$s", hook, &e, v);
                    do_action(ctx, "cron_unschedule_event_error", &[e.to_value(), json!(hook), v.clone()]);
                }
                let call_args: Vec<Value> = match &args {
                    Value::Array(a) => a.clone(),
                    Value::Object(m) => m.values().cloned().collect(),
                    Value::Null => vec![],
                    other => vec![other.clone()],
                };
                do_action(ctx, hook, &call_args);
                // If the hook ran too long and another cron process stole the lock, quit.
                if _get_cron_lock(ctx)?.as_deref() != Some(doing_wp_cron.as_str()) {
                    return Ok(());
                }
            }
        }
    }
    if _get_cron_lock(ctx)?.as_deref() == Some(doing_wp_cron.as_str()) {
        delete_transient(ctx, "doing_cron")?;
    }
    Ok(())
}

fn log_cron_error(ctx: &Ctx, fmt: &str, hook: &str, e: &WpError, v: &Value) {
    let msg = sprintf(
        &__(ctx, fmt),
        &[hook, e.get_error_code(), e.get_error_message(), &crate::util::wp_json_encode(v)],
    );
    tracing::error!("{msg}");
}
