//! A port of the parts of PHP's `DateTime` / `DateTimeZone` / `date()` that WordPress'
//! date APIs rely on (PHP 8.3 semantics, verified against the reference install):
//!
//! * [`TimeZone`] — `DateTimeZone`: tz identifiers (via chrono-tz, case-insensitive, with
//!   the reference PHP's set of known names), UTC offsets (`+05:30`, `GMT-8`) and the full
//!   timelib abbreviation table (`EST`, `CEST`, `Z`, military letters).
//! * [`DateTime`] — an instant (unix seconds + microseconds) in a time zone, with
//!   [`DateTime::format`] implementing **every** PHP `date()` format character
//!   (`d D j l N S w z W F m M n t L o X x Y y a A B g G h H i s u v e I O P p T Z c r U`,
//!   backslash escaping) byte-for-byte like PHP.
//! * [`DateTime::create`] — `date_create( $string, $timezone )`, backed by
//!   [`crate::timelib`], a port of PHP's own date parser (all of `strtotime()`'s formats:
//!   ISO 8601 / MySQL / RFC 2822 / SOAP / EXIF / CLF dates, ISO week dates, `@<ts>`,
//!   relative phrases such as `first monday of next month`, `+1 week 2 days ago`,
//!   `last day of february`, `next week`, `noon tomorrow` ...). Out-of-range fields
//!   overflow like PHP (`2023-02-30` → March 2nd), DST gaps and overlaps resolve like
//!   timelib's `do_adjust_timezone()`.

use chrono::{Offset, TimeZone as _};
use chrono_tz::{OffsetComponents, OffsetName};

/// Seconds per day.
pub const DAY_IN_SECONDS: i64 = 86_400;

/// Days since 1970-01-01 for a proleptic Gregorian civil date (month 1..=12).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date (year, month, day) for a count of days since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// `timelib_is_leap()`.
pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

/// `timelib_days_in_month()`.
pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

/// PHP `checkdate()`.
pub fn checkdate(month: i64, day: i64, year: i64) -> bool {
    (1..=12).contains(&month) && (1..=32767).contains(&year) && day >= 1 && day <= days_in_month(year, month as u32) as i64
}

/// Local seconds (as if UTC) from possibly out-of-range civil fields, normalized like
/// timelib/mktime (month overflow carries into the year; days/hours overflow linearly).
pub fn local_seconds(y: i64, m: i64, d: i64, h: i64, i: i64, s: i64) -> i64 {
    let m0 = m - 1;
    let y = y + m0.div_euclid(12);
    let m = m0.rem_euclid(12) + 1;
    let days = days_from_civil(y, m, 1) + (d - 1);
    days * DAY_IN_SECONDS + h * 3600 + i * 60 + s
}

/// Offset information of a zone at an instant (timelib's `timelib_time_offset`).
#[derive(Debug, Clone, PartialEq)]
pub struct ZoneInfo {
    /// Seconds east of UTC.
    pub offset: i32,
    /// Abbreviation (`T`).
    pub abbr: String,
    /// Whether DST is in effect (`I`).
    pub dst: bool,
}

/// `DateTimeZone`.
#[derive(Debug, Clone, PartialEq)]
pub enum TimeZone {
    /// A tz database identifier. `name` is the string the zone was created with
    /// (PHP keeps the caller's spelling, e.g. `europe/paris`).
    Id { tz: chrono_tz::Tz, name: String },
    /// A fixed UTC offset in seconds (`+05:30`).
    Offset(i32),
    /// A time zone abbreviation (`CEST`, `Z`).
    Abbr { abbr: String, offset: i32, dst: bool },
}

/// tz-database link names that chrono-tz knows but the reference PHP (8.3, using the
/// system tzdata without the "backward" links) rejects: `new DateTimeZone()` throws for
/// them, so RustFolio treats them as unknown too.
const PHP_UNKNOWN_IDENTIFIERS: &[&str] = &[
    "Africa/Asmera", "America/Argentina/ComodRivadavia", "America/Buenos_Aires", "America/Catamarca", "America/Cordoba",
    "America/Fort_Wayne", "America/Godthab", "America/Indianapolis", "America/Jujuy", "America/Knox_IN", "America/Louisville",
    "America/Mendoza", "America/Rosario", "Antarctica/South_Pole", "Asia/Ashkhabad", "Asia/Calcutta", "Asia/Chungking",
    "Asia/Dacca", "Asia/Katmandu", "Asia/Macao", "Asia/Rangoon", "Asia/Saigon", "Asia/Thimbu", "Asia/Ujung_Pandang",
    "Asia/Ulan_Bator", "Atlantic/Faeroe", "Australia/ACT", "Australia/LHI", "Australia/NSW", "Australia/North",
    "Australia/Queensland", "Australia/South", "Australia/Tasmania", "Australia/Victoria", "Australia/West", "Brazil/Acre",
    "Brazil/DeNoronha", "Brazil/East", "Brazil/West", "Canada/Atlantic", "Canada/Central", "Canada/Eastern",
    "Canada/Mountain", "Canada/Newfoundland", "Canada/Pacific", "Canada/Saskatchewan", "Canada/Yukon", "Chile/Continental",
    "Chile/EasterIsland", "Cuba", "Egypt", "Eire", "Europe/Kiev", "Europe/Uzhgorod", "Europe/Zaporozhye", "GB", "GB-Eire",
    "GMT0", "Greenwich", "Hongkong", "Iceland", "Iran", "Israel", "Jamaica", "Japan", "Kwajalein", "Libya",
    "Mexico/BajaNorte", "Mexico/BajaSur", "Mexico/General", "NZ", "NZ-CHAT", "Navajo", "PRC", "Pacific/Enderbury",
    "Pacific/Ponape", "Pacific/Truk", "Poland", "Portugal", "ROC", "ROK", "Singapore", "Turkey", "US/Alaska", "US/Aleutian",
    "US/Arizona", "US/Central", "US/East-Indiana", "US/Eastern", "US/Hawaii", "US/Indiana-Starke", "US/Michigan",
    "US/Mountain", "US/Pacific", "US/Samoa", "Universal", "W-SU", "Zulu",
];

static TZ_BY_LOWER_NAME: once_cell::sync::Lazy<std::collections::HashMap<String, chrono_tz::Tz>> = once_cell::sync::Lazy::new(|| {
    chrono_tz::TZ_VARIANTS
        .iter()
        .filter(|t| !PHP_UNKNOWN_IDENTIFIERS.contains(&t.name()))
        .map(|t| (t.name().to_ascii_lowercase(), *t))
        .collect()
});

/// Last year for which chrono-tz carries explicit transitions; later instants are
/// evaluated in an equivalent earlier year (same leap-ness and weekday of January 1st),
/// like PHP applies the zone's POSIX rule after its last transition.
const LAST_TRANSITION_YEAR: i64 = 2099;

/// Zones whose tz database rules use negative DST (vanguard format); PHP's data marks
/// their *summer* time as DST (rearguard semantics), e.g. Irish Standard Time.
const NEGATIVE_DST_ZONES: &[&str] = &["Europe/Dublin"];

impl TimeZone {
    /// `new DateTimeZone( 'UTC' )`.
    pub fn utc() -> TimeZone {
        TimeZone::Id { tz: chrono_tz::UTC, name: "UTC".into() }
    }

    /// `new DateTimeZone( $timezone )`; `None` where PHP throws. Accepts UTC offsets
    /// (`+05:30`, `-0800`, `GMT+2`), abbreviations (`EST`, `CEST`, `Z`) and tz database
    /// identifiers (case-insensitive, spelling kept).
    pub fn new(name: &str) -> Option<TimeZone> {
        crate::timelib::parse_timezone(name)
    }

    /// A tz database identifier (case-insensitive), as timelib's tz lookup.
    pub fn from_identifier(name: &str) -> Option<TimeZone> {
        let tz = TZ_BY_LOWER_NAME.get(&name.to_ascii_lowercase())?;
        Some(TimeZone::Id { tz: *tz, name: name.to_string() })
    }

    /// `DateTimeZone::getName()` (also the `e` format character).
    pub fn get_name(&self) -> String {
        match self {
            TimeZone::Id { name, .. } => name.clone(),
            TimeZone::Offset(o) => {
                let sign = if *o < 0 { '-' } else { '+' };
                let a = o.unsigned_abs();
                format!("{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
            }
            TimeZone::Abbr { abbr, .. } => abbr.to_ascii_uppercase(),
        }
    }

    fn id_info(tz: &chrono_tz::Tz, ts: i64) -> ZoneInfo {
        let mut ts = ts.clamp(-8_000_000_000_000, 8_000_000_000_000);
        let days = ts.div_euclid(DAY_IN_SECONDS);
        let (y, _, _) = civil_from_days(days);
        if y > LAST_TRANSITION_YEAR {
            let jan1 = days_from_civil(y, 1, 1);
            let wd = (jan1 + 4).rem_euclid(7);
            let leap = is_leap(y);
            if let Some(eq) = (LAST_TRANSITION_YEAR - 27..=LAST_TRANSITION_YEAR)
                .rev()
                .find(|c| is_leap(*c) == leap && (days_from_civil(*c, 1, 1) + 4).rem_euclid(7) == wd)
            {
                ts += (days_from_civil(eq, 1, 1) - jan1) * DAY_IN_SECONDS;
            }
        }
        let Some(dt) = chrono::DateTime::from_timestamp(ts, 0) else {
            return ZoneInfo { offset: 0, abbr: "UTC".into(), dst: false };
        };
        let off = tz.offset_from_utc_datetime(&dt.naive_utc());
        let offset = off.fix().local_minus_utc();
        // tzdb zones without a letter abbreviation use numeric ones ("-03", "+0530").
        let abbr = match off.abbreviation() {
            Some(a) if !a.is_empty() => a.to_string(),
            _ => {
                let sign = if offset < 0 { '-' } else { '+' };
                let a = offset.unsigned_abs();
                let (h, m) = (a / 3600, (a % 3600) / 60);
                if m == 0 { format!("{sign}{h:02}") } else { format!("{sign}{h:02}{m:02}") }
            }
        };
        let dst_secs = off.dst_offset().num_seconds();
        let mut dst = dst_secs != 0;
        if NEGATIVE_DST_ZONES.contains(&tz.name()) {
            dst = dst_secs == 0 && [-240, -180, -120, -60, 60, 120, 180, 240].iter().any(|d| {
                chrono::DateTime::from_timestamp(ts + d * DAY_IN_SECONDS, 0)
                    .is_some_and(|x| tz.offset_from_utc_datetime(&x.naive_utc()).dst_offset().num_seconds() < 0)
            });
        }
        ZoneInfo { offset, abbr, dst }
    }

    /// Offset, abbreviation and DST flag at a unix timestamp.
    pub fn info_at(&self, ts: i64) -> ZoneInfo {
        match self {
            TimeZone::Id { tz, .. } => Self::id_info(tz, ts),
            TimeZone::Offset(o) => {
                let sign = if *o < 0 { '-' } else { '+' };
                let a = o.unsigned_abs();
                ZoneInfo { offset: *o, abbr: format!("GMT{sign}{:02}{:02}", a / 3600, (a % 3600) / 60), dst: false }
            }
            TimeZone::Abbr { abbr, offset, dst } => ZoneInfo { offset: *offset, abbr: abbr.to_ascii_uppercase(), dst: *dst },
        }
    }
}

/// Broken-down local time of a [`DateTime`].
#[derive(Debug, Clone, PartialEq)]
pub struct DateParts {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub micro: u32,
    /// 0 = Sunday.
    pub weekday: u32,
    /// 0-based day of the year.
    pub yday: u32,
    pub zone: ZoneInfo,
}

/// `DateTime` / `DateTimeImmutable`: an instant with microseconds, in a time zone.
#[derive(Debug, Clone, PartialEq)]
pub struct DateTime {
    /// Unix timestamp (seconds).
    pub ts: i64,
    /// Microseconds (0..1_000_000).
    pub us: u32,
    pub tz: TimeZone,
}

const DAY_FULL: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAY_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MON_FULL: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MON_SHORT: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn english_suffix(n: u32) -> &'static str {
    if (10..=19).contains(&n) {
        return "th";
    }
    match n % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

/// ISO-8601 week number and year (`timelib_isoweek_from_date`).
pub fn iso_week(y: i64, m: u32, d: u32) -> (i64, u32) {
    let days = days_from_civil(y, m as i64, d as i64);
    let wd = (days + 4).rem_euclid(7); // 0 = Sunday
    let iso_wd = if wd == 0 { 7 } else { wd };
    // Thursday of this week decides the ISO year.
    let thursday = days - iso_wd + 4;
    let (ty, _, _) = civil_from_days(thursday);
    let jan1 = days_from_civil(ty, 1, 1);
    let week = (thursday - jan1) / 7 + 1;
    (ty, week as u32)
}

impl DateTime {
    /// `date_create( '@' . $ts )->setTimezone( $tz )`.
    pub fn from_timestamp(ts: i64, tz: TimeZone) -> DateTime {
        DateTime { ts, us: 0, tz }
    }

    /// `DateTime::setTimezone()` (returns the converted value).
    pub fn with_timezone(&self, tz: TimeZone) -> DateTime {
        DateTime { ts: self.ts, us: self.us, tz }
    }

    /// `DateTime::getTimestamp()`.
    pub fn get_timestamp(&self) -> i64 {
        self.ts
    }

    /// `DateTime::getOffset()`.
    pub fn get_offset(&self) -> i32 {
        self.tz.info_at(self.ts).offset
    }

    /// `DateTime::getTimezone()`.
    pub fn get_timezone(&self) -> &TimeZone {
        &self.tz
    }

    /// Broken-down local time.
    pub fn parts(&self) -> DateParts {
        let zone = self.tz.info_at(self.ts);
        let local = self.ts + zone.offset as i64;
        let days = local.div_euclid(DAY_IN_SECONDS);
        let secs = local.rem_euclid(DAY_IN_SECONDS);
        let (year, month, day) = civil_from_days(days);
        let yday = (days - days_from_civil(year, 1, 1)) as u32;
        DateParts {
            year,
            month,
            day,
            hour: (secs / 3600) as u32,
            minute: ((secs % 3600) / 60) as u32,
            second: (secs % 60) as u32,
            micro: self.us,
            weekday: (days + 4).rem_euclid(7) as u32,
            yday,
            zone,
        }
    }

    /// `DateTime::format( $format )` — PHP `date()` formatting, byte-exact.
    pub fn format(&self, format: &str) -> String {
        let p = self.parts();
        let f = format.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(f.len() * 2);
        let mut iso: Option<(i64, u32)> = None;
        let mut i = 0;
        let y = p.year;
        while i < f.len() {
            let c = f[i];
            let piece: String = match c {
                b'd' => format!("{:02}", p.day),
                b'D' => DAY_SHORT[p.weekday as usize].to_string(),
                b'j' => p.day.to_string(),
                b'l' => DAY_FULL[p.weekday as usize].to_string(),
                b'S' => english_suffix(p.day).to_string(),
                b'w' => p.weekday.to_string(),
                b'N' => (if p.weekday == 0 { 7 } else { p.weekday }).to_string(),
                b'z' => p.yday.to_string(),
                b'W' => {
                    let w = *iso.get_or_insert_with(|| iso_week(y, p.month, p.day));
                    format!("{:02}", w.1)
                }
                b'o' => {
                    let w = *iso.get_or_insert_with(|| iso_week(y, p.month, p.day));
                    w.0.to_string()
                }
                b'F' => MON_FULL[p.month as usize - 1].to_string(),
                b'm' => format!("{:02}", p.month),
                b'M' => MON_SHORT[p.month as usize - 1].to_string(),
                b'n' => p.month.to_string(),
                b't' => days_in_month(y, p.month).to_string(),
                b'L' => (is_leap(y) as u8).to_string(),
                b'y' => format!("{:02}", y % 100),
                b'Y' => format!("{}{:04}", if y < 0 { "-" } else { "" }, y.unsigned_abs()),
                b'x' => {
                    if !(0..10000).contains(&y) {
                        format!("{}{:04}", if y < 0 { "-" } else { "+" }, y.unsigned_abs())
                    } else {
                        format!("{:04}", y)
                    }
                }
                b'X' => format!("{}{:04}", if y < 0 { "-" } else { "+" }, y.unsigned_abs()),
                b'a' => (if p.hour >= 12 { "pm" } else { "am" }).to_string(),
                b'A' => (if p.hour >= 12 { "PM" } else { "AM" }).to_string(),
                b'B' => {
                    let sse = self.ts;
                    let mut r = ((sse % 86_400) + 3600) * 10;
                    if r < 0 {
                        r += 864_000;
                    }
                    format!("{:03}", (r / 864) % 1000)
                }
                b'g' => (if !p.hour.is_multiple_of(12) { p.hour % 12 } else { 12 }).to_string(),
                b'G' => p.hour.to_string(),
                b'h' => format!("{:02}", if !p.hour.is_multiple_of(12) { p.hour % 12 } else { 12 }),
                b'H' => format!("{:02}", p.hour),
                b'i' => format!("{:02}", p.minute),
                b's' => format!("{:02}", p.second),
                b'u' => format!("{:06}", p.micro),
                b'v' => format!("{:03}", p.micro / 1000),
                b'e' => self.tz.get_name(),
                b'I' => (p.zone.dst as u8).to_string(),
                b'O' | b'P' | b'p' => {
                    let a = &p.zone.abbr;
                    if c == b'p' && (a == "UTC" || a == "Z" || a == "GMT+0000") {
                        "Z".to_string()
                    } else {
                        fmt_offset(p.zone.offset, c != b'O')
                    }
                }
                b'T' => p.zone.abbr.clone(),
                b'Z' => p.zone.offset.to_string(),
                b'c' => format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
                    y,
                    p.month,
                    p.day,
                    p.hour,
                    p.minute,
                    p.second,
                    fmt_offset(p.zone.offset, true)
                ),
                b'r' => format!(
                    "{}, {:02} {} {:04} {:02}:{:02}:{:02} {}",
                    DAY_SHORT[p.weekday as usize],
                    p.day,
                    MON_SHORT[p.month as usize - 1],
                    y,
                    p.hour,
                    p.minute,
                    p.second,
                    fmt_offset(p.zone.offset, false)
                ),
                b'U' => self.ts.to_string(),
                b'\\' => {
                    if i < f.len() {
                        i += 1;
                    }
                    // A trailing backslash outputs the terminating NUL byte, like PHP.
                    out.push(f.get(i).copied().unwrap_or(0));
                    i += 1;
                    continue;
                }
                other => {
                    out.push(other);
                    i += 1;
                    continue;
                }
            };
            out.extend_from_slice(piece.as_bytes());
            i += 1;
        }
        String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    /// `date_create( $string, $timezone )`. `now` is the current time (seconds, micros).
    /// Returns `None` where PHP returns `false`.
    pub fn create(s: &str, tz: &TimeZone, now: (i64, u32)) -> Option<DateTime> {
        crate::timelib::date_create(s, tz, now)
    }
}

fn fmt_offset(off: i32, colon: bool) -> String {
    let sign = if off < 0 { '-' } else { '+' };
    let h = (off / 3600).unsigned_abs();
    let m = ((off % 3600) / 60).unsigned_abs();
    if colon {
        format!("{sign}{h:02}:{m:02}")
    } else {
        format!("{sign}{h:02}{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: (i64, u32) = (1_796_704_004, 900_068);

    fn ny() -> TimeZone {
        TimeZone::new("America/New_York").unwrap()
    }

    #[test]
    fn civil_roundtrip() {
        for days in [-1_000_000i64, -719_468, -1, 0, 1, 19_000, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m as i64, d as i64), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn formats_like_php() {
        let f = "d D j l N S w z W F m M n t L o X x Y y a A B g G h H i s u v e I O P p T Z c r U";
        // Captured from PHP 8.3.
        let cases = [
            ("UTC", "14 Tue 14 Tuesday 2 th 2 317 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 pm PM 967 10 22 10 22 13 20 000000 000 UTC 0 +0000 +00:00 Z UTC 0 2023-11-14T22:13:20+00:00 Tue, 14 Nov 2023 22:13:20 +0000 1700000000"),
            ("+05:30", "15 Wed 15 Wednesday 3 th 3 318 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 am AM 967 3 3 03 03 43 20 000000 000 +05:30 0 +0530 +05:30 +05:30 GMT+0530 19800 2023-11-15T03:43:20+05:30 Wed, 15 Nov 2023 03:43:20 +0530 1700000000"),
            ("+00:00", "14 Tue 14 Tuesday 2 th 2 317 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 pm PM 967 10 22 10 22 13 20 000000 000 +00:00 0 +0000 +00:00 Z GMT+0000 0 2023-11-14T22:13:20+00:00 Tue, 14 Nov 2023 22:13:20 +0000 1700000000"),
            ("Europe/Paris", "14 Tue 14 Tuesday 2 th 2 317 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 pm PM 967 11 23 11 23 13 20 000000 000 Europe/Paris 0 +0100 +01:00 +01:00 CET 3600 2023-11-14T23:13:20+01:00 Tue, 14 Nov 2023 23:13:20 +0100 1700000000"),
            ("America/Sao_Paulo", "14 Tue 14 Tuesday 2 th 2 317 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 pm PM 967 7 19 07 19 13 20 000000 000 America/Sao_Paulo 0 -0300 -03:00 -03:00 -03 -10800 2023-11-14T19:13:20-03:00 Tue, 14 Nov 2023 19:13:20 -0300 1700000000"),
            ("Australia/Lord_Howe", "15 Wed 15 Wednesday 3 th 3 318 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 am AM 967 9 9 09 09 13 20 000000 000 Australia/Lord_Howe 1 +1100 +11:00 +11:00 +11 39600 2023-11-15T09:13:20+11:00 Wed, 15 Nov 2023 09:13:20 +1100 1700000000"),
        ];
        for (tz, want) in cases {
            let d = DateTime::from_timestamp(1_700_000_000, TimeZone::new(tz).unwrap());
            assert_eq!(d.format(f), want, "{tz}");
        }
        let f2 = "Y o x X y c r B U";
        let utc = TimeZone::utc();
        let edge = [
            (-62_000_000_000i64, "0005 5 0005 +0005 05 0005-04-19T09:46:40+00:00 Tue, 19 Apr 0005 09:46:40 +0000 449 -62000000000"),
            (253_402_300_800, "10000 9999 +10000 +10000 00 10000-01-01T00:00:00+00:00 Sat, 01 Jan 10000 00:00:00 +0000 041 253402300800"),
            (-100, "1969 1970 1969 +1969 69 1969-12-31T23:58:20+00:00 Wed, 31 Dec 1969 23:58:20 +0000 040 -100"),
            (-62_198_755_200, "-0001 -2 -0001 -0001 -1 -001-01-01T00:00:00+00:00 Fri, 01 Jan -001 00:00:00 +0000 041 -62198755200"),
        ];
        for (ts, want) in edge {
            assert_eq!(DateTime::from_timestamp(ts, utc.clone()).format(f2), want, "{ts}");
        }
        assert_eq!(DateTime::from_timestamp(0, utc.clone()).format("Y\\"), "1970\0");
        assert_eq!(DateTime::from_timestamp(0, utc).format("\\Y\\m\\\\d"), "Ym\\01");
    }

    #[test]
    fn zone_names() {
        assert_eq!(TimeZone::new("utc").unwrap().get_name(), "UTC");
        assert_eq!(TimeZone::new("+530").unwrap().get_name(), "+05:30");
        assert_eq!(TimeZone::new("GMT+2").unwrap().get_name(), "+02:00");
        assert_eq!(TimeZone::new("europe/paris").unwrap().get_name(), "europe/paris");
        assert!(TimeZone::new("bogus").is_none());
        assert!(TimeZone::new("US/Eastern").is_none());
        let d = DateTime::from_timestamp(1_700_000_000, TimeZone::new("CEST").unwrap());
        assert_eq!(d.format("e T P I"), "CEST CEST +02:00 1");
        let d = DateTime::from_timestamp(1_700_000_000, TimeZone::new("Europe/London").unwrap());
        assert_eq!(d.format("p T e I"), "+00:00 GMT Europe/London 0");
    }

    #[test]
    fn parses_like_php() {
        let tz = ny();
        let f = "Y-m-d H:i:s.u T e U";
        // Captured from PHP 8.3 (date_create( $s, new DateTimeZone( 'America/New_York' ) )).
        let cases = [
            ("2023-11-05 01:30:00", "2023-11-05 01:30:00.000000 EDT America/New_York 1699162200"),
            ("2023-03-12 02:30:00", "2023-03-12 03:30:00.000000 EDT America/New_York 1678606200"),
            ("2023-11-14T22:13:20Z", "2023-11-14 22:13:20.000000 Z Z 1700000000"),
            ("20231114T22:13:20", "2023-11-14 22:13:20.000000 EST America/New_York 1700018000"),
            ("2023-11-14 22:13:20 +05:00", "2023-11-14 22:13:20.000000 GMT+0500 +05:00 1699982000"),
            ("2023-11-14 22:13:20.123456", "2023-11-14 22:13:20.123456 EST America/New_York 1700018000"),
            ("2023-11-14", "2023-11-14 00:00:00.000000 EST America/New_York 1699938000"),
            ("2023-11", "2023-11-01 00:00:00.000000 EDT America/New_York 1698811200"),
            ("11/14/2023", "2023-11-14 00:00:00.000000 EST America/New_York 1699938000"),
            ("14.11.2023", "2023-11-14 00:00:00.000000 EST America/New_York 1699938000"),
            ("Nov 14, 2023 3pm", "2023-11-14 15:00:00.000000 EST America/New_York 1699992000"),
            ("14 November 2023", "2023-11-14 00:00:00.000000 EST America/New_York 1699938000"),
            ("+1 day", "2026-12-08 23:26:44.900068 EST America/New_York 1796790404"),
            ("2023-11-14 22:13:20 Europe/Paris", "2023-11-14 22:13:20.000000 CET Europe/Paris 1699996400"),
            ("tomorrow", "2026-12-08 00:00:00.000000 EST America/New_York 1796706000"),
            ("2023-11-14 24:00:00", "2023-11-15 00:00:00.000000 EST America/New_York 1700024400"),
            ("2023-11-14 23:59:60", "2023-11-15 00:00:00.000000 EST America/New_York 1700024400"),
            ("2023-1-5 1:2:3", "2023-01-05 01:02:03.000000 EST America/New_York 1672898523"),
            ("", "2026-12-07 23:26:44.900068 EST America/New_York 1796704004"),
            ("2023-00-10", "2022-12-10 00:00:00.000000 EST America/New_York 1670648400"),
            ("2023-11-14T22:13", "2023-11-14 22:13:00.000000 EST America/New_York 1700017980"),
            ("2023-11-14 22:13:20 GMT+0200", "2023-11-14 22:13:20.000000 GMT+0200 +02:00 1699992800"),
            ("2023-11-14 10pm", "2023-11-14 22:00:00.000000 EST America/New_York 1700017200"),
            ("@1700000000.5", "2023-11-14 22:13:20.500000 GMT+0000 +00:00 1700000000"),
            ("2023-02-30", "2023-03-02 00:00:00.000000 EST America/New_York 1677733200"),
            ("Tue, 14 Nov 2023 22:13:20 +0000", "2023-11-14 22:13:20.000000 GMT+0000 +00:00 1700000000"),
        ];
        for (s, want) in cases {
            let got = DateTime::create(s, &tz, NOW).map(|d| d.format(f)).unwrap_or_else(|| "false".into());
            assert_eq!(got, want, "input {s:?}");
        }
        let utc = TimeZone::utc();
        let f2 = "Y-m-d H:i:s.u T e";
        // Captured from PHP 8.3 with UTC and "now" = 2026-12-08 04:26:44.900068 UTC.
        for (s, want) in [
            ("November", "2026-11-08 00:00:00.000000 UTC UTC"),
            ("Nov 14", "2026-11-14 00:00:00.000000 UTC UTC"),
            ("monday", "2026-12-14 00:00:00.000000 UTC UTC"),
            ("next monday", "2026-12-14 00:00:00.000000 UTC UTC"),
            ("November 2023", "2023-11-01 00:00:00.000000 UTC UTC"),
            ("14 Nov", "2026-11-14 00:00:00.000000 UTC UTC"),
            ("3 hours ago", "2026-12-08 01:26:44.900068 UTC UTC"),
            ("Nov 14 2023 10:00", "2023-11-14 10:00:00.000000 UTC UTC"),
            ("0000-00-00 00:00:00", "-0001-11-30 00:00:00.000000 UTC UTC"),
            ("2023-11-14 22:13:20 EST", "2023-11-14 22:13:20.000000 EST EST"),
            ("2023-11-14 22:13:20 UTC", "2023-11-14 22:13:20.000000 UTC UTC"),
            ("2023-11-14 22:13:20 GMT", "2023-11-14 22:13:20.000000 GMT GMT"),
            ("2023-11-14T22:13:20.5+01:00", "2023-11-14 22:13:20.500000 GMT+0100 +01:00"),
        ] {
            let got = DateTime::create(s, &utc, NOW).map(|d| d.format(f2)).unwrap_or_else(|| "false".into());
            assert_eq!(got, want, "input {s:?}");
        }
        for bad in ["garbage", "2023-13-01", "1700000000", "2023-02-32", "2023-11-14T22:13:20,5"] {
            assert!(DateTime::create(bad, &tz, NOW).is_none(), "{bad}");
        }
    }
}
