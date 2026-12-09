//! `wp_timezone_choice()` (functions.php) and the timezone helpers of
//! `wp-admin/options-general.php` (DST state and next transition).
//!
//! PHP's `timezone_identifiers_list()` (with the system tzdata Debian/Ubuntu PHP builds use)
//! is the content of `/usr/share/zoneinfo/zone.tab` plus `UTC`, sorted; RustFolio reads the
//! same file and falls back to the canonical chrono-tz zones when it is missing.

use crate::util::*;
use chrono::{Offset, TimeZone as _};
use chrono_tz::{OffsetComponents, OffsetName, Tz};
use rf_core::Ctx;
use std::cmp::Ordering;

const ZONE_TAB: &str = "/usr/share/zoneinfo/zone.tab";

/// `timezone_identifiers_list()` (`DateTimeZone::ALL`).
pub fn timezone_identifiers_list() -> Vec<String> {
    static LIST: once_cell::sync::Lazy<Vec<String>> = once_cell::sync::Lazy::new(|| {
        let mut out: Vec<String> = match std::fs::read_to_string(ZONE_TAB) {
            Ok(s) => s
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split('\t').nth(2).map(|z| z.trim().to_string()))
                .filter(|z| !z.is_empty())
                .collect(),
            Err(_) => {
                let regions = ["Africa/", "America/", "Antarctica/", "Arctic/", "Asia/", "Atlantic/", "Australia/", "Europe/", "Indian/", "Pacific/"];
                chrono_tz::TZ_VARIANTS
                    .iter()
                    .map(|t| t.name().to_string())
                    .filter(|n| regions.iter().any(|r| n.starts_with(r)))
                    .collect()
            }
        };
        out.push("UTC".into());
        out.sort();
        out.dedup();
        out
    });
    LIST.clone()
}

/// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )` membership.
pub fn is_timezone_identifier_with_bc(name: &str) -> bool {
    timezone_identifiers_list().iter().any(|z| z == name) || name.parse::<Tz>().is_ok()
}

struct Zone {
    continent: String,
    city: String,
    subcity: String,
    t_continent: String,
    t_city: String,
    t_subcity: String,
}

/// `_wp_timezone_choice_usort_callback()`.
fn usort_callback(a: &Zone, b: &Zone) -> Ordering {
    if a.continent == "Etc" && b.continent == "Etc" {
        if a.city.starts_with("GMT+") && b.city.starts_with("GMT+") {
            return strnatcasecmp(&a.city, &b.city).reverse();
        }
        if a.city == "UTC" {
            return if b.city.starts_with("GMT+") { Ordering::Greater } else { Ordering::Less };
        }
        if b.city == "UTC" {
            return if a.city.starts_with("GMT+") { Ordering::Less } else { Ordering::Greater };
        }
        return strnatcasecmp(&a.city, &b.city);
    }
    if a.t_continent == b.t_continent {
        if a.t_city == b.t_city {
            return strnatcasecmp(&a.t_subcity, &b.t_subcity);
        }
        return strnatcasecmp(&a.t_city, &b.t_city);
    }
    if a.continent == "Etc" {
        return Ordering::Greater;
    }
    if b.continent == "Etc" {
        return Ordering::Less;
    }
    strnatcasecmp(&a.t_continent, &b.t_continent)
}

/// `wp_timezone_choice( $selected_zone, $locale )`.
pub fn wp_timezone_choice(ctx: &Ctx, selected_zone: &str, _locale: Option<&str>) -> String {
    let continents = ["Africa", "America", "Antarctica", "Arctic", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific"];
    let tz_identifiers = timezone_identifiers_list();
    let tr = |s: &str| rf_l10n::translate(ctx, &s.replace('_', " "), "continents-cities");
    let mut zonen: Vec<Zone> = Vec::new();
    for zone in &tz_identifiers {
        let parts: Vec<&str> = zone.split('/').collect();
        if !continents.contains(&parts[0]) {
            continue;
        }
        let ex = |i: usize| parts.get(i).is_some_and(|p| !p.is_empty() && *p != "0");
        let e3 = ex(0) && parts[0] != "Etc";
        let e4 = ex(1) && e3;
        let e5 = ex(2) && e3;
        zonen.push(Zone {
            continent: if ex(0) { parts[0].to_string() } else { String::new() },
            city: if ex(1) { parts[1].to_string() } else { String::new() },
            subcity: if ex(2) { parts[2].to_string() } else { String::new() },
            t_continent: if e3 { tr(parts[0]) } else { String::new() },
            t_city: if e4 { tr(parts[1]) } else { String::new() },
            t_subcity: if e5 { tr(parts[2]) } else { String::new() },
        });
    }
    zonen.sort_by(usort_callback);

    let mut structure: Vec<String> = Vec::new();
    if selected_zone.is_empty() {
        structure.push(format!("<option selected=\"selected\" value=\"\">{}</option>", __(ctx, "Select a city")));
    }
    if !tz_identifiers.iter().any(|z| z == selected_zone) && is_timezone_identifier_with_bc(selected_zone) {
        structure.push(format!(
            "<option selected=\"selected\" value=\"{}\" dir=\"auto\">{}</option>",
            esc_attr(ctx, selected_zone),
            esc_html(ctx, selected_zone)
        ));
    }
    for (key, zone) in zonen.iter().enumerate() {
        let mut value = vec![zone.continent.clone()];
        let display = if zone.city.is_empty() {
            zone.t_continent.clone()
        } else {
            if key == 0 || zonen[key - 1].continent != zone.continent {
                structure.push(format!("<optgroup label=\"{}\" dir=\"auto\">", esc_attr(ctx, &zone.t_continent)));
            }
            value.push(zone.city.clone());
            let mut d = zone.t_city.clone();
            if !zone.subcity.is_empty() {
                value.push(zone.subcity.clone());
                d.push_str(" - ");
                d.push_str(&zone.t_subcity);
            }
            d
        };
        let value = value.join("/");
        let sel = if value == selected_zone { "selected=\"selected\" " } else { "" };
        structure.push(format!("<option {sel}value=\"{}\" dir=\"auto\">{}</option>", esc_attr(ctx, &value), esc_html(ctx, &display)));
        if !zone.city.is_empty() && zonen.get(key + 1).is_none_or(|n| n.continent != zone.continent) {
            structure.push("</optgroup>".into());
        }
    }
    structure.push(format!("<optgroup label=\"{}\" dir=\"auto\">", esc_attr__(ctx, "UTC")));
    let sel = if selected_zone == "UTC" { "selected=\"selected\" " } else { "" };
    structure.push(format!("<option {sel}value=\"{}\" dir=\"auto\">{}</option>", esc_attr(ctx, "UTC"), __(ctx, "UTC")));
    structure.push("</optgroup>".into());
    structure.push(format!("<optgroup label=\"{}\" dir=\"auto\">", esc_attr__(ctx, "Manual Offsets")));
    let offsets = [
        "-12", "-11.5", "-11", "-10.5", "-10", "-9.5", "-9", "-8.5", "-8", "-7.5", "-7", "-6.5", "-6", "-5.5", "-5", "-4.5", "-4", "-3.5", "-3",
        "-2.5", "-2", "-1.5", "-1", "-0.5", "+0", "+0.5", "+1", "+1.5", "+2", "+2.5", "+3", "+3.5", "+4", "+4.5", "+5", "+5.5", "+5.75", "+6",
        "+6.5", "+7", "+7.5", "+8", "+8.5", "+8.75", "+9", "+9.5", "+10", "+10.5", "+11", "+11.5", "+12", "+12.75", "+13", "+13.75", "+14",
    ];
    for off in offsets {
        let offset_value = format!("UTC{off}");
        let offset_name = format!("UTC{}", off.replace(".25", ":15").replace(".5", ":30").replace(".75", ":45"));
        let sel = if offset_value == selected_zone { "selected=\"selected\" " } else { "" };
        structure.push(format!(
            "<option {sel}value=\"{}\" dir=\"auto\">{}</option>",
            esc_attr(ctx, &offset_value),
            esc_html(ctx, &offset_name)
        ));
    }
    structure.push("</optgroup>".into());
    structure.join("\n")
}

/// `(int) $now->format( 'I' )` for zone `tz` at `ts`.
pub fn is_dst(tz: &str, ts: i64) -> bool {
    let Ok(tz) = tz.parse::<Tz>() else { return false };
    let Some(dt) = tz.timestamp_opt(ts, 0).single() else { return false };
    !dt.offset().dst_offset().is_zero()
}

fn offset_at(tz: &Tz, ts: i64) -> (i32, bool, String) {
    match tz.timestamp_opt(ts, 0).single() {
        Some(dt) => {
            let o = dt.offset();
            (o.fix().local_minus_utc(), !o.dst_offset().is_zero(), o.abbreviation().unwrap_or_default().to_string())
        }
        None => (0, false, String::new()),
    }
}

/// `timezone_transitions_get( timezone_open( $tz ), $ts )[1]`: the next transition after
/// `ts` as `(timestamp, isdst)`, or `None` when the zone has no further transitions.
pub fn next_transition(tz: &str, ts: i64) -> Option<(i64, bool)> {
    let zone: Tz = tz.parse().ok()?;
    let start = offset_at(&zone, ts);
    // Scan forward in 1-day steps (up to ~40 years), then bisect to the exact second.
    let day = 86_400i64;
    let mut lo = ts;
    let mut hi = None;
    for i in 1..=(366 * 40) {
        let t = ts + i * day;
        if offset_at(&zone, t) != start {
            hi = Some(t);
            break;
        }
        lo = t;
    }
    let mut hi = hi?;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if offset_at(&zone, mid) != start {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some((hi, offset_at(&zone, hi).1))
}
