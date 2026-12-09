//! Character references: a port of `WP_HTML_Decoder` (HTML5 decoding used by kses'
//! attribute parsing), PHP's HTML 4.01 entity list, numeric entity decoding, and
//! `ent2ncr()`.

use crate::data::ent2ncr_data::ENT2NCR;
use crate::data::html5_entities_data::HTML5_NAMED_CHARACTER_REFERENCES;
use crate::data::html401_data::HTML401_ENTITY_NAMES;
use once_cell::sync::Lazy;
use rf_core::Ctx;
use rf_core::Value;
use std::collections::{HashMap, HashSet};

static HTML5: Lazy<HashMap<&'static str, &'static str>> =
    Lazy::new(|| HTML5_NAMED_CHARACTER_REFERENCES.iter().copied().collect());
static HTML5_MAX_LEN: Lazy<usize> = Lazy::new(|| {
    HTML5_NAMED_CHARACTER_REFERENCES
        .iter()
        .map(|(k, _)| k.len())
        .max()
        .unwrap_or(0)
});
static HTML401: Lazy<HashSet<&'static str>> =
    Lazy::new(|| HTML401_ENTITY_NAMES.iter().copied().collect());

/// Whether `name` (without `&`/`;`) is an HTML 4.01 named entity known to PHP.
pub fn is_html401_entity(name: &str) -> bool {
    HTML401.contains(name)
}

/// Look up an HTML5 named character reference, e.g. `"amp;"` or `"amp"`.
pub fn html5_named_reference(name: &str) -> Option<&'static str> {
    HTML5.get(name).copied()
}

/// Decoding context for [`read_character_reference`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeContext {
    /// Text node (`'data'`).
    Data,
    /// Attribute value (`'attribute'`): legacy references followed by `=`/alnum are not decoded.
    Attribute,
}

/// `WP_HTML_Decoder::read_character_reference()`: decode the character reference at
/// `at` (which must be `&`). Returns the replacement and its byte length in `text`.
pub fn read_character_reference(
    context: DecodeContext,
    text: &[u8],
    at: usize,
) -> Option<(String, usize)> {
    let length = text.len();
    if at + 1 >= length || text[at] != b'&' {
        return None;
    }
    if text[at + 1] == b'#' {
        if at + 2 >= length {
            return None;
        }
        let mut digits_at = at + 2;
        let hex = text[digits_at] == b'x' || text[digits_at] == b'X';
        let max_digits = if hex { 6 } else { 7 };
        if hex {
            digits_at += 1;
        }
        let is_digit = |c: u8| {
            if hex {
                c.is_ascii_hexdigit()
            } else {
                c.is_ascii_digit()
            }
        };
        let mut zero_count = 0;
        while digits_at + zero_count < length && text[digits_at + zero_count] == b'0' {
            zero_count += 1;
        }
        let mut digit_count = 0;
        while digits_at + zero_count + digit_count < length
            && is_digit(text[digits_at + zero_count + digit_count])
        {
            digit_count += 1;
        }
        let after_digits = digits_at + zero_count + digit_count;
        let has_semicolon = after_digits < length && text[after_digits] == b';';
        let end_of_span = if has_semicolon {
            after_digits + 1
        } else {
            after_digits
        };
        if digit_count == 0 && zero_count == 0 {
            return None;
        }
        if digit_count == 0 || digit_count > max_digits {
            return Some(("\u{FFFD}".to_string(), end_of_span - at));
        }
        let digits = std::str::from_utf8(&text[digits_at + zero_count..after_digits]).ok()?;
        let mut cp = u32::from_str_radix(digits, if hex { 16 } else { 10 }).unwrap_or(u32::MAX);
        if (0x80..=0x9F).contains(&cp) {
            const W1252: [u32; 32] = [
                0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030,
                0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D,
                0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E,
                0x0178,
            ];
            cp = W1252[(cp - 0x80) as usize];
        }
        return Some((code_point_to_utf8(cp), end_of_span - at));
    }
    let name_at = at + 1;
    if name_at + 2 > length {
        return None;
    }
    // Longest matching name (names are ASCII alphanumerics with an optional trailing `;`).
    let mut run = 0;
    while name_at + run < length
        && text[name_at + run].is_ascii_alphanumeric()
        && run < *HTML5_MAX_LEN
    {
        run += 1;
    }
    let with_semi = name_at + run < length && text[name_at + run] == b';';
    let max = (run + with_semi as usize).min(*HTML5_MAX_LEN);
    let mut found: Option<(&'static str, usize)> = None;
    let mut len = max;
    while len >= 2 {
        if let Ok(name) = std::str::from_utf8(&text[name_at..name_at + len])
            && let Some(r) = HTML5.get(name)
        {
            found = Some((r, len));
            break;
        }
        len -= 1;
    }
    let (replacement, name_length) = found?;
    let after_name = name_at + name_length;
    if context != DecodeContext::Attribute || text[after_name - 1] == b';' || after_name >= length {
        return Some((replacement.to_string(), after_name - at));
    }
    let follower = text[after_name];
    if follower == b'=' || follower.is_ascii_alphanumeric() {
        return None;
    }
    Some((replacement.to_string(), after_name - at))
}

/// `WP_HTML_Decoder::code_point_to_utf8_bytes()`.
pub fn code_point_to_utf8(cp: u32) -> String {
    match char::from_u32(cp) {
        Some(c) => c.to_string(),
        None => "\u{FFFD}".to_string(),
    }
}

/// `WP_HTML_Decoder::decode()`.
pub fn decode(context: DecodeContext, text: &str) -> String {
    let b = text.as_bytes();
    let end = b.len();
    let mut decoded: Vec<u8> = Vec::new();
    let mut at = 0;
    let mut was_at = 0;
    while at < end {
        let Some(off) = b[at..].iter().position(|&c| c == b'&') else {
            break;
        };
        let next = at + off;
        if let Some((rep, len)) = read_character_reference(context, b, next) {
            decoded.extend_from_slice(&b[was_at..next]);
            decoded.extend_from_slice(rep.as_bytes());
            at = next + len;
            was_at = at;
            continue;
        }
        at = next + 1;
    }
    if was_at == 0 {
        return text.to_string();
    }
    decoded.extend_from_slice(&b[was_at..]);
    crate::preg::to_string(decoded)
}

/// `WP_HTML_Decoder::decode_attribute()`.
pub fn decode_attribute(text: &str) -> String {
    decode(DecodeContext::Attribute, text)
}

/// `WP_HTML_Decoder::decode_text_node()`.
pub fn decode_text_node(text: &str) -> String {
    decode(DecodeContext::Data, text)
}

/// PHP `html_entity_decode()` restricted to numeric references (`&#123;`, `&#x1F600;`),
/// as used on emoji entity lists.
pub fn decode_numeric_entities(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        if b[i] == b'&' && b.get(i + 1) == Some(&b'#') {
            let hex = matches!(b.get(i + 2), Some(b'x') | Some(b'X'));
            let ds = if hex { i + 3 } else { i + 2 };
            let mut j = ds;
            while j < b.len()
                && (if hex {
                    b[j].is_ascii_hexdigit()
                } else {
                    b[j].is_ascii_digit()
                })
            {
                j += 1;
            }
            if j > ds
                && b.get(j) == Some(&b';')
                && let Some(c) = u32::from_str_radix(&text[ds..j], if hex { 16 } else { 10 })
                    .ok()
                    .and_then(char::from_u32)
            {
                out.push_str(&text[start..i]);
                out.push(c);
                i = j + 1;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[start..]);
    out
}

/// Document type flag of [`html_entity_decode_ex`] (`ENT_HTML401`, `ENT_XML1`, `ENT_XHTML`,
/// `ENT_HTML5`): selects the named-entity table and the code points numeric references
/// may decode to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EntDocType {
    /// `ENT_HTML401` (PHP's default): the 252 HTML 4.01 entities (no `&apos;`).
    #[default]
    Html401,
    /// `ENT_XML1`: only `amp`, `lt`, `gt`, `quot`, `apos`.
    Xml1,
    /// `ENT_XHTML`: the HTML 4.01 entities plus `&apos;`.
    Xhtml,
    /// `ENT_HTML5`: every `;`-terminated HTML5 named character reference.
    Html5,
}

/// `unicode_cp_is_allowed()` of ext/standard/html.c.
fn unicode_cp_is_allowed(cp: u32, doctype: EntDocType) -> bool {
    match doctype {
        EntDocType::Html401 => {
            (0x20..=0x7E).contains(&cp)
                || cp == 0x0A
                || cp == 0x09
                || cp == 0x0D
                || (0xA0..=0xD7FF).contains(&cp)
                || (0xE000..=0x10FFFF).contains(&cp)
        }
        EntDocType::Html5 => {
            (0x20..=0x7E).contains(&cp)
                || ((0x09..=0x0D).contains(&cp) && cp != 0x0B)
                || (0xA0..=0xD7FF).contains(&cp)
                || ((0xE000..=0x10FFFF).contains(&cp)
                    && (cp & 0xFFFF) < 0xFFFE
                    && !(0xFDD0..=0xFDEF).contains(&cp))
        }
        EntDocType::Xhtml | EntDocType::Xml1 => {
            (0x20..=0xD7FF).contains(&cp)
                || cp == 0x0A
                || cp == 0x09
                || cp == 0x0D
                || ((0xE000..=0x10FFFF).contains(&cp) && cp != 0xFFFE && cp != 0xFFFF)
        }
    }
}

/// The replacement text of the named entity `name` (without `&`/`;`) for `doctype`.
fn resolve_named_entity(name: &str, doctype: EntDocType) -> Option<&'static str> {
    match doctype {
        EntDocType::Html5 => HTML5.get(format!("{name};").as_str()).copied(),
        EntDocType::Xml1 => match name {
            "amp" => Some("&"),
            "lt" => Some("<"),
            "gt" => Some(">"),
            "quot" => Some("\""),
            "apos" => Some("'"),
            _ => None,
        },
        EntDocType::Html401 | EntDocType::Xhtml => {
            // HTML 4.01 maps these two to U+2329/U+232A (HTML5: U+27E8/U+27E9).
            if name == "lang" {
                Some("\u{2329}")
            } else if name == "rang" {
                Some("\u{232A}")
            } else if HTML401.contains(name) {
                HTML5.get(format!("{name};").as_str()).copied()
            } else if doctype == EntDocType::Xhtml && name == "apos" {
                Some("'")
            } else {
                None
            }
        }
    }
}

/// PHP `html_entity_decode( $string )` with PHP 8's default flags
/// (`ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`, UTF-8).
pub fn html_entity_decode(text: &str) -> String {
    html_entity_decode_ex(text, crate::phpfn::Quotes::Both, EntDocType::Html401)
}

/// PHP `html_entity_decode( $string, $quotes | $doctype, 'UTF-8' )` — a port of
/// `traverse_for_entities()` (ext/standard/html.c): only `;`-terminated references are
/// decoded; numeric references must denote a code point allowed by the document type
/// (`&#0;`, `&#x80;`, surrogates stay encoded); `'`/`"` are only decoded when the quote
/// flags include them.
pub fn html_entity_decode_ex(
    text: &str,
    quotes: crate::phpfn::Quotes,
    doctype: EntDocType,
) -> String {
    use crate::phpfn::Quotes;
    let b = text.as_bytes();
    let n = b.len();
    if !b.contains(&b'&') {
        return text.to_string();
    }
    let quote_ok = |c: char| match c {
        '\'' => quotes == Quotes::Both,
        '"' => quotes != Quotes::None,
        _ => true,
    };
    let mut out: Vec<u8> = Vec::with_capacity(n);
    let mut p = 0;
    while p < n {
        // "assumes there are no single-char entities"
        if b[p] != b'&' || p + 3 >= n {
            out.push(b[p]);
            p += 1;
            continue;
        }
        let mut decoded: Option<(String, usize)> = None;
        if b[p + 1] == b'#' {
            let mut q = p + 2;
            let hex = b[q] == b'x' || b[q] == b'X';
            if hex {
                q += 1;
            }
            let is_digit = |c: u8| if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() };
            if q < n && is_digit(b[q]) {
                // strtol( ..., 16 ) also accepts a "0x" prefix.
                if hex
                    && b[q] == b'0'
                    && q + 2 < n
                    && (b[q + 1] == b'x' || b[q + 1] == b'X')
                    && b[q + 2].is_ascii_hexdigit()
                {
                    q += 2;
                }
                let start = q;
                let mut code: u64 = 0;
                while q < n && is_digit(b[q]) {
                    let d = (b[q] as char).to_digit(16).unwrap_or(0) as u64;
                    code = code
                        .saturating_mul(if hex { 16 } else { 10 })
                        .saturating_add(d);
                    q += 1;
                }
                if q > start && q < n && b[q] == b';' && code <= 0x10FFFF {
                    let cp = code as u32;
                    if unicode_cp_is_allowed(cp, doctype)
                        && !(doctype == EntDocType::Html5 && cp == 0x0D)
                        && let Some(c) = char::from_u32(cp)
                        && quote_ok(c)
                    {
                        decoded = Some((c.to_string(), q + 1));
                    }
                }
            }
        } else {
            let mut q = p + 1;
            while q < n && b[q].is_ascii_alphanumeric() {
                q += 1;
            }
            if q > p + 1
                && q < n
                && b[q] == b';'
                && let Some(rep) = resolve_named_entity(&text[p + 1..q], doctype)
                && rep.chars().next().is_some_and(quote_ok)
            {
                decoded = Some((rep.to_string(), q + 1));
            }
        }
        match decoded {
            Some((rep, next)) => {
                out.extend_from_slice(rep.as_bytes());
                p = next;
            }
            None => {
                out.push(b'&');
                p += 1;
            }
        }
    }
    crate::preg::to_string(out)
}

/// PHP `html_entity_decode( "&$name;", ENT_HTML5 )` for a single named entity.
pub fn decode_named_html5(name: &str) -> Option<&'static str> {
    HTML5.get(format!("{name};").as_str()).copied()
}

/// `ent2ncr()`: converts named entities into numbered entities. Honors `pre_ent2ncr`.
pub fn ent2ncr(ctx: &Ctx, text: &str) -> String {
    if rf_core::hooks::has_filter(ctx, "pre_ent2ncr") {
        let f = rf_core::hooks::apply_filters(
            ctx,
            "pre_ent2ncr",
            Value::Null,
            &[Value::String(text.to_string())],
        );
        if !f.is_null() {
            return rf_core::php::to_php_string(&f);
        }
    }
    ent2ncr_raw(text)
}

/// `ent2ncr()` without the `pre_ent2ncr` filter.
pub fn ent2ncr_raw(text: &str) -> String {
    crate::phpfn::str_replace_seq(text, ENT2NCR)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoding() {
        assert_eq!(
            decode_attribute("&eacute;&lt; &amp;amp; &notit; &not=x &#x41;&#65&#0;&#x80;"),
            "é< &amp; &notit; &not=x AA\u{FFFD}€"
        );
        assert_eq!(decode_text_node("&notit;"), "¬it;");
        assert_eq!(decode_numeric_entities("&#x1f600;&#65;"), "😀A");
    }
}
