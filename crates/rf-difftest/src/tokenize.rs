//! A forgiving HTML/XML tokenizer for structural diffs.
//!
//! It never fails: every byte of the input belongs to exactly one token. Tokens carry a
//! canonical representation used for comparison (`repr`) — tag names lower-cased (HTML),
//! attribute whitespace/quoting normalised, text whitespace collapsed — plus the byte offset
//! in the source so the report can point at a line.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    StartTag,
    EndTag,
    Text,
    Comment,
    Doctype,
    CData,
    /// `<?xml ... ?>` and other processing instructions.
    Pi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    /// Canonical text compared between the two sides.
    pub repr: String,
    /// Byte offset in the source.
    pub offset: usize,
}

/// Tokenize HTML (`xml = false`: case-insensitive tag names, raw-text elements) or XML.
/// Whitespace-only text tokens are dropped.
pub fn tokenize(src: &str, xml: bool) -> Vec<Token> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut text_start = 0;
    let flush_text = |out: &mut Vec<Token>, from: usize, to: usize| {
        if to > from {
            let t = collapse_ws(&src[from..to]);
            if !t.is_empty() {
                out.push(Token {
                    kind: Kind::Text,
                    repr: t,
                    offset: from,
                });
            }
        }
    };
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &src[i..];
        // Comment.
        if rest.starts_with("<!--") {
            flush_text(&mut out, text_start, i);
            let end = rest
                .strip_prefix("<!--")
                .and_then(|r| r.find("-->"))
                .map(|e| i + 4 + e + 3)
                .unwrap_or(b.len());
            out.push(Token {
                kind: Kind::Comment,
                repr: collapse_ws(&src[i..end]),
                offset: i,
            });
            i = end;
            text_start = i;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            flush_text(&mut out, text_start, i);
            let end = rest.find("]]>").map(|e| i + e + 3).unwrap_or(b.len());
            out.push(Token {
                kind: Kind::CData,
                repr: src[i..end].to_string(),
                offset: i,
            });
            i = end;
            text_start = i;
            continue;
        }
        if rest.starts_with("<!") {
            flush_text(&mut out, text_start, i);
            let end = rest.find('>').map(|e| i + e + 1).unwrap_or(b.len());
            out.push(Token {
                kind: Kind::Doctype,
                repr: collapse_ws(&src[i..end]).to_ascii_lowercase(),
                offset: i,
            });
            i = end;
            text_start = i;
            continue;
        }
        if rest.starts_with("<?") {
            flush_text(&mut out, text_start, i);
            let end = rest.find("?>").map(|e| i + e + 2).unwrap_or(b.len());
            out.push(Token {
                kind: Kind::Pi,
                repr: collapse_ws(&src[i..end]),
                offset: i,
            });
            i = end;
            text_start = i;
            continue;
        }
        let is_end = rest.starts_with("</");
        let name_start = if is_end { i + 2 } else { i + 1 };
        if name_start >= b.len()
            || !(b[name_start].is_ascii_alphabetic()
                || (xml && (b[name_start] == b'_' || b[name_start] == b':')))
        {
            // Not a tag: literal '<'.
            i += 1;
            continue;
        }
        flush_text(&mut out, text_start, i);
        let (tok, end) = parse_tag(src, i, name_start, is_end, xml);
        let raw_text_elem = !xml && tok.kind == Kind::StartTag && {
            let n = tag_name(&tok.repr);
            matches!(
                n,
                "script"
                    | "style"
                    | "textarea"
                    | "title"
                    | "xmp"
                    | "iframe"
                    | "noembed"
                    | "noframes"
                    | "plaintext"
            )
        };
        let name = tag_name(&tok.repr).to_string();
        out.push(tok);
        i = end;
        text_start = i;
        if raw_text_elem {
            // Raw text up to the matching end tag (case-insensitive).
            let close = format!("</{name}");
            let lower = src[i..].to_ascii_lowercase();
            let stop = lower.find(&close).map(|e| i + e).unwrap_or(b.len());
            let raw = &src[i..stop];
            if !raw.trim().is_empty() {
                let repr = if name == "script" || name == "style" {
                    raw.trim().to_string()
                } else {
                    collapse_ws(raw)
                };
                out.push(Token {
                    kind: Kind::Text,
                    repr,
                    offset: i,
                });
            }
            i = stop;
            text_start = i;
        }
    }
    flush_text(&mut out, text_start, b.len());
    out
}

fn tag_name(repr: &str) -> &str {
    let s = repr.trim_start_matches("</").trim_start_matches('<');
    let end = s
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(s.len());
    &s[..end]
}

/// Parse a tag starting at `start` (`<`). Returns the token and the offset after `>`.
fn parse_tag(
    src: &str,
    start: usize,
    name_start: usize,
    is_end: bool,
    xml: bool,
) -> (Token, usize) {
    let b = src.as_bytes();
    let mut i = name_start;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    let mut name = src[name_start..i].to_string();
    if !xml {
        name = name.to_ascii_lowercase();
    }
    let mut attrs: Vec<String> = Vec::new();
    let mut self_closing = false;
    loop {
        while i < b.len()
            && (b[i].is_ascii_whitespace() || (b[i] == b'/' && i + 1 < b.len() && b[i + 1] != b'>'))
        {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if b[i] == b'>' {
            i += 1;
            break;
        }
        if b[i] == b'/' {
            self_closing = true;
            i += 1;
            continue;
        }
        // Attribute name.
        let an_start = i;
        while i < b.len()
            && !b[i].is_ascii_whitespace()
            && b[i] != b'>'
            && b[i] != b'='
            && !(b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'>')
        {
            i += 1;
        }
        if i == an_start {
            i += 1;
            continue;
        }
        let mut an = src[an_start..i].to_string();
        if !xml {
            an = an.to_ascii_lowercase();
        }
        let mut j = i;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b'=' {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let val;
            if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                let q = b[j];
                let vs = j + 1;
                let mut k = vs;
                while k < b.len() && b[k] != q {
                    k += 1;
                }
                val = &src[vs..k.min(b.len())];
                i = (k + 1).min(b.len());
            } else {
                let vs = j;
                let mut k = vs;
                while k < b.len() && !b[k].is_ascii_whitespace() && b[k] != b'>' {
                    k += 1;
                }
                val = &src[vs..k];
                i = k;
            }
            attrs.push(format!("{an}=\"{}\"", val.replace('"', "&quot;")));
        } else {
            attrs.push(an);
        }
    }
    let mut repr = String::with_capacity(32);
    repr.push('<');
    if is_end {
        repr.push('/');
    }
    repr.push_str(&name);
    for a in &attrs {
        repr.push(' ');
        repr.push_str(a);
    }
    if self_closing && xml {
        repr.push_str(" /");
    }
    repr.push('>');
    (
        Token {
            kind: if is_end { Kind::EndTag } else { Kind::StartTag },
            repr,
            offset: start,
        },
        i,
    )
}

/// Collapse runs of ASCII whitespace into one space and trim.
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut ws = false;
    for c in s.chars() {
        if c.is_ascii_whitespace() {
            ws = true;
        } else {
            if ws && !out.is_empty() {
                out.push(' ');
            }
            ws = false;
            out.push(c);
        }
    }
    out
}

/// 1-based line number of a byte offset.
pub fn line_of(src: &str, offset: usize) -> usize {
    src.as_bytes()[..offset.min(src.len())]
        .iter()
        .filter(|&&c| c == b'\n')
        .count()
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reprs(s: &str, xml: bool) -> Vec<String> {
        tokenize(s, xml).into_iter().map(|t| t.repr).collect()
    }

    #[test]
    fn basic_html() {
        let v = reprs(
            "<!DOCTYPE html>\n<HTML lang=en><p class='a  b' hidden>Hi  <b>there</b></p><!-- c --></html>",
            false,
        );
        assert_eq!(
            v,
            vec![
                "<!doctype html>",
                "<html lang=\"en\">",
                "<p class=\"a  b\" hidden>",
                "Hi",
                "<b>",
                "there",
                "</b>",
                "</p>",
                "<!-- c -->",
                "</html>"
            ]
        );
    }

    #[test]
    fn raw_text_and_literal_lt() {
        let v = reprs(
            "<script>if (a < b) { x = '</div>'; }</script><p>1 < 2</p>",
            false,
        );
        assert_eq!(v[0], "<script>");
        assert_eq!(v[1], "if (a < b) { x = '</div>'; }");
        assert_eq!(v[2], "</script>");
        assert_eq!(v[4], "1 < 2");
    }

    #[test]
    fn xml_cdata_and_self_closing() {
        let v = reprs(
            "<?xml version=\"1.0\"?><rss><item><title><![CDATA[a <b>]]></title><x:y a='1'/></item></rss>",
            true,
        );
        assert_eq!(v[0], "<?xml version=\"1.0\"?>");
        assert_eq!(v[4], "<![CDATA[a <b>]]>");
        assert_eq!(v[6], "<x:y a=\"1\" />");
    }

    #[test]
    fn self_closing_html_equals_plain() {
        assert_eq!(
            reprs("<br/><img src=x />", false),
            vec!["<br>", "<img src=\"x\">"]
        );
    }

    #[test]
    fn lines() {
        assert_eq!(line_of("a\nb\nc", 4), 3);
    }
}
