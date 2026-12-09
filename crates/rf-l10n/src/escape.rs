//! WordPress-exact HTML escaping used by the `esc_html__()` family.
//!
//! rf-l10n may not depend on rf-formatting, so this module replicates
//! `_wp_specialchars( $text, ENT_QUOTES )` with `double_encode = false`
//! (which runs `wp_kses_normalize_entities()` first and then PHP's
//! `htmlspecialchars()`), plus the `esc_html` / `attribute_escape` filters.

use rf_core::hooks::apply_filters_str;
use rf_core::{Ctx, Value};

/// `$allowedentitynames` from `wp-includes/kses.php`.
pub const ALLOWED_ENTITY_NAMES: &[&str] = &[
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy",
    "reg", "macr", "deg", "plusmn", "acute", "micro", "para", "middot", "cedil", "ordm", "raquo", "iquest", "Agrave",
    "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave",
    "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash",
    "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml",
    "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth",
    "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml",
    "yacute", "thorn", "yuml", "quot", "amp", "lt", "gt", "apos", "OElig", "oelig", "Scaron", "scaron", "Yuml",
    "circ", "tilde", "ensp", "emsp", "thinsp", "zwnj", "zwj", "lrm", "rlm", "ndash", "mdash", "lsquo", "rsquo",
    "sbquo", "ldquo", "rdquo", "bdquo", "dagger", "Dagger", "permil", "lsaquo", "rsaquo", "euro", "fnof", "Alpha",
    "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa", "Lambda", "Mu", "Nu", "Xi",
    "Omicron", "Pi", "Rho", "Sigma", "Tau", "Upsilon", "Phi", "Chi", "Psi", "Omega", "alpha", "beta", "gamma",
    "delta", "epsilon", "zeta", "eta", "theta", "iota", "kappa", "lambda", "mu", "nu", "xi", "omicron", "pi", "rho",
    "sigmaf", "sigma", "tau", "upsilon", "phi", "chi", "psi", "omega", "thetasym", "upsih", "piv", "bull", "hellip",
    "prime", "Prime", "oline", "frasl", "weierp", "image", "real", "trade", "alefsym", "larr", "uarr", "rarr", "darr",
    "harr", "crarr", "lArr", "uArr", "rArr", "dArr", "hArr", "forall", "part", "exist", "empty", "nabla", "isin",
    "notin", "ni", "prod", "sum", "minus", "lowast", "radic", "prop", "infin", "ang", "and", "or", "cap", "cup",
    "int", "sim", "cong", "asymp", "ne", "equiv", "le", "ge", "sub", "sup", "nsub", "sube", "supe", "oplus",
    "otimes", "perp", "sdot", "lceil", "rceil", "lfloor", "rfloor", "lang", "rang", "loz", "spades", "clubs",
    "hearts", "diams", "sup1", "sup2", "sup3", "frac14", "frac12", "frac34", "there4",
];

/// `valid_unicode()`.
pub fn valid_unicode(i: u64) -> bool {
    i == 0x9
        || i == 0xA
        || i == 0xD
        || (0x20..=0xD7FF).contains(&i)
        || (0xE000..=0xFFFD).contains(&i)
        || (0x10000..=0x10FFFF).contains(&i)
}

/// Tries to normalize an entity starting at `s` (which begins right after a `&`).
/// Returns `(replacement, consumed_bytes)` when one of the `wp_kses_normalize_entities()`
/// patterns matches; `None` means the `&` stays disarmed (`&amp;`).
fn normalize_entity_at(s: &[u8]) -> Option<(String, usize)> {
    if s.first() == Some(&b'#') {
        // /&amp;#[Xx](0*[1-9A-Fa-f][0-9A-Fa-f]{0,5});/
        if matches!(s.get(1), Some(b'x') | Some(b'X')) {
            let mut j = 2;
            while s.get(j) == Some(&b'0') {
                j += 1;
            }
            let start_sig = j;
            if !s.get(j).is_some_and(|c| c.is_ascii_hexdigit() && *c != b'0') {
                // `0*` is greedy but may backtrack: `0*[1-9A-Fa-f]` needs a non-zero hex digit.
                return None;
            }
            j += 1;
            let mut k = 0;
            while k < 5 && s.get(j).is_some_and(|c| c.is_ascii_hexdigit()) {
                j += 1;
                k += 1;
            }
            if s.get(j) != Some(&b';') {
                return None;
            }
            let hexchars = std::str::from_utf8(&s[2..j]).ok()?;
            let sig = std::str::from_utf8(&s[start_sig..j]).ok()?;
            let val = u64::from_str_radix(sig, 16).ok()?;
            let rep = if valid_unicode(val) {
                format!("&#x{};", hexchars.trim_start_matches('0'))
            } else {
                format!("&amp;#x{hexchars};")
            };
            return Some((rep, j + 1));
        }
        // /&amp;#(0*[1-9][0-9]{0,6});/
        let mut j = 1;
        while s.get(j) == Some(&b'0') {
            j += 1;
        }
        let start_sig = j;
        if !s.get(j).is_some_and(|c| (b'1'..=b'9').contains(c)) {
            return None;
        }
        j += 1;
        let mut k = 0;
        while k < 6 && s.get(j).is_some_and(|c| c.is_ascii_digit()) {
            j += 1;
            k += 1;
        }
        if s.get(j) != Some(&b';') {
            return None;
        }
        let digits = std::str::from_utf8(&s[1..j]).ok()?;
        let sig = std::str::from_utf8(&s[start_sig..j]).ok()?;
        let val: u64 = sig.parse().ok()?;
        let rep = if valid_unicode(val) { format!("&#{sig:0>3};") } else { format!("&amp;#{digits};") };
        return Some((rep, j + 1));
    }
    // /&amp;([A-Za-z]{2,8}[0-9]{0,2});/
    let mut j = 0;
    while j < 8 && s.get(j).is_some_and(|c| c.is_ascii_alphabetic()) {
        j += 1;
    }
    if j < 2 {
        return None;
    }
    let mut k = 0;
    while k < 2 && s.get(j).is_some_and(|c| c.is_ascii_digit()) {
        j += 1;
        k += 1;
    }
    if s.get(j) != Some(&b';') {
        return None;
    }
    let name = std::str::from_utf8(&s[..j]).ok()?;
    // PHP's htmlspecialchars(double_encode=false) only keeps entities from its HTML 4.01
    // table; WordPress' list additionally contains `apos`, which therefore gets re-encoded.
    let rep = if ALLOWED_ENTITY_NAMES.contains(&name) && name != "apos" {
        format!("&{name};")
    } else {
        format!("&amp;{name};")
    };
    Some((rep, j + 1))
}

/// `_wp_specialchars( $text, ENT_QUOTES, false, false )` — escapes `& < > " '` without
/// double-encoding valid entities, exactly like WordPress (entity normalization included).
pub fn wp_specialchars_quotes(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !text.bytes().any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\'')) {
        return text.to_string();
    }
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0;
    let mut plain_start = 0;
    while i < b.len() {
        let c = b[i];
        let rep: Option<(String, usize)> = match c {
            b'&' => match normalize_entity_at(&b[i + 1..]) {
                Some((r, used)) => Some((r, used + 1)),
                None => Some(("&amp;".to_string(), 1)),
            },
            b'<' => Some(("&lt;".into(), 1)),
            b'>' => Some(("&gt;".into(), 1)),
            b'"' => Some(("&quot;".into(), 1)),
            b'\'' => Some(("&#039;".into(), 1)),
            _ => None,
        };
        match rep {
            Some((r, used)) => {
                out.push_str(&text[plain_start..i]);
                out.push_str(&r);
                i += used;
                plain_start = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&text[plain_start..]);
    out
}

/// `esc_html()` (with the `esc_html` filter).
pub fn esc_html(ctx: &Ctx, text: &str) -> String {
    let safe = wp_specialchars_quotes(text);
    apply_filters_str(ctx, "esc_html", safe, &[Value::String(text.to_string())])
}

/// `esc_attr()` (with the `attribute_escape` filter).
pub fn esc_attr(ctx: &Ctx, text: &str) -> String {
    let safe = wp_specialchars_quotes(text);
    apply_filters_str(ctx, "attribute_escape", safe, &[Value::String(text.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_wordpress_esc_html() {
        // Captured from wp-php: esc_html(...)
        assert_eq!(
            wp_specialchars_quotes(
                "&apos; &foo; &#0; &#x41; &#X0041; &#65; &#00065; &#x110000; &amp &nbsp; & <a href=\"x\">'"
            ),
            "&amp;apos; &amp;foo; &amp;#0; &#x41; &#x41; &#065; &#065; &amp;#x110000; &amp;amp &nbsp; &amp; &lt;a href=&quot;x&quot;&gt;&#039;"
        );
        assert_eq!(
            wp_specialchars_quotes("&#99999999; &#1234567; &#xD800; &sup3;"),
            "&amp;#99999999; &amp;#1234567; &amp;#xD800; &sup3;"
        );
        assert_eq!(wp_specialchars_quotes("plain é"), "plain é");
        assert_eq!(wp_specialchars_quotes("a &amp; b &#8217; c"), "a &amp; b &#8217; c");
    }
}
