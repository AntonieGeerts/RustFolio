//! WordPress date/time APIs from `wp-includes/functions.php` and `formatting.php`:
//! `wp_date()`, `date_i18n()`, `mysql2date()`, `current_time()`, `current_datetime()`,
//! `wp_timezone()`, `wp_timezone_string()`, `wp_maybe_decline_date()`,
//! `get_weekstartend()`, `wp_checkdate()`, `mysql_to_rfc3339()`,
//! `get_gmt_from_date()`, `get_date_from_gmt()`, `iso8601_timezone_to_offset()`,
//! `iso8601_to_datetime()`, `wp_timezone_override_offset()`.

use crate::datetime::{DateTime, TimeZone, checkdate, local_seconds};
use crate::l10n::{_x, get_locale};
use crate::locale::wp_locale;
use crate::state::option;
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str};
use rf_core::php::{floatval, intval, is_numeric, to_php_string, value_intval};
use rf_core::{Ctx, Value, json};

/// `DATE_RFC2822` / `DATE_RSS`.
pub const DATE_RFC2822: &str = "D, d M Y H:i:s O";

/// The current time as `(seconds, microseconds)` — the request time
/// (`$_SERVER['REQUEST_TIME_FLOAT']`), consistent with `Ctx::time()`.
pub fn now(ctx: &Ctx) -> (i64, u32) {
    let secs = ctx.request_time;
    let frac = (ctx.request_time_float - secs as f64).clamp(0.0, 0.999_999);
    (secs, (frac * 1_000_000.0) as u32)
}

/// `wp_timezone_string()`: the `timezone_string` option or a `±HH:MM` offset built from
/// `gmt_offset`.
pub fn wp_timezone_string(ctx: &Ctx) -> String {
    let tz = option(ctx, "timezone_string");
    if rf_core::php::truthy(&tz) {
        return to_php_string(&tz);
    }
    let offset = value_floatval(&option(ctx, "gmt_offset"));
    let hours = offset.trunc() as i64;
    let minutes = offset - hours as f64;
    let sign = if offset < 0.0 { '-' } else { '+' };
    let abs_hour = hours.abs();
    let abs_mins = (minutes * 60.0).abs() as i64;
    format!("{sign}{abs_hour:02}:{abs_mins:02}")
}

/// `(float)` cast of an option value.
fn value_floatval(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => *b as i64 as f64,
        Value::String(s) => floatval(s),
        _ => 0.0,
    }
}

/// `wp_timezone_override_offset()`: the current UTC offset in hours of the
/// `timezone_string` option, rounded to two decimals; `None` (PHP `false`) when the option
/// is empty or not a valid zone. Hooked to `pre_option_gmt_offset` by [`crate::register`].
pub fn wp_timezone_override_offset(ctx: &Ctx) -> Option<f64> {
    let tz = option(ctx, "timezone_string");
    if !rf_core::php::truthy(&tz) {
        return None;
    }
    let zone = TimeZone::new(&to_php_string(&tz))?;
    let dt = DateTime::from_timestamp(now(ctx).0, zone);
    Some(crate::number::php_round(f64::from(dt.get_offset()) / 3600.0, 2))
}

/// `wp_timezone()`: the site's time zone (UTC if the stored zone is invalid, where PHP
/// would throw).
pub fn wp_timezone(ctx: &Ctx) -> TimeZone {
    TimeZone::new(&wp_timezone_string(ctx)).unwrap_or_else(TimeZone::utc)
}

/// `current_time( 'timestamp' | 'U', $gmt )`: unix time, plus `gmt_offset` hours unless `gmt`.
pub fn current_time_timestamp(ctx: &Ctx, gmt: bool) -> i64 {
    if gmt {
        ctx.time()
    } else {
        ctx.time() + (value_floatval(&option(ctx, "gmt_offset")) * 3600.0) as i64
    }
}

/// `current_time( $type, $gmt )`: `mysql` (`Y-m-d H:i:s`), `timestamp`/`U` (as a string)
/// or any PHP date format.
pub fn current_time(ctx: &Ctx, kind: &str, gmt: bool) -> String {
    if kind == "timestamp" || kind == "U" {
        return current_time_timestamp(ctx, gmt).to_string();
    }
    let format = if kind == "mysql" { "Y-m-d H:i:s" } else { kind };
    let tz = if gmt { TimeZone::utc() } else { wp_timezone(ctx) };
    let (s, us) = now(ctx);
    DateTime { ts: s, us, tz }.format(format)
}

/// `current_time( 'mysql', $gmt )` (`Y-m-d H:i:s`).
pub fn current_time_mysql(ctx: &Ctx, gmt: bool) -> String {
    current_time(ctx, "mysql", gmt)
}

/// `date_create_immutable_from_format( $format, $datetime, $timezone )` with the request time
/// as "now" (see [`crate::timelib::date_create_from_format`] for the supported format
/// characters). `None` where PHP returns `false`.
pub fn date_create_immutable_from_format(ctx: &Ctx, format: &str, datetime: &str, tz: &TimeZone) -> Option<DateTime> {
    crate::timelib::date_create_from_format(format, datetime, tz, now(ctx))
}

/// `date_create_immutable_from_format( 'Y-m-d H:i:s', $datetime, $timezone )`: strict parsing
/// of a MySQL `DATETIME` string as used by `get_post_datetime()` and the feed functions
/// (`None` for malformed strings such as `2024-01-05T10:20:30` or `2024-01-05 10:20`;
/// out-of-range parts overflow like PHP, e.g. `0000-00-00 00:00:00` → `-0001-11-30`).
pub fn date_create_from_mysql(datetime: &str, tz: &TimeZone) -> Option<DateTime> {
    // Every field is in the format, so "now" is never consulted.
    crate::timelib::date_create_from_format("Y-m-d H:i:s", datetime, tz, (0, 0))
}

/// `current_datetime()`: now in the site's time zone.
pub fn current_datetime(ctx: &Ctx) -> DateTime {
    let (s, us) = now(ctx);
    DateTime { ts: s, us, tz: wp_timezone(ctx) }
}

/// `addcslashes( $s, '\\A..Za..z' )`.
fn addcslashes_letters(s: &str, out: &mut Vec<u8>) {
    for b in s.bytes() {
        if b == b'\\' || b.is_ascii_alphabetic() {
            out.push(b'\\');
        }
        out.push(b);
    }
}

/// `wp_date( $format, $timestamp, $timezone )`: formats a unix timestamp in the site's
/// (or the given) time zone with localized month/weekday names and meridiems
/// (filter `wp_date`).
pub fn wp_date(ctx: &Ctx, format: &str, timestamp: Option<i64>, timezone: Option<&TimeZone>) -> String {
    let timestamp = timestamp.unwrap_or_else(|| ctx.time());
    let timezone = match timezone {
        Some(t) => t.clone(),
        None => wp_timezone(ctx),
    };
    let datetime = DateTime::from_timestamp(timestamp, timezone.clone());
    let loc = wp_locale(ctx);
    // PHP reassigns `$format` to the `r`-unpacked format, which the filter then receives.
    let mut filter_format = format.to_string();
    let date = if loc.month.is_empty() || loc.weekday.is_empty() {
        datetime.format(format)
    } else {
        // Unpack the shorthand `r` format (not preceded by a backslash).
        let fb = format.as_bytes();
        let mut unpacked: Vec<u8> = Vec::with_capacity(fb.len());
        for (i, &b) in fb.iter().enumerate() {
            if b == b'r' && (i == 0 || fb[i - 1] != b'\\') {
                unpacked.extend_from_slice(DATE_RFC2822.as_bytes());
            } else {
                unpacked.push(b);
            }
        }
        let p = datetime.parts();
        let month = loc.get_month(p.month).to_string();
        let weekday = loc.get_weekday(p.weekday as usize).to_string();
        let mut new_format: Vec<u8> = Vec::with_capacity(unpacked.len() * 2);
        let len = unpacked.len();
        let mut i = 0;
        while i < len {
            match unpacked[i] {
                b'D' => addcslashes_letters(loc.get_weekday_abbrev(&weekday), &mut new_format),
                b'F' => addcslashes_letters(&month, &mut new_format),
                b'l' => addcslashes_letters(&weekday, &mut new_format),
                b'M' => addcslashes_letters(loc.get_month_abbrev(&month), &mut new_format),
                b'a' => addcslashes_letters(loc.get_meridiem(if p.hour >= 12 { "pm" } else { "am" }), &mut new_format),
                b'A' => addcslashes_letters(loc.get_meridiem(if p.hour >= 12 { "PM" } else { "AM" }), &mut new_format),
                b'\\' => {
                    new_format.push(b'\\');
                    // If character follows a slash, we add it without translating.
                    i += 1;
                    if i < len {
                        new_format.push(unpacked[i]);
                    }
                }
                other => new_format.push(other),
            }
            i += 1;
        }
        let new_format = String::from_utf8_lossy(&new_format).into_owned();
        let unpacked = String::from_utf8_lossy(&unpacked).into_owned();
        let date = datetime.format(&new_format);
        let date = wp_maybe_decline_date(ctx, &date, &unpacked);
        filter_format = unpacked;
        date
    };
    apply_filters_str(ctx, "wp_date", date, &[json!(filter_format), json!(timestamp), json!(timezone.get_name())])
}

/// `wp_maybe_decline_date( $date, $format )`: switches month names to the genitive case
/// for locales that need it (`decline months names: on or off` = `on`), plus the
/// Catalan `de` contraction.
pub fn wp_maybe_decline_date(ctx: &Ctx, date: &str, format: &str) -> String {
    let mut date = date.to_string();
    if _x(ctx, "off", "decline months names: on or off", "default") == "on" {
        let loc = wp_locale(ctx);
        static FMT1: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"[dj]\.? F").unwrap());
        static DATE1: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\b\d{1,2}\.? [^\d ]+\b").unwrap());
        let decline = if !format.is_empty() { FMT1.is_match(format) } else { DATE1.is_match(&date) };
        // PHP overwrites `$months` with the first block's regex patterns, so when that block
        // ran, the second block's patterns are built from those and can never match.
        let first_block_ran = decline;
        if decline {
            for (key, month) in &loc.month {
                if let Ok(re) = regex::Regex::new(&format!(r" {}\b", regex::escape(month))) {
                    let genitive = loc.month_genitive.get(key).cloned().unwrap_or_default();
                    date = re.replace_all(&date, regex::NoExpand(&format!(" {genitive}"))).into_owned();
                }
            }
        }
        static FMT2: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"F [dj]").unwrap());
        static DATE2: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\b[^\d ]+ \d{1,2}(st|nd|rd|th)?\b").unwrap());
        let decline = if !format.is_empty() { FMT2.is_match(format) } else { DATE2.is_match(date.trim()) };
        if decline && !first_block_ran {
            for (key, month) in &loc.month {
                if let Ok(re) =
                    regex::Regex::new(&format!(r"\b{} (\d{{1,2}})(st|nd|rd|th)?([-–]\d{{1,2}})?(st|nd|rd|th)?\b", regex::escape(month)))
                {
                    let genitive = loc.month_genitive.get(key).cloned().unwrap_or_default();
                    date = re
                        .replace_all(&date, |c: &regex::Captures<'_>| {
                            format!("{}{} {}", c.get(1).map_or("", |m| m.as_str()), c.get(3).map_or("", |m| m.as_str()), genitive)
                        })
                        .into_owned();
                }
            }
        }
    }
    if get_locale(ctx) == "ca" {
        static CA: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?i) de ([ao])").unwrap());
        date = CA.replace_all(&date, " d'$1").into_owned();
    }
    date
}

/// `date_i18n( $format, $timestamp_with_offset, $gmt )`: like [`wp_date`] but taking a
/// timestamp that already includes the site's offset (legacy). `None` = current time
/// (filter `date_i18n`).
pub fn date_i18n(ctx: &Ctx, format: &str, timestamp_with_offset: Option<i64>, gmt: bool) -> String {
    let timestamp = timestamp_with_offset.unwrap_or_else(|| current_time_timestamp(ctx, gmt));
    let date = if format == "U" {
        timestamp.to_string()
    } else if gmt && timestamp_with_offset.is_none() {
        wp_date(ctx, format, None, Some(&TimeZone::utc()))
    } else if timestamp_with_offset.is_none() {
        wp_date(ctx, format, None, None)
    } else {
        // The timestamp is a sum of UTC time and the site offset: read it as a local time.
        let local_time = DateTime::from_timestamp(timestamp, TimeZone::utc()).format("Y-m-d H:i:s");
        let timezone = wp_timezone(ctx);
        let ts = DateTime::create(&local_time, &timezone, now(ctx)).map(|d| d.ts).unwrap_or(timestamp);
        wp_date(ctx, format, Some(ts), Some(&timezone))
    };
    apply_filters_str(ctx, "date_i18n", date, &[json!(format), json!(timestamp), json!(gmt)])
}

/// `mysql2date( $format, $date, $translate )`: converts a MySQL date string (in the
/// site's time zone) to another format. `G`/`U` return the offset-summed timestamp.
/// `None` (PHP `false`) for empty or unparseable dates.
pub fn mysql2date(ctx: &Ctx, format: &str, date: &str, translate: bool) -> Option<String> {
    if date.is_empty() || date == "0" {
        return None;
    }
    let timezone = wp_timezone(ctx);
    let datetime = DateTime::create(date, &timezone, now(ctx))?;
    if format == "G" || format == "U" {
        return Some((datetime.get_timestamp() + datetime.get_offset() as i64).to_string());
    }
    if translate {
        return Some(wp_date(ctx, format, Some(datetime.get_timestamp()), Some(&timezone)));
    }
    Some(datetime.format(format))
}

/// `mysql_to_rfc3339( $date_string )` (`Y-m-d\TH:i:s`, no zone).
pub fn mysql_to_rfc3339(ctx: &Ctx, date_string: &str) -> Option<String> {
    mysql2date(ctx, "Y-m-d\\TH:i:s", date_string, false)
}

/// `get_gmt_from_date( $date_string, $format )`: site-local date → UTC.
pub fn get_gmt_from_date(ctx: &Ctx, date_string: &str, format: &str) -> String {
    match DateTime::create(date_string, &wp_timezone(ctx), now(ctx)) {
        Some(d) => d.with_timezone(TimeZone::utc()).format(format),
        None => DateTime::from_timestamp(0, TimeZone::utc()).format(format),
    }
}

/// `get_date_from_gmt( $date_string, $format )`: UTC date → site-local.
pub fn get_date_from_gmt(ctx: &Ctx, date_string: &str, format: &str) -> String {
    match DateTime::create(date_string, &TimeZone::utc(), now(ctx)) {
        Some(d) => d.with_timezone(wp_timezone(ctx)).format(format),
        None => DateTime::from_timestamp(0, TimeZone::utc()).format(format),
    }
}

/// `iso8601_timezone_to_offset( $timezone )`: `Z` or `±hhmm` → seconds.
pub fn iso8601_timezone_to_offset(timezone: &str) -> f64 {
    if timezone == "Z" {
        return 0.0;
    }
    let sign = if timezone.starts_with('+') { 1.0 } else { -1.0 };
    let sub = |start: usize, len: usize| -> &str {
        let b = timezone.as_bytes();
        let s = start.min(b.len());
        let e = (start + len).min(b.len());
        timezone.get(s..e).unwrap_or("")
    };
    let hours = intval(sub(1, 2)) as f64;
    let minutes = intval(sub(3, 4)) as f64 / 60.0;
    sign * 3600.0 * (hours + minutes)
}

/// `iso8601_to_datetime( $date_string, $timezone )` (`user` or `gmt`) → `Y-m-d H:i:s`.
pub fn iso8601_to_datetime(ctx: &Ctx, date_string: &str, timezone: &str) -> Option<String> {
    let timezone = timezone.to_ascii_lowercase();
    let wp_tz = wp_timezone(ctx);
    let datetime = DateTime::create(date_string, &wp_tz, now(ctx))?;
    match timezone.as_str() {
        "gmt" => Some(datetime.with_timezone(TimeZone::utc()).format("Y-m-d H:i:s")),
        "user" => Some(datetime.with_timezone(wp_tz).format("Y-m-d H:i:s")),
        _ => None,
    }
}

/// Result of [`get_weekstartend`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeekStartEnd {
    pub start: i64,
    pub end: i64,
}

/// PHP `mktime()` with the default (UTC) time zone, including two-digit-year handling.
pub fn mktime(hour: i64, minute: i64, second: i64, month: i64, day: i64, year: i64) -> i64 {
    let year = if (0..70).contains(&year) {
        year + 2000
    } else if (70..=100).contains(&year) {
        year + 1900
    } else {
        year
    };
    local_seconds(year, month, day, hour, minute, second)
}

/// `get_weekstartend( $mysqlstring, $start_of_week )`: unix start/end of the week that
/// contains the date (`start_of_week` defaults to the option).
pub fn get_weekstartend(ctx: &Ctx, mysqlstring: &str, start_of_week: Option<i64>) -> WeekStartEnd {
    let sub = |s: usize, l: usize| -> &str { mysqlstring.get(s.min(mysqlstring.len())..(s + l).min(mysqlstring.len())).unwrap_or("") };
    let day = mktime(0, 0, 0, intval(sub(5, 2)), intval(sub(8, 2)), intval(sub(0, 4)));
    let mut weekday = (day.div_euclid(86_400) + 4).rem_euclid(7);
    let start_of_week = start_of_week.unwrap_or_else(|| value_intval(&option(ctx, "start_of_week")));
    if weekday < start_of_week {
        weekday += 7;
    }
    let start = day - 86_400 * (weekday - start_of_week);
    let end = start + 604_800 - 1;
    WeekStartEnd { start, end }
}

/// `wp_checkdate( $month, $day, $year, $source_date )` (filter `wp_checkdate`).
pub fn wp_checkdate(ctx: &Ctx, month: &str, day: &str, year: &str, source_date: &str) -> bool {
    let mut ok = false;
    if is_numeric(month) && is_numeric(day) && is_numeric(year) {
        ok = checkdate(num_int(month), num_int(day), num_int(year));
    }
    apply_filters_bool(ctx, "wp_checkdate", ok, &[json!(source_date)])
}

fn num_int(s: &str) -> i64 {
    let t = s.trim();
    if t.contains(['.', 'e', 'E']) { floatval(t) as i64 } else { intval(t) }
}

/// Applies the `date_i18n` filter manually (for callers that format dates themselves).
pub fn filter_date_i18n(ctx: &Ctx, date: String, format: &str, timestamp: i64, gmt: bool) -> String {
    let v = apply_filters(ctx, "date_i18n", Value::String(date), &[json!(format), json!(timestamp), json!(gmt)]);
    to_php_string(&v)
}
