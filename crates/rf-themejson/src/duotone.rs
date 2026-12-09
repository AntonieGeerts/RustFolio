//! The parts of `WP_Duotone` (wp-includes/class-wp-duotone.php) needed by theme.json:
//! colour parsing (the `colord` port) and SVG filter generation for duotone presets.

use crate::arr::{aget, php_float_to_string, php_round, values};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::Value;

/// An RGBA colour as produced by `WP_Duotone::colord_parse()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

fn clamp(n: f64, min: f64, max: f64) -> f64 {
    if n > max {
        max
    } else if n > min {
        n
    } else {
        min
    }
}

fn clamp_hue(degrees: f64) -> f64 {
    let d = if degrees.is_finite() {
        ((degrees as i64) % 360) as f64
    } else {
        0.0
    };
    if d > 0.0 { d } else { d + 360.0 }
}

fn parse_hue(value: &str, unit: &str) -> f64 {
    let factor = match unit {
        "grad" => 360.0 / 400.0,
        "turn" => 360.0,
        "rad" => 360.0 / (std::f64::consts::PI * 2.0),
        _ => 1.0,
    };
    rf_core::php::floatval(value) * factor
}

static HEX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^#([0-9a-f]{3,8})$").unwrap());

/// `WP_Duotone::colord_parse_hex()`.
fn parse_hex(hex: &str) -> Option<Rgba> {
    let c = HEX_RE.captures(hex)?;
    let h = c.get(1)?.as_str();
    let p = |s: &str| i64::from_str_radix(s, 16).unwrap_or(0) as f64;
    let ch = |i: usize| h[i..i + 1].repeat(2);
    if h.len() <= 4 {
        let a = if h.len() == 4 {
            php_round(p(&ch(3)) / 255.0, 2)
        } else {
            1.0
        };
        return Some(Rgba {
            r: p(&ch(0)),
            g: p(&ch(1)),
            b: p(&ch(2)),
            a,
        });
    }
    if h.len() == 6 || h.len() == 8 {
        let a = if h.len() == 8 {
            php_round(p(&h[6..8]) / 255.0, 2)
        } else {
            1.0
        };
        return Some(Rgba {
            r: p(&h[0..2]),
            g: p(&h[2..4]),
            b: p(&h[4..6]),
            a,
        });
    }
    None
}

static RGBA_COMMA: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^rgba?\(\s*([+-]?\d*\.?\d+)(%)?\s*,\s*([+-]?\d*\.?\d+)(%)?\s*,\s*([+-]?\d*\.?\d+)(%)?\s*(?:,\s*([+-]?\d*\.?\d+)(%)?\s*)?\)$").unwrap()
});
static RGBA_SPACE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^rgba?\(\s*([+-]?\d*\.?\d+)(%)?\s+([+-]?\d*\.?\d+)(%)?\s+([+-]?\d*\.?\d+)(%)?\s*(?:/\s*([+-]?\d*\.?\d+)(%)?\s*)?\)$").unwrap()
});

fn groups(c: &regex::Captures, n: usize) -> Vec<String> {
    (0..=n)
        .map(|i| c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default())
        .collect()
}

/// `WP_Duotone::colord_parse_rgba_string()`.
fn parse_rgba_string(input: &str) -> Option<Rgba> {
    let c = RGBA_COMMA
        .captures(input)
        .or_else(|| RGBA_SPACE.captures(input))?;
    let m = groups(&c, 8);
    if m[2] != m[4] || m[4] != m[6] {
        return None;
    }
    let f = rf_core::php::floatval;
    let div = |pct: &str| if pct.is_empty() { 1.0 } else { 100.0 / 255.0 };
    let a = if m[7].is_empty() {
        1.0
    } else {
        f(&m[7]) / if m[8].is_empty() { 1.0 } else { 100.0 }
    };
    Some(Rgba {
        r: clamp(f(&m[1]) / div(&m[2]), 0.0, 255.0),
        g: clamp(f(&m[3]) / div(&m[4]), 0.0, 255.0),
        b: clamp(f(&m[5]) / div(&m[6]), 0.0, 255.0),
        a: clamp(a, 0.0, 1.0),
    })
}

static HSLA_COMMA: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^hsla?\(\s*([+-]?\d*\.?\d+)(deg|rad|grad|turn)?\s*,\s*([+-]?\d*\.?\d+)%\s*,\s*([+-]?\d*\.?\d+)%\s*(?:,\s*([+-]?\d*\.?\d+)(%)?\s*)?\)$").unwrap()
});
static HSLA_SPACE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^hsla?\(\s*([+-]?\d*\.?\d+)(deg|rad|grad|turn)?\s+([+-]?\d*\.?\d+)%\s+([+-]?\d*\.?\d+)%\s*(?:/\s*([+-]?\d*\.?\d+)(%)?\s*)?\)$").unwrap()
});

/// `WP_Duotone::colord_parse_hsla_string()`.
fn parse_hsla_string(input: &str) -> Option<Rgba> {
    let c = HSLA_COMMA
        .captures(input)
        .or_else(|| HSLA_SPACE.captures(input))?;
    let m = groups(&c, 6);
    let f = rf_core::php::floatval;
    let h = clamp_hue(parse_hue(&m[1], &m[2].to_lowercase()));
    let s = clamp(f(&m[3]), 0.0, 100.0);
    let l = clamp(f(&m[4]), 0.0, 100.0);
    let a = clamp(
        if m[5].is_empty() {
            1.0
        } else {
            f(&m[5]) / if m[6].is_empty() { 1.0 } else { 100.0 }
        },
        0.0,
        1.0,
    );
    // colord_hsla_to_hsva()
    let s2 = s * (if l < 50.0 { l } else { 100.0 - l }) / 100.0;
    let hs = if s2 > 0.0 {
        ((2.0 * s2) / (l + s2)) * 100.0
    } else {
        0.0
    };
    let v = l + s2;
    // colord_hsva_to_rgba()
    let hh6 = (h / 360.0) * 6.0;
    let sv = hs / 100.0;
    let vv = v / 100.0;
    let hh = hh6.floor();
    let b = vv * (1.0 - sv);
    let cc = vv * (1.0 - (hh6 - hh) * sv);
    let d = vv * (1.0 - (1.0 - hh6 + hh) * sv);
    let module = ((hh as i64) % 6) as usize;
    Some(Rgba {
        r: [vv, cc, b, b, d, vv][module] * 255.0,
        g: [d, vv, vv, cc, b, b][module] * 255.0,
        b: [b, b, d, vv, vv, cc][module] * 255.0,
        a,
    })
}

/// `WP_Duotone::colord_parse()`.
pub fn colord_parse(input: &str) -> Option<Rgba> {
    parse_hex(input)
        .or_else(|| parse_rgba_string(input))
        .or_else(|| parse_hsla_string(input))
}

const SVG_TEMPLATE: &str = "\n\t\t<svg\n\t\t\txmlns=\"http://www.w3.org/2000/svg\"\n\t\t\tviewBox=\"0 0 0 0\"\n\t\t\twidth=\"0\"\n\t\t\theight=\"0\"\n\t\t\tfocusable=\"false\"\n\t\t\trole=\"none\"\n\t\t\tstyle=\"visibility: hidden; position: absolute; left: -9999px; overflow: hidden;\"\n\t\t>\n\t\t\t<defs>\n\t\t\t\t<filter id=\"{ID}\">\n\t\t\t\t\t<feColorMatrix\n\t\t\t\t\t\tcolor-interpolation-filters=\"sRGB\"\n\t\t\t\t\t\ttype=\"matrix\"\n\t\t\t\t\t\tvalues=\"\n\t\t\t\t\t\t\t.299 .587 .114 0 0\n\t\t\t\t\t\t\t.299 .587 .114 0 0\n\t\t\t\t\t\t\t.299 .587 .114 0 0\n\t\t\t\t\t\t\t.299 .587 .114 0 0\n\t\t\t\t\t\t\"\n\t\t\t\t\t/>\n\t\t\t\t\t<feComponentTransfer color-interpolation-filters=\"sRGB\" >\n\t\t\t\t\t\t<feFuncR type=\"table\" tableValues=\"{R}\" />\n\t\t\t\t\t\t<feFuncG type=\"table\" tableValues=\"{G}\" />\n\t\t\t\t\t\t<feFuncB type=\"table\" tableValues=\"{B}\" />\n\t\t\t\t\t\t<feFuncA type=\"table\" tableValues=\"{A}\" />\n\t\t\t\t\t</feComponentTransfer>\n\t\t\t\t\t<feComposite in2=\"SourceGraphic\" operator=\"in\" />\n\t\t\t\t</filter>\n\t\t\t</defs>\n\t\t</svg>\n\n\t\t";

static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());

/// `WP_Duotone::get_filter_svg( $filter_id, $colors )` (non-`SCRIPT_DEBUG` output unless
/// `script_debug` is set).
pub fn get_filter_svg(filter_id: &str, colors: &Value, script_debug: bool) -> String {
    let mut ch: [Vec<String>; 4] = Default::default();
    for color_str in values(colors) {
        let Some(c) = color_str.as_str().and_then(colord_parse) else {
            tracing::warn!(
                "\"{}\" in theme.json settings.color.duotone is not a hex or rgb string.",
                crate::arr::to_str(color_str)
            );
            continue;
        };
        ch[0].push(php_float_to_string(c.r / 255.0));
        ch[1].push(php_float_to_string(c.g / 255.0));
        ch[2].push(php_float_to_string(c.b / 255.0));
        ch[3].push(php_float_to_string(c.a));
    }
    let esc = rf_core::escape::esc_attr;
    let svg = SVG_TEMPLATE
        .replace("{ID}", &esc(filter_id))
        .replace("{R}", &esc(&ch[0].join(" ")))
        .replace("{G}", &esc(&ch[1].join(" ")))
        .replace("{B}", &esc(&ch[2].join(" ")))
        .replace("{A}", &esc(&ch[3].join(" ")));
    if script_debug {
        return svg;
    }
    let svg = WS_RE.replace_all(&svg, " ").replace("> <", "><");
    svg.trim_matches(|c| {
        c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\0' || c == '\x0B'
    })
    .to_string()
}

/// `WP_Duotone::get_filter_svg_from_preset( $preset )` (deprecated in WordPress 6.3).
pub fn get_filter_svg_from_preset(preset: &Value) -> String {
    let filter_id = aget(preset, "slug")
        .filter(|v| !v.is_null())
        .map(|s| format!("wp-duotone-{}", crate::arr::to_str(s)))
        .unwrap_or_default();
    get_filter_svg(
        &filter_id,
        aget(preset, "colors").unwrap_or(&Value::Null),
        false,
    )
}

/// `WP_Duotone::get_filter_css_property_value_from_preset( $preset )`.
pub fn get_filter_css_property_value_from_preset(preset: &Value) -> String {
    if let Some(Value::String(c)) = aget(preset, "colors") {
        return c.clone();
    }
    let filter_id = aget(preset, "slug")
        .filter(|v| !v.is_null())
        .map(|s| format!("wp-duotone-{}", crate::arr::to_str(s)))
        .unwrap_or_default();
    format!("url(#{filter_id})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_colors() {
        assert_eq!(
            colord_parse("#fff"),
            Some(Rgba {
                r: 255.0,
                g: 255.0,
                b: 255.0,
                a: 1.0
            })
        );
        assert_eq!(colord_parse("#11223380").map(|c| c.a), Some(0.5));
        assert_eq!(colord_parse("rgb(255, 0, 0)").map(|c| c.r), Some(255.0));
        assert!(colord_parse("hsl(120, 100%, 50%)").is_some());
        assert!(colord_parse("nope").is_none());
    }
}
