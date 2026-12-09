//! `date_create( $datetime, wp_timezone() )` for `WP_Date_Query` (`after` / `before`
//! strings that are not plain `Y[-m[-d[ H:i[:s]]]]` dates).
//!
//! rf-models cannot depend on rf-l10n (which has a complete timelib port), so a higher
//! layer may install one through [`DateCreateBridge`]. Without it, this module parses the
//! formats people actually pass, following timelib's rules: absolute dates (ISO,
//! `Y/m/d`, `m/d/Y`, `d-m-Y`, `d.m.Y`, `Ymd`, `January 15, 2024`, `15 Jan 2024`,
//! `March 2024`, `Dec 25`), times (`10:30[:15]`, `3pm`, `10:30 pm`, `noon`, `midnight`),
//! `now`/`today`/`yesterday`/`tomorrow`, weekday names (`monday`, `next friday`,
//! `last tue`), relative offsets (`+1 week 2 days`, `3 days ago`, `next month`),
//! `first|last day of ...`, `@timestamp` and `Z`/`UTC`/`GMT`/`±hh[:]mm` zones.
//! Overflowing fields roll over like PHP (`Feb 30` → `Mar 1`, `Jan 31 +1 month` → `Mar 2`).

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Ctx;

/// Boot-time hook for a complete `date_create()` (e.g. rf-l10n's timelib port): returns the
/// parsed instant as a site-local date-time, `None` when PHP's `date_create()` fails.
#[derive(Default, Clone)]
pub struct DateCreateBridge {
    pub date_create: Option<fn(&Ctx, &str) -> Option<NaiveDateTime>>,
}

const MONTHS: &str = "january|february|march|april|may|june|july|august|september|october|november|december|sept|jan|feb|mar|apr|jun|jul|aug|sep|oct|nov|dec";
const WEEKDAYS: &str = "monday|tuesday|wednesday|thursday|friday|saturday|sunday|thurs|tues|thur|mon|tue|wed|thu|fri|sat|sun";
const UNITS: &str = "fortnights|fortnight|seconds|second|minutes|minute|months|month|hours|hour|weeks|week|years|year|days|day|secs|sec|mins|min";

fn month_num(s: &str) -> i64 {
    match &s[..3] {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        _ => 12,
    }
}

/// Sunday = 0 … Saturday = 6 (timelib's numbering).
fn weekday_num(s: &str) -> i64 {
    match &s[..3] {
        "sun" => 0,
        "mon" => 1,
        "tue" => 2,
        "wed" => 3,
        "thu" => 4,
        "fri" => 5,
        _ => 6,
    }
}

#[derive(Default, Debug)]
struct Parsed {
    y: Option<i64>,
    m: Option<i64>,
    d: Option<i64>,
    h: Option<i64>,
    i: Option<i64>,
    s: Option<i64>,
    have_date: bool,
    have_time: bool,
    rel: [i64; 6], // y m d h i s
    /// (weekday, behavior) as in timelib's `relative.weekday` / `weekday_behavior`.
    weekday: Option<(i64, i64)>,
    /// 1 = first day of, 2 = last day of.
    first_last: u8,
    /// Zone offset in seconds east of UTC, when given.
    tz: Option<i64>,
}

impl Parsed {
    fn set_date(&mut self, y: Option<i64>, m: i64, d: Option<i64>) -> Option<()> {
        if self.have_date || !(1..=12).contains(&m) || d.is_some_and(|d| !(0..=31).contains(&d)) {
            return None;
        }
        self.have_date = true;
        if y.is_some() {
            self.y = y;
        }
        self.m = Some(m);
        if d.is_some() {
            self.d = d;
        }
        Some(())
    }
    fn set_time(&mut self, h: i64, i: i64, s: i64) -> Option<()> {
        if self.have_time || h > 23 || i > 59 || s > 60 {
            return None;
        }
        self.have_time = true;
        (self.h, self.i, self.s) = (Some(h), Some(i), Some(s));
        Some(())
    }
    /// `TIMELIB_UNHAVE_TIME()`.
    fn unhave_time(&mut self) {
        self.have_time = false;
        (self.h, self.i, self.s) = (Some(0), Some(0), Some(0));
    }
    fn add_unit(&mut self, n: i64, unit: &str) {
        match unit.trim_end_matches('s') {
            "sec" | "second" => self.rel[5] += n,
            "min" | "minute" => self.rel[4] += n,
            "hour" => self.rel[3] += n,
            "day" => self.rel[2] += n,
            "week" => self.rel[2] += 7 * n,
            "fortnight" => self.rel[2] += 14 * n,
            "month" => self.rel[1] += n,
            _ => self.rel[0] += n,
        }
    }
    /// A relative weekday (`timelib_set_relative()` for `TIMELIB_WEEKDAY`).
    fn set_weekday(&mut self, amount: i64, weekday: i64, behavior: i64) {
        self.unhave_time();
        self.rel[2] += (if amount > 0 { amount - 1 } else { amount }) * 7;
        self.weekday = Some((weekday, behavior));
    }
}

fn re(p: &str) -> Regex {
    Regex::new(&format!("^(?:{p})")).unwrap()
}

macro_rules! rx {
    ($name:ident, $p:expr) => {
        static $name: Lazy<Regex> = Lazy::new(|| re(&$p));
    };
}

rx!(R_TS, r"@(-?\d+)(?:\.\d+)?");
rx!(R_FIRSTLAST, r"(first|last) day of\b");
rx!(R_ISO, r"(\d{4})-(\d{1,2})-(\d{1,2})t?");
rx!(R_YMD_SLASH, r"(\d{4})/(\d{1,2})/(\d{1,2})");
rx!(R_US, r"(\d{1,2})/(\d{1,2})/(\d{4})");
rx!(R_US_SHORT, r"(\d{1,2})/(\d{1,2})\b");
rx!(R_DMY, r"(\d{1,2})[-.](\d{1,2})[-.](\d{4})");
rx!(R_YM, r"(\d{4})-(\d{1,2})\b");
rx!(R_YMD8, r"(\d{4})(\d{2})(\d{2})\b");
rx!(R_D_MON_Y, format!(r"(\d{{1,2}})(?:st|nd|rd|th)?[ \-.]*({MONTHS})\.?[ \-.,]*(\d{{4}})\b"));
rx!(R_MON_D_Y, format!(r"({MONTHS})\.?[ \-.]*(\d{{1,2}})(?:st|nd|rd|th)?[ ,.\-]+(\d{{4}})\b"));
rx!(R_MON_Y, format!(r"({MONTHS})\.?[ \-.]*(\d{{4}})\b"));
rx!(R_MON_D, format!(r"({MONTHS})\.?[ \-.]*(\d{{1,2}})(?:st|nd|rd|th)?\b"));
rx!(R_D_MON, format!(r"(\d{{1,2}})(?:st|nd|rd|th)?[ \-.]*({MONTHS})\b\.?"));
rx!(R_MON, format!(r"({MONTHS})\b\.?"));
rx!(R_TIME, r"(\d{1,2}):(\d{2})(?::(\d{2})(?:[.,]\d+)?)?(?:\s*([ap])\.?m\b\.?)?");
rx!(R_TIME_AMPM, r"(\d{1,2})\s*([ap])\.?m\b\.?");
rx!(R_TIME4, r"(\d{2})(\d{2})\b");
rx!(R_REL_TEXT, format!(r"(next|last|previous|this)\s+({UNITS}|{WEEKDAYS})\b\.?"));
rx!(R_REL_NUM, format!(r"([+-]?)\s*(\d+)\s*({UNITS}|{WEEKDAYS})\b\.?"));
rx!(R_AGO, r"ago\b");
rx!(R_WORD, r"(now|today|midnight|noon|yesterday|tomorrow)\b");
rx!(R_WEEKDAY, format!(r"({WEEKDAYS})\b\.?"));
rx!(R_TZ, r"(z|utc|gmt)\b|([+-])(\d{1,2}):?(\d{2})\b");

fn num(c: &regex::Captures, i: usize) -> i64 {
    c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
}

fn ampm(h: i64, mark: Option<&str>) -> Option<i64> {
    match mark {
        None => Some(h),
        Some(_) if !(1..=12).contains(&h) => None,
        Some("a") => Some(if h == 12 { 0 } else { h }),
        Some(_) => Some(if h == 12 { 12 } else { h + 12 }),
    }
}

/// Parse `input` into its fields; `None` when PHP's parser reports an error.
fn scan(input: &str) -> Option<Parsed> {
    let lower = input.to_lowercase();
    let mut s = lower.as_str();
    let mut p = Parsed::default();
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if s.is_empty() {
            break;
        }
        let take = |r: &Regex| r.captures(s).map(|c| (c.get(0).unwrap().end(), c));
        if let Some((n, c)) = take(&R_TS) {
            let ts = num(&c, 1);
            let dt = chrono::DateTime::from_timestamp(ts, 0)?.naive_utc();
            p.set_date(Some(dt.year() as i64), dt.month() as i64, Some(dt.day() as i64))?;
            p.set_time(dt.hour() as i64, dt.minute() as i64, dt.second() as i64)?;
            p.tz = Some(0);
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_FIRSTLAST) {
            p.first_last = if &c[1] == "first" { 1 } else { 2 };
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_ISO).or_else(|| take(&R_YMD_SLASH)) {
            p.set_date(Some(num(&c, 1)), num(&c, 2), Some(num(&c, 3)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_US) {
            p.set_date(Some(num(&c, 3)), num(&c, 1), Some(num(&c, 2)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_DMY) {
            p.set_date(Some(num(&c, 3)), num(&c, 2), Some(num(&c, 1)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_US_SHORT) {
            p.set_date(None, num(&c, 1), Some(num(&c, 2)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_YMD8) {
            p.set_date(Some(num(&c, 1)), num(&c, 2), Some(num(&c, 3)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_YM) {
            p.set_date(Some(num(&c, 1)), num(&c, 2), Some(1))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_D_MON_Y) {
            p.set_date(Some(num(&c, 3)), month_num(&c[2]), Some(num(&c, 1)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_MON_D_Y) {
            p.set_date(Some(num(&c, 3)), month_num(&c[1]), Some(num(&c, 2)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_MON_Y) {
            p.set_date(Some(num(&c, 2)), month_num(&c[1]), Some(1))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_TIME) {
            let h = ampm(num(&c, 1), c.get(4).map(|m| m.as_str()))?;
            p.set_time(h, num(&c, 2), num(&c, 3))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_TIME_AMPM) {
            let h = ampm(num(&c, 1), Some(&c[2]))?;
            p.set_time(h, 0, 0)?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_REL_NUM) {
            let mut amount = num(&c, 2);
            if &c[1] == "-" {
                amount = -amount;
            }
            if WEEKDAYS.split('|').any(|w| w == &c[3]) {
                p.set_weekday(amount, weekday_num(&c[3]), 0);
            } else {
                p.add_unit(amount, &c[3]);
            }
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_MON_D) {
            p.set_date(None, month_num(&c[1]), Some(num(&c, 2)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_D_MON) {
            p.set_date(None, month_num(&c[2]), Some(num(&c, 1)))?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_TIME4) {
            p.set_time(num(&c, 1), num(&c, 2), 0)?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_REL_TEXT) {
            let (amount, behavior) = match &c[1] {
                "next" => (1, 0),
                "this" => (0, 1),
                _ => (-1, 0),
            };
            if WEEKDAYS.split('|').any(|w| w == &c[2]) {
                p.set_weekday(amount, weekday_num(&c[2]), behavior);
            } else if c[2].starts_with("week") {
                // `relativetextweek`: "next week" is relative to that week's Monday (or
                // to a weekday given before it), keeping the time.
                p.add_unit(amount, &c[2]);
                let weekday = p.weekday.map(|(w, _)| w).unwrap_or(1);
                p.weekday = Some((weekday, 2));
            } else {
                p.add_unit(amount, &c[2]);
            }
            s = &s[n..];
        } else if let Some((n, _)) = take(&R_AGO) {
            for r in p.rel.iter_mut() {
                *r = -*r;
            }
            if let Some((w, _)) = p.weekday.as_mut() {
                *w = if *w == 0 { -7 } else { -*w };
            }
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_WORD) {
            match &c[1] {
                "now" => {}
                "noon" => {
                    p.unhave_time();
                    p.set_time(12, 0, 0)?;
                }
                "yesterday" => {
                    p.unhave_time();
                    p.rel[2] -= 1;
                }
                "tomorrow" => {
                    p.unhave_time();
                    p.rel[2] += 1;
                }
                _ => p.unhave_time(),
            }
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_WEEKDAY) {
            let behavior = p.weekday.map(|(_, b)| b).filter(|b| *b == 2).unwrap_or(1);
            p.unhave_time();
            p.weekday = Some((weekday_num(&c[1]), behavior));
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_MON) {
            p.set_date(None, month_num(&c[1]), None)?;
            s = &s[n..];
        } else if let Some((n, c)) = take(&R_TZ) {
            if p.tz.is_some() {
                return None;
            }
            p.tz = Some(match c.get(2) {
                None => 0,
                Some(sign) => {
                    let off = num(&c, 3) * 3600 + num(&c, 4) * 60;
                    if sign.as_str() == "-" { -off } else { off }
                }
            });
            s = &s[n..];
        } else {
            return None;
        }
    }
    Some(p)
}

/// Build a date-time from possibly overflowing fields (`timelib_do_normalize()`).
fn normalize(y: i64, m: i64, d: i64, h: i64, i: i64, s: i64) -> Option<NaiveDateTime> {
    let months = y * 12 + (m - 1);
    let (yy, mm) = (months.div_euclid(12), months.rem_euclid(12) + 1);
    let first = NaiveDate::from_ymd_opt(i32::try_from(yy).ok()?, mm as u32, 1)?.and_hms_opt(0, 0, 0)?;
    first.checked_add_signed(Duration::days(d - 1) + Duration::hours(h) + Duration::minutes(i) + Duration::seconds(s))
}

/// `date_create( $input, $site_tz )` relative to `now` (site-local). `site_offset` gives
/// the site's UTC offset (seconds) at a UTC instant. Returns the site-local date-time.
pub fn date_create_at(input: &str, now: NaiveDateTime, site_offset: &dyn Fn(NaiveDateTime) -> i64) -> Option<NaiveDateTime> {
    let p = scan(input)?;
    // A zone in the string: "now" and the result are in that zone.
    let now = match p.tz {
        Some(off) => {
            let utc = now - Duration::seconds(site_offset(now));
            utc + Duration::seconds(off)
        }
        None => now,
    };
    let (mut h, mut i, mut s) = (p.h, p.i, p.s);
    if p.have_date && !p.have_time {
        (h, i, s) = (h.or(Some(0)), i.or(Some(0)), s.or(Some(0)));
    }
    let y = p.y.unwrap_or(now.year() as i64);
    let m = p.m.unwrap_or(now.month() as i64);
    let d = p.d.unwrap_or(now.day() as i64);
    let h = h.unwrap_or(now.hour() as i64);
    let i = i.unwrap_or(now.minute() as i64);
    let s = s.unwrap_or(now.second() as i64);
    let base = normalize(y, m, d, h, i, s)?;
    let (mut y, mut m, mut d) = (base.year() as i64, base.month() as i64, base.day() as i64);
    if let Some((mut weekday, behavior)) = p.weekday {
        // `do_adjust_for_weekday()`.
        let current = base.weekday().num_days_from_sunday() as i64;
        if behavior == 2 {
            // "this week" style: relative to the current week (Monday-based).
            if current == 0 && weekday != 0 {
                weekday -= 7;
            }
            if weekday == 0 && current != 0 {
                weekday = 7;
            }
            d += weekday - current;
        } else {
            let mut diff = weekday - current;
            if (p.rel[2] < 0 && diff < 0) || (p.rel[2] >= 0 && diff <= -behavior) {
                diff += 7;
            }
            if weekday >= 0 {
                d += diff;
            } else {
                d -= 7 - (weekday.abs() - current);
            }
        }
    }
    y += p.rel[0];
    m += p.rel[1];
    d += p.rel[2];
    match p.first_last {
        1 => d = 1,
        2 => {
            d = 0;
            m += 1;
        }
        _ => {}
    }
    let dt = normalize(y, m, d, base.hour() as i64 + p.rel[3], base.minute() as i64 + p.rel[4], base.second() as i64 + p.rel[5])?;
    Some(match p.tz {
        None => dt,
        Some(off) => {
            let utc = dt - Duration::seconds(off);
            utc + Duration::seconds(site_offset(utc))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values from PHP 8.3 `date_create( $s, new DateTimeZone( 'UTC' ) )` at
    /// 2026-12-08 05:31:59 UTC (a Tuesday).
    const CASES: &[(&str, &str)] = &[
        ("January 15, 2024", "2024-01-15 00:00:00"),
        ("15 January 2024", "2024-01-15 00:00:00"),
        ("Jan 15 2024", "2024-01-15 00:00:00"),
        ("jan 15, 2024 3:30pm", "2024-01-15 15:30:00"),
        ("Sept 5, 2023 14:05:06", "2023-09-05 14:05:06"),
        ("March 2024", "2024-03-01 00:00:00"),
        ("2024/01/15", "2024-01-15 00:00:00"),
        ("01/15/2024", "2024-01-15 00:00:00"),
        ("15-01-2024", "2024-01-15 00:00:00"),
        ("15.01.2024", "2024-01-15 00:00:00"),
        ("15.01.2024 10:11", "2024-01-15 10:11:00"),
        ("Monday, January 15, 2024", "2024-01-15 00:00:00"),
        ("Monday, January 16, 2024", "2024-01-22 00:00:00"),
        ("15-Jan-2024", "2024-01-15 00:00:00"),
        ("2024-01-15 10:00", "2024-01-15 10:00:00"),
        ("2024-1-5", "2024-01-05 00:00:00"),
        ("2024-01-15T10:00:00Z", "2024-01-15 10:00:00"),
        ("2024-01-15 10:00:00 +02:00", "2024-01-15 08:00:00"),
        ("2024-01-15T10:00:00-0530", "2024-01-15 15:30:00"),
        ("1 January 2024 noon", "2024-01-01 12:00:00"),
        ("Feb 30 2024", "2024-03-01 00:00:00"),
        ("2024-02-30", "2024-03-01 00:00:00"),
        ("13/45/2024", ""),
        ("December 25", "2026-12-25 00:00:00"),
        ("tomorrow 14:00", "2026-12-09 14:00:00"),
        ("yesterday noon", "2026-12-07 12:00:00"),
        ("2024-01-15 3pm", "2024-01-15 15:00:00"),
        ("3pm 2024-01-15", "2024-01-15 15:00:00"),
        ("20240115", "2024-01-15 00:00:00"),
        ("5 Jan", "2026-01-05 00:00:00"),
        ("garbage", ""),
        ("noon", "2026-12-08 12:00:00"),
        ("midnight", "2026-12-08 00:00:00"),
        ("today", "2026-12-08 00:00:00"),
        ("now", "2026-12-08 05:31:59"),
        ("last day of february 2024", "2024-02-29 00:00:00"),
        ("first day of next month", "2027-01-01 05:31:59"),
        ("last day of this month", "2026-12-31 05:31:59"),
        ("next monday", "2026-12-14 00:00:00"),
        ("last monday", "2026-12-07 00:00:00"),
        ("this monday", "2026-12-14 00:00:00"),
        ("monday", "2026-12-14 00:00:00"),
        ("friday 10:30", "2026-12-11 10:30:00"),
        ("next week", "2026-12-14 05:31:59"),
        ("last week", "2026-11-30 05:31:59"),
        ("this week", "2026-12-07 05:31:59"),
        ("sunday this week", "2026-12-13 00:00:00"),
        ("friday next week", "2026-12-18 00:00:00"),
        ("last month", "2026-11-08 05:31:59"),
        ("next year", "2027-12-08 05:31:59"),
        ("+1 week 2 days", "2026-12-17 05:31:59"),
        ("1 week ago", "2026-12-01 05:31:59"),
        ("-3 days", "2026-12-05 05:31:59"),
        ("+1 month", "2027-01-08 05:31:59"),
        ("2 hours ago", "2026-12-08 03:31:59"),
        ("+90 minutes", "2026-12-08 07:01:59"),
        ("3 days ago 10:00", "2026-12-05 10:00:00"),
        ("January 31 2024 +1 month", "2024-03-02 00:00:00"),
        ("@1700000000", "2023-11-14 22:13:20"),
        ("1st January 2024", "2024-01-01 00:00:00"),
        ("January 1st, 2024", "2024-01-01 00:00:00"),
        ("2024-01-15 10:00 +1 day", "2024-01-16 10:00:00"),
        ("sat", "2026-12-12 00:00:00"),
        ("Tue", "2026-12-08 00:00:00"),
        ("10am", "2026-12-08 10:00:00"),
        ("10:30:15", "2026-12-08 10:30:15"),
        ("10:30 pm", "2026-12-08 22:30:00"),
        ("12am", "2026-12-08 00:00:00"),
        ("12pm", "2026-12-08 12:00:00"),
        ("yesterday", "2026-12-07 00:00:00"),
        ("tomorrow", "2026-12-09 00:00:00"),
        ("2024-03", "2024-03-01 00:00:00"),
        ("2024", "2026-12-08 20:24:00"),
        ("tuesday", "2026-12-08 00:00:00"),
        ("next tuesday", "2026-12-15 00:00:00"),
        ("last tuesday", "2026-12-01 00:00:00"),
        ("+1 day 10:00", "2026-12-09 10:00:00"),
        ("2024-01-15 23:59:59.123", "2024-01-15 23:59:59"),
    ];

    #[test]
    fn matches_php_date_create() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap().and_hms_opt(5, 31, 59).unwrap();
        let mut bad = Vec::new();
        for (input, want) in CASES {
            let got = date_create_at(input, now, &|_| 0).map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
            if got != *want {
                bad.push(format!("{input:?}: got {got:?}, want {want:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn site_offset_applies_to_zoned_input() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap().and_hms_opt(5, 0, 0).unwrap();
        // Site at UTC+2: "10:00Z" is 12:00 local.
        let got = date_create_at("2024-01-15 10:00 UTC", now, &|_| 7200).unwrap();
        assert_eq!(got.format("%Y-%m-%d %H:%M:%S").to_string(), "2024-01-15 12:00:00");
    }
}
