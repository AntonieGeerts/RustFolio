//! A minimal HTML tag scanner following `WP_HTML_Tag_Processor`'s tokenization and
//! attribute parsing rules (`parse_next_attribute()`), used where WordPress' formatting
//! code relies on the HTML API: `wp_kses_hair()`, `get_url_in_content()` and
//! `_wp_kses_sanitize_note_mention_classes()`. Comments (including `--!>` closers and
//! abruptly closed `<!-->`), bogus comments, RCDATA/RAWTEXT elements and SCRIPT data
//! (with its escaped / double-escaped states) are skipped like the Tag Processor does;
//! duplicate attributes are recorded so they can be removed together.
//! (The complete HTML API lives in rf-html, which wave-1 crates may not depend on.)

use crate::entities::decode_attribute;

/// A tag found by [`scan_tags`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedTag {
    /// Tag name as written.
    pub name: String,
    pub closing: bool,
    /// Attributes in source order (first declaration wins). Names are lower-cased
    /// (`comparable` names); `None` value = boolean attribute; values are decoded.
    pub attributes: Vec<(String, Option<String>)>,
    /// Byte span (`name start`, `attribute end`) of each entry of `attributes`.
    pub spans: Vec<(usize, usize)>,
    /// Spans of later duplicate declarations (`comparable name`, span), which
    /// `WP_HTML_Tag_Processor::remove_attribute()` removes together with the first one.
    pub duplicates: Vec<(String, (usize, usize))>,
    /// Byte offset of `<`.
    pub start: usize,
    /// Byte offset just after `>`.
    pub end: usize,
}

const WS: &[u8] = b" \t\x0c\r\n";

fn strspn(b: &[u8], at: usize, set: &[u8]) -> usize {
    b[at.min(b.len())..]
        .iter()
        .take_while(|c| set.contains(c))
        .count()
}
fn strcspn(b: &[u8], at: usize, set: &[u8]) -> usize {
    b[at.min(b.len())..]
        .iter()
        .take_while(|c| !set.contains(c))
        .count()
}

/// Parse attributes starting at `at` (just after the tag name). Returns the attributes,
/// and the offset just after the closing `>`, or `None` for incomplete input.
#[allow(clippy::type_complexity)]
fn parse_attributes(
    html: &str,
    mut at: usize,
    closing: bool,
) -> Option<(
    Vec<(String, Option<String>)>,
    Vec<(usize, usize)>,
    Vec<(String, (usize, usize))>,
    usize,
)> {
    let b = html.as_bytes();
    let len = b.len();
    let mut attrs: Vec<(String, Option<String>)> = Vec::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut duplicates: Vec<(String, (usize, usize))> = Vec::new();
    loop {
        at += strspn(b, at, b" \t\x0c\r\n/");
        if at >= len {
            return None;
        }
        if b[at] == b'>' {
            return Some((attrs, spans, duplicates, at + 1));
        }
        let name_len = if b[at] == b'=' {
            1 + strcspn(b, at + 1, b"=/> \t\x0c\r\n")
        } else {
            strcspn(b, at, b"=/> \t\x0c\r\n")
        };
        if name_len == 0 || at + name_len >= len {
            return None;
        }
        let name = &html[at..at + name_len];
        let name_start = at;
        at += name_len;
        at += strspn(b, at, WS);
        if at >= len {
            return None;
        }
        let has_value = b[at] == b'=';
        let (value_start, value_len, attr_end);
        if has_value {
            at += 1;
            at += strspn(b, at, WS);
            if at >= len {
                return None;
            }
            match b[at] {
                q @ (b'\'' | b'"') => {
                    value_start = at + 1;
                    let end_quote = b[value_start..]
                        .iter()
                        .position(|&c| c == q)
                        .map(|i| value_start + i)
                        .unwrap_or(len);
                    value_len = end_quote - value_start;
                    attr_end = end_quote + 1;
                    at = attr_end;
                }
                _ => {
                    value_start = at;
                    value_len = strcspn(b, at, b"> \t\x0c\r\n");
                    attr_end = value_start + value_len;
                    at = attr_end;
                }
            }
        } else {
            value_start = at;
            value_len = 0;
            attr_end = at;
        }
        let _ = value_len;
        if attr_end >= len {
            return None;
        }
        if closing {
            continue;
        }
        let comparable = name.replace('\0', "\u{FFFD}").to_ascii_lowercase();
        if attrs.iter().any(|(n, _)| *n == comparable) {
            duplicates.push((comparable, (name_start, attr_end)));
            continue;
        }
        let value = if has_value {
            let raw = &html[value_start..value_start + value_len];
            let raw = raw
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\0', "\u{FFFD}");
            Some(decode_attribute(&raw))
        } else {
            None
        };
        attrs.push((comparable, value));
        spans.push((name_start, attr_end));
    }
}

/// Parse the tag starting at `start` (a `<` followed by an ASCII letter or `/letter`).
pub fn parse_tag_at(html: &str, start: usize) -> Option<ScannedTag> {
    let b = html.as_bytes();
    let mut at = start + 1;
    let closing = b.get(at) == Some(&b'/');
    if closing {
        at += 1;
    }
    if !b.get(at).is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let name_len = strcspn(b, at, b" \t\x0c\r\n/>");
    let name = html[at..at + name_len].to_string();
    let (attributes, spans, duplicates, end) = parse_attributes(html, at + name_len, closing)?;
    Some(ScannedTag {
        name,
        closing,
        attributes,
        spans,
        duplicates,
        start,
        end,
    })
}

fn find_ci(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len())
        .find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

/// Scan all tags in `html` (comments, CDATA-like and bogus comments are skipped, and the
/// contents of raw-text elements such as `<script>` are not tokenized).
pub fn scan_tags(html: &str) -> Vec<ScannedTag> {
    let b = html.as_bytes();
    let len = b.len();
    let mut out = Vec::new();
    let mut at = 0;
    while at < len {
        let Some(off) = b[at..].iter().position(|&c| c == b'<') else {
            break;
        };
        let lt = at + off;
        let next = b.get(lt + 1).copied();
        match next {
            Some(b'!') => {
                if b[lt..].starts_with(b"<!--") {
                    // <!--> and <!---> are complete comments
                    let body = lt + 4;
                    if b.get(body) == Some(&b'>') {
                        at = body + 1;
                    } else if b[body..].starts_with(b"->") {
                        at = body + 2;
                    } else {
                        // Closes at the first `-->` or `--!>`.
                        let mut close = None;
                        let mut p = body;
                        while let Some(off) = b[p..].windows(2).position(|w| w == b"--") {
                            let d = p + off;
                            if b.get(d + 2) == Some(&b'>') {
                                close = Some(d + 3);
                                break;
                            }
                            if b.get(d + 2) == Some(&b'!') && b.get(d + 3) == Some(&b'>') {
                                close = Some(d + 4);
                                break;
                            }
                            p = d + 1;
                        }
                        match close {
                            Some(e) => at = e,
                            None => break,
                        }
                    }
                } else {
                    match b[lt..].iter().position(|&c| c == b'>') {
                        Some(p) => at = lt + p + 1,
                        None => break,
                    }
                }
            }
            Some(b'?') => match b[lt..].iter().position(|&c| c == b'>') {
                Some(p) => at = lt + p + 1,
                None => break,
            },
            Some(b'/') if !b.get(lt + 2).is_some_and(|c| c.is_ascii_alphabetic()) => {
                if b.get(lt + 2) == Some(&b'>') {
                    at = lt + 3;
                } else {
                    match b[lt..].iter().position(|&c| c == b'>') {
                        Some(p) => at = lt + p + 1,
                        None => break,
                    }
                }
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'/' => match parse_tag_at(html, lt) {
                Some(tag) => {
                    at = tag.end;
                    let lname = tag.name.to_ascii_lowercase();
                    let rawtext = !tag.closing
                        && matches!(
                            lname.as_str(),
                            "script"
                                | "style"
                                | "textarea"
                                | "title"
                                | "iframe"
                                | "noembed"
                                | "noframes"
                                | "xmp"
                        );
                    out.push(tag);
                    if rawtext {
                        if lname == "script" {
                            match skip_script_data(b, at) {
                                Some(p) => at = p,
                                None => at = len,
                            }
                            continue;
                        }
                        let needle = format!("</{lname}");
                        let mut from = at;
                        loop {
                            match find_ci(b, from, needle.as_bytes()) {
                                Some(p) => {
                                    let after = b.get(p + needle.len()).copied();
                                    if matches!(
                                        after,
                                        Some(b' ' | b'\t' | b'\x0c' | b'\r' | b'\n' | b'/' | b'>')
                                    ) {
                                        at = p;
                                        break;
                                    }
                                    from = p + 1;
                                }
                                None => {
                                    at = len;
                                    break;
                                }
                            }
                        }
                    }
                }
                None => break,
            },
            _ => at = lt + 1,
        }
    }
    out
}

/// `WP_HTML_Tag_Processor::skip_script_data()`: scans SCRIPT contents through the
/// escaped / double-escaped script data states, returning the offset of the `</script`
/// that closes the element.
fn skip_script_data(b: &[u8], mut at: usize) -> Option<usize> {
    #[derive(PartialEq)]
    enum State {
        Unescaped,
        Escaped,
        DoubleEscaped,
    }
    let len = b.len();
    let mut state = State::Unescaped;
    while at < len {
        at += strcspn(b, at, b"-<");
        if at + 8 >= len {
            return None;
        }
        if &b[at..at + 3] == b"-->" {
            at += 3;
            state = State::Unescaped;
            continue;
        }
        let c = b[at];
        at += 1;
        if c != b'<' {
            continue;
        }
        if state == State::Unescaped && &b[at..at + 3] == b"!--" {
            at += 3;
            at += strspn(b, at, b"-");
            if at < len && b[at] == b'>' {
                at += 1;
                continue;
            }
            state = State::Escaped;
            continue;
        }
        let closer_start = at - 1;
        let is_closing = b[at] == b'/';
        if is_closing {
            at += 1;
        }
        if !b[at..at + 6].eq_ignore_ascii_case(b"script") {
            continue;
        }
        at += 6;
        if !matches!(b[at], b'>' | b' ' | b'\n' | b'/' | b'\t' | 0x0c | b'\r') {
            continue;
        }
        if state == State::Escaped && !is_closing {
            state = State::DoubleEscaped;
            continue;
        }
        if state == State::DoubleEscaped && is_closing {
            state = State::Escaped;
            continue;
        }
        if is_closing {
            return Some(closer_start);
        }
        at += 1;
    }
    None
}

/// Parse `<wp {attr}>` like `wp_kses_hair()` does: the attributes of the single tag,
/// or an empty list when the input is incomplete.
pub fn parse_attribute_string(attr: &str) -> Vec<(String, Option<String>)> {
    let html = format!("<wp {attr}>");
    match parse_tag_at(&html, 0) {
        Some(t) => t.attributes,
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attrs() {
        let a = parse_attribute_string(r#"HREF='x&amp;y' title="a" title="b" data-x=1 download"#);
        assert_eq!(
            a,
            vec![
                ("href".to_string(), Some("x&y".to_string())),
                ("title".to_string(), Some("a".to_string())),
                ("data-x".to_string(), Some("1".to_string())),
                ("download".to_string(), None),
            ]
        );
        assert!(parse_attribute_string(r#"title="abc"#).is_empty());
    }
    #[test]
    fn scan() {
        let t = scan_tags("<!-- <a href=x> --><script><a href=y></script><a href=\"z\">z</a>");
        assert_eq!(t.len(), 4);
        assert_eq!(t[2].attributes[0].1.as_deref(), Some("z"));
        // Double-escaped script data and `--!>` comment closers.
        let t =
            scan_tags("<script><!--<script></script><a href=y>--></script><!-- x --!><a href=z>");
        let names: Vec<&str> = t.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["script", "script", "a"]);
        assert_eq!(t[2].attributes[0].1.as_deref(), Some("z"));
    }
}
