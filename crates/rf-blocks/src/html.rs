//! Minimal HTML tag scanner used as the fallback for `WP_Block::replace_html()` when the
//! real HTML API (rf-html, via [`crate::BlockHookPoints::bindings_replace_html`]) is not
//! installed. It understands comments, `<!...>`/`<?...>` constructs, quoted/unquoted
//! attributes and raw-text elements, which is enough for the block bindings use cases
//! (paragraph/heading/button/image markup).

use rf_core::Ctx;
use rf_core::Value;

/// An attribute span inside a tag.
#[derive(Debug, Clone)]
pub(crate) struct AttrSpan {
    /// Lower-cased attribute name.
    pub name: String,
    /// Byte offset of the attribute start (name).
    pub start: usize,
    /// Byte offset just after the attribute (end of value).
    pub end: usize,
}

/// A tag token.
#[derive(Debug, Clone)]
pub(crate) struct TagToken {
    /// Byte offset of `<`.
    pub start: usize,
    /// Byte offset just after `>`.
    pub end: usize,
    /// Upper-cased tag name.
    pub name: String,
    /// Byte offset just after the tag name.
    pub name_end: usize,
    /// Whether this is `</tag>`.
    pub is_closer: bool,
    /// Attributes (openers only).
    pub attrs: Vec<AttrSpan>,
}

const VOID_ELEMENTS: &[&str] = &[
    "AREA", "BASE", "BASEFONT", "BGSOUND", "BR", "COL", "EMBED", "FRAME", "HR", "IMG", "INPUT", "KEYGEN", "LINK", "META", "PARAM", "SOURCE", "TRACK", "WBR",
];
const RAW_TEXT: &[&str] = &["SCRIPT", "STYLE", "TEXTAREA", "TITLE", "XMP", "IFRAME", "NOEMBED", "NOFRAMES"];

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// Scans all tag tokens of `html`.
pub(crate) fn scan_tags(html: &str) -> Vec<TagToken> {
    let b = html.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let Some(off) = html[i..].find('<') else { break };
        let at = i + off;
        if at + 1 >= n {
            break;
        }
        let next = b[at + 1];
        if html[at..].starts_with("<!--") {
            i = match html[at + 4..].find("-->") {
                Some(e) => at + 4 + e + 3,
                None => n,
            };
            continue;
        }
        if next == b'!' || next == b'?' {
            i = match html[at..].find('>') {
                Some(e) => at + e + 1,
                None => n,
            };
            continue;
        }
        let is_closer = next == b'/';
        let name_start = if is_closer { at + 2 } else { at + 1 };
        if name_start >= n || !b[name_start].is_ascii_alphabetic() {
            i = at + 1;
            continue;
        }
        let mut p = name_start;
        while p < n && !is_ws(b[p]) && b[p] != b'/' && b[p] != b'>' {
            p += 1;
        }
        let name = html[name_start..p].to_ascii_uppercase();
        let name_end = p;
        let mut attrs = Vec::new();
        // Attributes.
        loop {
            while p < n && (is_ws(b[p]) || b[p] == b'/') {
                p += 1;
            }
            if p >= n {
                break;
            }
            if b[p] == b'>' {
                p += 1;
                break;
            }
            let a_start = p;
            // The first character of a name may be '='.
            p += 1;
            while p < n && !is_ws(b[p]) && b[p] != b'/' && b[p] != b'>' && b[p] != b'=' {
                p += 1;
            }
            let a_name = html[a_start..p].to_ascii_lowercase();
            let mut q = p;
            while q < n && is_ws(b[q]) {
                q += 1;
            }
            if q < n && b[q] == b'=' {
                q += 1;
                while q < n && is_ws(b[q]) {
                    q += 1;
                }
                if q < n && (b[q] == b'"' || b[q] == b'\'') {
                    let quote = b[q];
                    q += 1;
                    while q < n && b[q] != quote {
                        q += 1;
                    }
                    q = (q + 1).min(n);
                } else {
                    while q < n && !is_ws(b[q]) && b[q] != b'>' {
                        q += 1;
                    }
                }
                p = q;
            }
            if !is_closer && !attrs.iter().any(|a: &AttrSpan| a.name == a_name) {
                attrs.push(AttrSpan { name: a_name, start: a_start, end: p });
            }
        }
        let end = p.min(n);
        out.push(TagToken { start: at, end, name: name.clone(), name_end, is_closer, attrs });
        i = end;
        if !is_closer && RAW_TEXT.contains(&name.as_str()) {
            let closer = format!("</{}", name.to_ascii_lowercase());
            let lower = html[i..].to_ascii_lowercase();
            i = match lower.find(&closer) {
                Some(e) => i + e,
                None => n,
            };
        }
    }
    out
}

/// Fallback `WP_Block::replace_html()` for `html`/`rich-text` sources: replaces the inner
/// HTML of the first tag matching one of the comma-separated `selector` tag names.
pub(crate) fn replace_rich_text(ctx: &Ctx, content: &str, selector: &str, source_value: &Value, inner_block_offsets: &[usize]) -> String {
    let tags = scan_tags(content);
    let openers: Vec<usize> = (0..tags.len()).filter(|&i| !tags[i].is_closer).collect();
    let Some(&first) = openers.first() else { return content.to_string() };
    for sel in selector.split(',') {
        let target = if tags[first].name.eq_ignore_ascii_case(sel) {
            Some(first)
        } else {
            openers.iter().copied().find(|&i| tags[i].name.eq_ignore_ascii_case(sel))
        };
        let Some(t) = target else { continue };
        let tag = &tags[t];
        if VOID_ELEMENTS.contains(&tag.name.as_str()) {
            return content.to_string();
        }
        let start = tag.end;
        let mut depth = 1usize;
        let mut end: Option<usize> = None;
        for other in &tags[t + 1..] {
            if other.name != tag.name {
                continue;
            }
            if other.is_closer {
                depth -= 1;
                if depth == 0 {
                    end = Some(other.start);
                    break;
                }
            } else {
                depth += 1;
            }
        }
        let Some(mut end) = end else { return content.to_string() };
        for &off in inner_block_offsets {
            if off >= start && off < end {
                end = off;
                break;
            }
        }
        let rich = crate::hookpoints::kses_post(ctx, &rf_core::php::to_php_string(source_value));
        let mut out = String::with_capacity(content.len() + rich.len());
        out.push_str(&content[..start]);
        out.push_str(&rich);
        out.push_str(&content[end..]);
        return out;
    }
    content.to_string()
}

/// URI attributes (`wp_kses_uri_attributes()`), escaped with `esc_url()` by the Tag
/// Processor's `set_attribute()`.
const URI_ATTRIBUTES: &[&str] = &[
    "action", "archive", "background", "cite", "classid", "codebase", "data", "formaction", "href", "icon", "longdesc", "manifest", "poster", "profile", "src", "usemap", "xmlns",
];

/// The escaping of `WP_HTML_Tag_Processor::set_attribute()` for non-URI attributes:
/// `strtr( $value, < > & " ' )` (no entity preservation, `'` becomes `&apos;`).
fn tag_processor_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Fallback `WP_Block::replace_html()` for `attribute` sources: sets `attribute` on the
/// first tag named `selector` (`WP_HTML_Tag_Processor::set_attribute()` semantics).
pub(crate) fn set_attribute_on_first(ctx: &Ctx, content: &str, selector: &str, attribute: &str, value: &Value) -> String {
    let tags = scan_tags(content);
    let Some(tag) = tags.iter().find(|t| !t.is_closer && t.name.eq_ignore_ascii_case(selector)) else {
        return content.to_string();
    };
    let lname = attribute.to_ascii_lowercase();
    let existing = tag.attrs.iter().find(|a| a.name == lname);
    let replacement: Option<String> = match value {
        Value::Bool(false) | Value::Null => None,
        Value::Bool(true) => Some(attribute.to_string()),
        v => {
            let raw = rf_core::php::to_php_string(v);
            let escaped = if URI_ATTRIBUTES.contains(&lname.as_str()) {
                crate::hookpoints::esc_url(ctx, &raw)
            } else {
                tag_processor_escape(&raw)
            };
            // If the escaping functions wiped out the update, reject it.
            if escaped.is_empty() && !raw.is_empty() {
                return content.to_string();
            }
            Some(format!("{attribute}=\"{escaped}\""))
        }
    };
    let mut out = String::with_capacity(content.len() + 32);
    match (existing, replacement) {
        (Some(a), Some(r)) => {
            out.push_str(&content[..a.start]);
            out.push_str(&r);
            out.push_str(&content[a.end..]);
        }
        (Some(a), None) => {
            // Remove the attribute together with its leading whitespace.
            let mut s = a.start;
            while s > 0 && is_ws(content.as_bytes()[s - 1]) {
                s -= 1;
            }
            out.push_str(&content[..s]);
            out.push_str(&content[a.end..]);
        }
        (None, Some(r)) => {
            out.push_str(&content[..tag.name_end]);
            out.push(' ');
            out.push_str(&r);
            out.push_str(&content[tag.name_end..]);
        }
        (None, None) => return content.to_string(),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scanner_and_replacements() {
        let app = rf_core::testing::offline_app();
        let ctx = Ctx::cli(app);
        let html = "<p class=\"a\">Old <strong>text</strong></p><!-- <p> --><img src=x alt='y'>";
        let tags = scan_tags(html);
        assert_eq!(tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["P", "STRONG", "STRONG", "P", "IMG"]);
        assert_eq!(replace_rich_text(&ctx, html, "p", &json!("New"), &[]), "<p class=\"a\">New</p><!-- <p> --><img src=x alt='y'>");
        assert_eq!(set_attribute_on_first(&ctx, html, "img", "alt", &json!("a\"b")), "<p class=\"a\">Old <strong>text</strong></p><!-- <p> --><img src=x alt=\"a&quot;b\">");
        assert_eq!(set_attribute_on_first(&ctx, "<a>x</a>", "a", "title", &json!("t")), "<a title=\"t\">x</a>");
        // Captured from wp-php (`WP_HTML_Tag_Processor::set_attribute()`).
        assert_eq!(set_attribute_on_first(&ctx, "<img src=\"a\" TITLE=\"o\"/>", "img", "title", &json!("T'i &amp; <x>")), "<img src=\"a\" title=\"T&apos;i &amp;amp; &lt;x&gt;\"/>");
        assert_eq!(replace_rich_text(&ctx, "<div><p>a</p></div>", "h1,p", &json!("b"), &[]), "<div><p>b</p></div>");
    }
}
