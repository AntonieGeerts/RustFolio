//! Number and duration formatting: PHP `round()` / `number_format()` (PHP 8.3
//! algorithms) and WordPress' `number_format_i18n()`, `size_format()`,
//! `human_time_diff()` and `human_readable_duration()`.

use crate::l10n::{_n, _x};
use crate::locale::wp_locale;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Ctx, Value, json};

/// `MINUTE_IN_SECONDS`.
pub const MINUTE_IN_SECONDS: i64 = 60;
/// `HOUR_IN_SECONDS`.
pub const HOUR_IN_SECONDS: i64 = 3600;
/// `DAY_IN_SECONDS`.
pub const DAY_IN_SECONDS: i64 = 86_400;
/// `WEEK_IN_SECONDS`.
pub const WEEK_IN_SECONDS: i64 = 604_800;
/// `MONTH_IN_SECONDS`.
pub const MONTH_IN_SECONDS: i64 = 2_592_000;
/// `YEAR_IN_SECONDS`.
pub const YEAR_IN_SECONDS: i64 = 31_536_000;

/// `KB_IN_BYTES`.
pub const KB_IN_BYTES: f64 = 1024.0;
/// `MB_IN_BYTES`.
pub const MB_IN_BYTES: f64 = 1024.0 * KB_IN_BYTES;
/// `GB_IN_BYTES`.
pub const GB_IN_BYTES: f64 = 1024.0 * MB_IN_BYTES;
/// `TB_IN_BYTES`.
pub const TB_IN_BYTES: f64 = 1024.0 * GB_IN_BYTES;
/// `PB_IN_BYTES`.
pub const PB_IN_BYTES: f64 = 1024.0 * TB_IN_BYTES;
/// `EB_IN_BYTES`.
pub const EB_IN_BYTES: f64 = 1024.0 * PB_IN_BYTES;
/// `ZB_IN_BYTES`.
pub const ZB_IN_BYTES: f64 = 1024.0 * EB_IN_BYTES;
/// `YB_IN_BYTES`.
pub const YB_IN_BYTES: f64 = 1024.0 * ZB_IN_BYTES;

fn php_intpow10(power: i32) -> f64 {
    if !(0..=22).contains(&power) {
        return 10f64.powi(power);
    }
    [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22]
        [power as usize]
}

fn php_round_helper(value: f64) -> f64 {
    if value >= 0.0 { (value + 0.5).floor() } else { (value - 0.5).ceil() }
}

fn php_round_get_basic(value: f64, places: i32) -> f64 {
    let f1 = php_intpow10(places.abs());
    if places >= 0 { value * f1 } else { value / f1 }
}

/// PHP 8.3 `round( $value, $places )` (`PHP_ROUND_HALF_UP`, with pre-rounding).
pub fn php_round(value: f64, places: i32) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let places = places.max(i32::MIN + 1);
    let precision_places = 14 - value.abs().log10().floor() as i32;
    let f1 = php_intpow10(places.abs());
    let mut tmp_value;
    if precision_places > places && precision_places - 15 < places {
        let use_precision = precision_places;
        tmp_value = php_round_helper(php_round_get_basic(value, use_precision));
        let use_precision = (places - use_precision).max(i32::MIN + 1);
        // because places < precision_places
        tmp_value /= php_intpow10(use_precision.abs());
    } else {
        tmp_value = if places >= 0 { value * f1 } else { value / f1 };
        if tmp_value.abs() >= 1e15 {
            return value;
        }
    }
    tmp_value = php_round_helper(tmp_value);
    if places.abs() < 23 {
        if places > 0 { tmp_value / f1 } else { tmp_value * f1 }
    } else {
        let s = format!("{tmp_value:15.6}e{}", -places);
        s.trim().parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(value)
    }
}

/// PHP `number_format( $num, $decimals, $decimal_separator, $thousands_separator )`.
pub fn number_format(num: f64, decimals: u32, dec_point: &str, thousands_sep: &str) -> String {
    let mut d = num;
    let mut is_negative = false;
    if d < 0.0 {
        is_negative = true;
        d = -d;
    }
    let dec = decimals.min(i32::MAX as u32) as i32;
    d = php_round(d, dec);
    let tmpbuf = format!("{:.*}", dec as usize, d);
    if is_negative && d == 0.0 {
        is_negative = false;
    }
    if !tmpbuf.as_bytes().first().is_some_and(|c| c.is_ascii_digit()) {
        return tmpbuf;
    }
    let (int_part, frac_part) = match tmpbuf.split_once('.') {
        Some((i, f)) if dec > 0 => (i.to_string(), Some(f.to_string())),
        _ => (tmpbuf.clone(), None),
    };
    let mut out = String::with_capacity(tmpbuf.len() + 8);
    if is_negative {
        out.push('-');
    }
    let digits = int_part.as_bytes();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push_str(thousands_sep);
        }
        out.push(*c as char);
    }
    if dec > 0 {
        out.push_str(dec_point);
        let f = frac_part.unwrap_or_default();
        out.push_str(&f);
        for _ in f.len()..dec as usize {
            out.push('0');
        }
    }
    out
}

/// `number_format_i18n( $number, $decimals )` — locale-aware `number_format()`
/// (filter `number_format_i18n`).
pub fn number_format_i18n(ctx: &Ctx, number: f64, decimals: u32) -> String {
    let loc = wp_locale(ctx);
    let formatted = number_format(number, decimals, &loc.number_format.decimal_point, &loc.number_format.thousands_sep);
    apply_filters_str(ctx, "number_format_i18n", formatted, &[num_value(number), json!(decimals)])
}

fn num_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9.0e15 { json!(n as i64) } else { json!(n) }
}

/// `size_format( $bytes, $decimals )` — `"1 KB"`, `"2.5 MB"` ...; `None` (PHP `false`)
/// for negative sizes. `bytes == 0` is treated as PHP's integer `0`.
pub fn size_format(ctx: &Ctx, bytes: f64, decimals: u32) -> Option<String> {
    let quant: [(String, f64); 9] = [
        (_x(ctx, "YB", "unit symbol", "default"), YB_IN_BYTES),
        (_x(ctx, "ZB", "unit symbol", "default"), ZB_IN_BYTES),
        (_x(ctx, "EB", "unit symbol", "default"), EB_IN_BYTES),
        (_x(ctx, "PB", "unit symbol", "default"), PB_IN_BYTES),
        (_x(ctx, "TB", "unit symbol", "default"), TB_IN_BYTES),
        (_x(ctx, "GB", "unit symbol", "default"), GB_IN_BYTES),
        (_x(ctx, "MB", "unit symbol", "default"), MB_IN_BYTES),
        (_x(ctx, "KB", "unit symbol", "default"), KB_IN_BYTES),
        (_x(ctx, "B", "unit symbol", "default"), 1.0),
    ];
    if bytes == 0.0 {
        return Some(format!("{} {}", number_format_i18n(ctx, 0.0, decimals), _x(ctx, "B", "unit symbol", "default")));
    }
    for (unit, mag) in quant.iter() {
        if bytes >= *mag {
            return Some(format!("{} {}", number_format_i18n(ctx, bytes / mag, decimals), unit));
        }
    }
    None
}

/// `human_time_diff( $from, $to )` — `"5 minutes"`-style difference (`to` defaults to now;
/// filter `human_time_diff`).
pub fn human_time_diff(ctx: &Ctx, from: i64, to: Option<i64>) -> String {
    let to = match to {
        Some(t) if t != 0 => t,
        _ => ctx.time(),
    };
    let diff = (to - from).abs();
    let r = |unit: i64| -> i64 { (php_round(diff as f64 / unit as f64, 0) as i64).max(1) };
    let fmt = |single: &str, plural: &str, n: i64| -> String { _n(ctx, single, plural, n, "default").replace("%s", &n.to_string()) };
    let since = if diff < MINUTE_IN_SECONDS {
        let secs = diff.max(1);
        fmt("%s second", "%s seconds", secs)
    } else if diff < HOUR_IN_SECONDS {
        fmt("%s minute", "%s minutes", r(MINUTE_IN_SECONDS))
    } else if diff < DAY_IN_SECONDS {
        fmt("%s hour", "%s hours", r(HOUR_IN_SECONDS))
    } else if diff < WEEK_IN_SECONDS {
        fmt("%s day", "%s days", r(DAY_IN_SECONDS))
    } else if diff < MONTH_IN_SECONDS {
        fmt("%s week", "%s weeks", r(WEEK_IN_SECONDS))
    } else if diff < YEAR_IN_SECONDS {
        fmt("%s month", "%s months", r(MONTH_IN_SECONDS))
    } else {
        fmt("%s year", "%s years", r(YEAR_IN_SECONDS))
    };
    apply_filters_str(ctx, "human_time_diff", since, &[json!(diff), json!(from), json!(to)])
}

/// `human_readable_duration( $duration )` — `"1 hour, 2 minutes, 3 seconds"` from
/// `HH:ii:ss` / `ii:ss`; `None` (PHP `false`) for invalid input.
pub fn human_readable_duration(ctx: &Ctx, duration: &str) -> Option<String> {
    let duration = duration.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'));
    if duration.is_empty() || duration == "0" {
        return None;
    }
    let duration = duration.strip_prefix('-').unwrap_or(duration);
    let parts: Vec<&str> = duration.split(':').collect();
    let two = |s: &str| !s.is_empty() && s.len() <= 2 && s.bytes().all(|c| c.is_ascii_digit()) && (s.len() == 1 || s.as_bytes()[0] <= b'5');
    let (hour, minute, second) = match parts.len() {
        3 => {
            if parts[0].is_empty() || !parts[0].bytes().all(|c| c.is_ascii_digit()) || !two(parts[1]) || !two(parts[2]) {
                return None;
            }
            (Some(parts[0]), parts[1], parts[2])
        }
        2 => {
            if !two(parts[0]) || !two(parts[1]) {
                return None;
            }
            (None, parts[0], parts[1])
        }
        _ => return None,
    };
    let mut out: Vec<String> = Vec::new();
    let n = |s: &str| rf_core::php::intval(s);
    if let Some(h) = hour {
        out.push(_n(ctx, "%s hour", "%s hours", n(h), "default").replace("%s", &n(h).to_string()));
    }
    out.push(_n(ctx, "%s minute", "%s minutes", n(minute), "default").replace("%s", &n(minute).to_string()));
    out.push(_n(ctx, "%s second", "%s seconds", n(second), "default").replace("%s", &n(second).to_string()));
    Some(out.join(", "))
}

/// Applies the `number_format_i18n` filter without formatting (helper for callers that
/// format themselves).
pub fn filter_number_format_i18n(ctx: &Ctx, formatted: String, number: f64, decimals: u32) -> String {
    let v = apply_filters(ctx, "number_format_i18n", Value::String(formatted), &[num_value(number), json!(decimals)]);
    rf_core::php::to_php_string(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_round_matches_php_8_3() {
        // Captured from PHP 8.3 round().
        let cases: &[(f64, i32, f64)] = &[
            (1.005, 2, 1.01),
            (0.285, 2, 0.29),
            (5.055, 2, 5.06),
            (0.49999999999999994, 0, 1.0),
            (2.5, 0, 3.0),
            (-2.5, 0, -3.0),
            (1.955, 2, 1.96),
            (1234.5678, 2, 1234.57),
            (1.45, 1, 1.5),
            (1.55, 1, 1.6),
            (2.675, 2, 2.68),
            (999.9999, 2, 1000.0),
        ];
        for (v, p, want) in cases {
            assert_eq!(php_round(*v, *p), *want, "round({v}, {p})");
        }
    }

    #[test]
    fn number_format_matches_php() {
        assert_eq!(number_format(1234.5678, 2, ".", ","), "1,234.57");
        assert_eq!(number_format(-0.4, 0, ".", ","), "0");
        assert_eq!(number_format(-1234.5, 0, ".", ","), "-1,235");
        assert_eq!(number_format(1e20, 2, ".", ","), "100,000,000,000,000,000,000.00");
        assert_eq!(number_format(999.9999, 2, ".", ","), "1,000.00");
        assert_eq!(number_format(0.5, 0, ".", ","), "1");
        assert_eq!(number_format(1234567.891, 3, ",", "&nbsp;"), "1&nbsp;234&nbsp;567,891");
        assert_eq!(number_format(12.0, 0, ".", ","), "12");
        assert_eq!(number_format(100.0, 0, ".", ","), "100");
    }
}
