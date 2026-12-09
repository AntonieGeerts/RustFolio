//! Date/time helpers used by the content layer (`current_time`, `wp_timezone_string`,
//! `get_gmt_from_date`, `get_date_from_gmt`, `wp_checkdate`, PHP `strtotime` for MySQL
//! dates). Local ports so rf-models does not depend on rf-l10n.

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rf_core::hooks::apply_filters_bool;
use rf_core::options::{get_option, get_option_str};
use rf_core::{Ctx, json};

/// MySQL datetime format.
pub const MYSQL_FMT: &str = "%Y-%m-%d %H:%M:%S";
/// The zero date WordPress stores for floating dates.
pub const ZERO_DATE: &str = "0000-00-00 00:00:00";

/// The site timezone: a named zone or a fixed offset.
#[derive(Debug, Clone)]
pub enum SiteTz {
    Named(chrono_tz::Tz),
    Fixed(FixedOffset),
}

/// `wp_timezone_string()`.
pub fn wp_timezone_string(ctx: &Ctx) -> String {
    let tz = get_option_str(ctx, "timezone_string");
    if !tz.is_empty() {
        return tz;
    }
    let offset = rf_core::php::floatval(&get_option_str(ctx, "gmt_offset"));
    let hours = offset.trunc() as i64;
    let minutes = offset - hours as f64;
    let sign = if offset < 0.0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", hours.abs(), (minutes * 60.0).abs() as i64)
}

/// `wp_timezone()`.
pub fn wp_timezone(ctx: &Ctx) -> SiteTz {
    let s = wp_timezone_string(ctx);
    if let Ok(tz) = s.parse::<chrono_tz::Tz>() {
        return SiteTz::Named(tz);
    }
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'-') => (-1, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s.as_str()),
    };
    let mut it = rest.split(':');
    let h: i32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let m: i32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    SiteTz::Fixed(FixedOffset::east_opt(sign * (h * 3600 + m * 60)).unwrap_or(FixedOffset::east_opt(0).unwrap()))
}

fn now_utc() -> DateTime<Utc> {
    Utc::now()
}

/// Local (site timezone) representation of a UTC instant, formatted with `fmt`.
pub fn format_in_site_tz(ctx: &Ctx, utc: DateTime<Utc>, fmt: &str) -> String {
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => utc.with_timezone(&tz).format(fmt).to_string(),
        SiteTz::Fixed(off) => utc.with_timezone(&off).format(fmt).to_string(),
    }
}

/// `current_time( 'mysql', $gmt )`.
pub fn current_time_mysql(ctx: &Ctx, gmt: bool) -> String {
    let now = now_utc();
    if gmt { now.format(MYSQL_FMT).to_string() } else { format_in_site_tz(ctx, now, MYSQL_FMT) }
}

/// `current_time( 'timestamp', $gmt )`.
pub fn current_time_timestamp(ctx: &Ctx, gmt: bool) -> i64 {
    let t = now_utc().timestamp();
    if gmt {
        t
    } else {
        let off = rf_core::php::floatval(&rf_core::php::to_php_string(&get_option(ctx, "gmt_offset")));
        t + (off * 3600.0) as i64
    }
}

/// `gmdate( 'Y-m-d H:i:s' )`.
pub fn gmdate_now() -> String {
    now_utc().format(MYSQL_FMT).to_string()
}

/// Parse a MySQL-ish date (`Y-m-d H:i:s`, `Y-m-d H:i`, `Y-m-d`) as a naive datetime.
/// Out-of-range days overflow like PHP's `date_create` (e.g. Feb 30 → Mar 2).
pub fn parse_mysql_date(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if let Ok(d) = NaiveDateTime::parse_from_str(s, MYSQL_FMT) {
        return Some(d);
    }
    if let Ok(d) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M") {
        return Some(d);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0);
    }
    if let Ok(d) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S") {
        return Some(d);
    }
    // Overflowing components (PHP is lenient): split manually.
    let (date, time) = s.split_once(' ').unwrap_or((s, "00:00:00"));
    let dp: Vec<i64> = date.split('-').map(|x| x.parse().unwrap_or(-1)).collect();
    let tp: Vec<i64> = time.split(':').map(|x| x.parse().unwrap_or(0)).collect();
    if dp.len() != 3 || dp.iter().any(|x| *x < 0) {
        return None;
    }
    let (y, mo, d) = (dp[0], dp[1], dp[2]);
    let base = NaiveDate::from_ymd_opt(y as i32, 1, 1)?.and_hms_opt(0, 0, 0)?;
    // months overflow
    let total_months = (mo - 1).max(-1200);
    let yy = y + total_months.div_euclid(12);
    let mm = total_months.rem_euclid(12) + 1;
    let first = NaiveDate::from_ymd_opt(yy as i32, mm as u32, 1)?.and_hms_opt(0, 0, 0)?;
    let _ = base;
    let dt = first
        + Duration::days(d - 1)
        + Duration::hours(*tp.first().unwrap_or(&0))
        + Duration::minutes(*tp.get(1).unwrap_or(&0))
        + Duration::seconds(*tp.get(2).unwrap_or(&0));
    Some(dt)
}

fn local_to_utc(ctx: &Ctx, naive: NaiveDateTime) -> DateTime<Utc> {
    match wp_timezone(ctx) {
        SiteTz::Named(tz) => tz
            .from_local_datetime(&naive)
            .earliest()
            .or_else(|| tz.from_local_datetime(&(naive + Duration::hours(1))).earliest())
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|| Utc.from_utc_datetime(&naive)),
        SiteTz::Fixed(off) => off
            .from_local_datetime(&naive)
            .single()
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or_else(|| Utc.from_utc_datetime(&naive)),
    }
}

/// `get_gmt_from_date( $date_string )` (`Y-m-d H:i:s` output).
pub fn get_gmt_from_date(ctx: &Ctx, date: &str) -> String {
    match parse_mysql_date(date) {
        Some(n) => local_to_utc(ctx, n).format(MYSQL_FMT).to_string(),
        None => "1970-01-01 00:00:00".into(),
    }
}

/// `get_date_from_gmt( $date_string )` (`Y-m-d H:i:s` output).
pub fn get_date_from_gmt(ctx: &Ctx, date: &str) -> String {
    match parse_mysql_date(date) {
        Some(n) => format_in_site_tz(ctx, Utc.from_utc_datetime(&n), MYSQL_FMT),
        None => "1970-01-01 00:00:00".into(),
    }
}

/// PHP `strtotime( "$date GMT" )` / `strtotime( $date )` in UTC for MySQL dates.
pub fn strtotime_gmt(date: &str) -> Option<i64> {
    parse_mysql_date(date).map(|n| Utc.from_utc_datetime(&n).timestamp())
}

/// PHP `checkdate( $month, $day, $year )`.
pub fn checkdate(month: i64, day: i64, year: i64) -> bool {
    (1..=12).contains(&month)
        && day >= 1
        && (1..=32767).contains(&year)
        && NaiveDate::from_ymd_opt(year as i32, month as u32, day as u32).is_some()
}

/// `wp_checkdate( $month, $day, $year, $source_date )`.
pub fn wp_checkdate(ctx: &Ctx, month: &str, day: &str, year: &str, source: &str) -> bool {
    let ok = rf_core::php::is_numeric(month)
        && rf_core::php::is_numeric(day)
        && rf_core::php::is_numeric(year)
        && checkdate(rf_core::php::intval(month), rf_core::php::intval(day), rf_core::php::intval(year));
    apply_filters_bool(ctx, "wp_checkdate", ok, &[json!(source)])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_overflow() {
        assert_eq!(parse_mysql_date("2024-02-30 10:00:00").unwrap().to_string(), "2024-03-01 10:00:00");
        assert!(checkdate(2, 29, 2024));
        assert!(!checkdate(2, 30, 2024));
    }
}
