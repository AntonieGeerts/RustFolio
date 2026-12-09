//! Port of `WP_HTML_Decoder` (`wp-includes/html-api/class-wp-html-decoder.php`).
//!
//! Decodes HTML character references in text nodes and attribute values following the
//! HTML5 tokenizer rules exactly as WordPress does, including the "attribute" context
//! rule for ambiguous ampersands and the Windows-1252 remapping of C1 numeric references.

use crate::named_refs::{MAX_NAME_LENGTH, NAMED_CHARACTER_REFERENCES};
use std::borrow::Cow;

/// Decoding context: text in a `#text` node (`'data'`) or inside an attribute value
/// (`'attribute'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeContext {
    /// `'data'` — text node content.
    Data,
    /// `'attribute'` — attribute value.
    Attribute,
}

/// Case sensitivity for [`attribute_starts_with`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaseSensitivity {
    /// `'case-sensitive'`
    CaseSensitive,
    /// `'ascii-case-insensitive'`
    AsciiCaseInsensitive,
}

/// Looks up the longest named character reference starting at `text[at..]`.
///
/// Port of `WP_Token_Map::read_token()` as used with `$html5_named_character_references`:
/// the longest (case-sensitive) name found at the offset wins.
pub fn read_named_reference(text: &[u8], at: usize) -> Option<(&'static str, usize)> {
    let remaining = text.len().saturating_sub(at);
    let max = remaining.min(MAX_NAME_LENGTH);
    if max < 2 {
        return None;
    }
    // Quick reject: names are ASCII alphanumerics (plus a trailing `;`).
    if !text[at].is_ascii_alphabetic() {
        return None;
    }
    for len in (2..=max).rev() {
        let cand = &text[at..at + len];
        if let Ok(i) =
            NAMED_CHARACTER_REFERENCES.binary_search_by(|(name, _)| name.as_bytes().cmp(cand))
        {
            return Some((NAMED_CHARACTER_REFERENCES[i].1, len));
        }
    }
    None
}

/// `WP_HTML_Decoder::attribute_starts_with()` — whether an attribute value, after
/// decoding, starts with the given plain string, without decoding the full value.
pub fn attribute_starts_with(
    haystack: &str,
    search_text: &str,
    case_sensitivity: CaseSensitivity,
) -> bool {
    let hay = haystack.as_bytes();
    let search = search_text.as_bytes();
    let search_length = search.len();
    let loose_case = case_sensitivity == CaseSensitivity::AsciiCaseInsensitive;
    let haystack_end = hay.len();
    let mut search_at = 0;
    let mut haystack_at = 0;

    while search_at < search_length && haystack_at < haystack_end {
        let chars_match = if loose_case {
            hay[haystack_at].eq_ignore_ascii_case(&search[search_at])
        } else {
            hay[haystack_at] == search[search_at]
        };

        let is_introducer = hay[haystack_at] == b'&';
        let next_chunk = if is_introducer {
            read_character_reference_bytes(DecodeContext::Attribute, hay, haystack_at)
        } else {
            None
        };

        match next_chunk {
            None if !chars_match => return false,
            None => {
                haystack_at += 1;
                search_at += 1;
                continue;
            }
            Some((chunk, token_length)) => {
                let chunk = chunk.as_bytes();
                let match_length = chunk.len().min(search_length - search_at);
                let a = &search[search_at..search_at + match_length];
                let b = &chunk[..match_length];
                let equal = if loose_case {
                    a.eq_ignore_ascii_case(b)
                } else {
                    a == b
                };
                if !equal {
                    return false;
                }
                haystack_at += token_length;
                search_at += match_length;
            }
        }
    }

    search_at == search_length
}

/// `WP_HTML_Decoder::decode_text_node()`.
pub fn decode_text_node(text: &str) -> String {
    decode(DecodeContext::Data, text).into_owned()
}

/// `WP_HTML_Decoder::decode_attribute()`.
pub fn decode_attribute(text: &str) -> String {
    decode(DecodeContext::Attribute, text).into_owned()
}

/// `WP_HTML_Decoder::decode()` — decodes all character references in `text`.
pub fn decode(context: DecodeContext, text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let end = bytes.len();
    let mut at = 0;
    let mut was_at = 0;
    let mut decoded = String::new();

    while at < end {
        let Some(rel) = memchr(b'&', &bytes[at..]) else {
            break;
        };
        let next_character_reference_at = at + rel;
        if let Some((replacement, token_length)) =
            read_character_reference_bytes(context, bytes, next_character_reference_at)
        {
            at = next_character_reference_at;
            decoded.push_str(&text[was_at..at]);
            decoded.push_str(&replacement);
            at += token_length;
            was_at = at;
            continue;
        }
        at = next_character_reference_at + 1;
    }

    if was_at == 0 {
        return Cow::Borrowed(text);
    }
    if was_at < end {
        decoded.push_str(&text[was_at..]);
    }
    Cow::Owned(decoded)
}

fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&b| b == needle)
}

/// `WP_HTML_Decoder::read_character_reference()`.
///
/// Attempts to read a character reference at byte offset `at` of `text`. Returns the
/// decoded replacement and the number of bytes of `text` the reference spans.
pub fn read_character_reference(
    context: DecodeContext,
    text: &str,
    at: usize,
) -> Option<(Cow<'static, str>, usize)> {
    read_character_reference_bytes(context, text.as_bytes(), at)
}

const WINDOWS_1252_MAPPING: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

/// Byte-level variant of [`read_character_reference`].
pub fn read_character_reference_bytes(
    context: DecodeContext,
    text: &[u8],
    at: usize,
) -> Option<(Cow<'static, str>, usize)> {
    let length = text.len();
    if at + 1 >= length {
        return None;
    }
    if text[at] != b'&' {
        return None;
    }

    if text[at + 1] == b'#' {
        if at + 2 >= length {
            return None;
        }
        let mut digits_at = at + 2;
        let (base, max_digits, hex) = if text[digits_at] == b'x' || text[digits_at] == b'X' {
            digits_at += 1;
            (16, 6, true)
        } else {
            (10, 7, false)
        };

        let zero_count = text
            .get(digits_at..)
            .map_or(0, |s| s.iter().take_while(|&&c| c == b'0').count());
        let digit_start = digits_at + zero_count;
        let digit_count = text.get(digit_start..).map_or(0, |s| {
            s.iter()
                .take_while(|&&c| {
                    if hex {
                        c.is_ascii_hexdigit()
                    } else {
                        c.is_ascii_digit()
                    }
                })
                .count()
        });
        let after_digits = digit_start + digit_count;
        let has_semicolon = after_digits < length && text[after_digits] == b';';
        let end_of_span = if has_semicolon {
            after_digits + 1
        } else {
            after_digits
        };

        if digit_count == 0 && zero_count == 0 {
            return None;
        }
        if digit_count == 0 {
            return Some((Cow::Borrowed("\u{FFFD}"), end_of_span - at));
        }
        if digit_count > max_digits {
            return Some((Cow::Borrowed("\u{FFFD}"), end_of_span - at));
        }

        let digits = std::str::from_utf8(&text[digit_start..after_digits]).unwrap_or("0");
        let mut code_point = u32::from_str_radix(digits, base).unwrap_or(0);
        if (0x80..=0x9F).contains(&code_point) {
            code_point = WINDOWS_1252_MAPPING[(code_point - 0x80) as usize];
        }
        return Some((
            Cow::Owned(code_point_to_utf8_bytes(code_point)),
            end_of_span - at,
        ));
    }

    let name_at = at + 1;
    if name_at + 2 > length {
        return None;
    }

    let (replacement, name_length) = read_named_reference(text, name_at)?;
    let after_name = name_at + name_length;

    if context != DecodeContext::Attribute || text[after_name - 1] == b';' || after_name >= length {
        return Some((Cow::Borrowed(replacement), after_name - at));
    }

    let follower = text[after_name];
    if follower == b'=' || follower.is_ascii_alphanumeric() {
        return None;
    }

    Some((Cow::Borrowed(replacement), after_name - at))
}

/// `WP_HTML_Decoder::code_point_to_utf8_bytes()` — invalid code points become U+FFFD.
pub fn code_point_to_utf8_bytes(code_point: u32) -> String {
    match char::from_u32(code_point) {
        Some(c) => c.to_string(),
        None => "\u{FFFD}".to_string(),
    }
}
