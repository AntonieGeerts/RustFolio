//! `wpautop()`, `shortcode_unautop()`, `wp_html_split()`, `wp_replace_in_html_tags()`
//! and `_autop_newline_preservation_helper()`.

use crate::lazy_re;
use crate::preg;
use crate::spaces::Spaces;
use rf_core::Ctx;

/// Find the end of the element starting at `p` (a `<`) per `get_html_split_regex()`.
fn html_split_element_end(b: &[u8], p: usize) -> usize {
    let len = b.len();
    let rest = &b[p + 1..];
    if rest.starts_with(b"!--") {
        // comment: up to the first `-->` after `<!`, else to the end
        let from = p + 2;
        return match b[from..].windows(3).position(|w| w == b"-->") {
            Some(i) => from + i + 3,
            None => len,
        };
    }
    if rest.starts_with(b"![CDATA[") {
        let from = p + 9;
        return match b[from..].windows(3).position(|w| w == b"]]>") {
            Some(i) => from + i + 3,
            None => len,
        };
    }
    match rest.iter().position(|&c| c == b'>') {
        Some(i) => p + 1 + i + 1,
        None => len,
    }
}

/// `wp_html_split( $input )`: separates HTML elements and comments from the text.
/// The result alternates text, element, text, ... and always has an odd length.
pub fn wp_html_split(input: &str) -> Vec<String> {
    let b = input.as_bytes();
    let mut out = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            let end = html_split_element_end(b, i);
            out.push(input[last..i].to_string());
            out.push(input[i..end].to_string());
            i = end;
            last = end;
        } else {
            i += 1;
        }
    }
    out.push(input[last..].to_string());
    out
}

/// `get_html_split_regex()`: the PCRE pattern string (for API parity).
pub fn get_html_split_regex() -> &'static str {
    "/(<(?(?=!--|!\\[CDATA\\[)(?(?=!-)!(?:-(?!->)[^\\-]*+)*+(?:-->)?|!\\[CDATA\\[[^\\]]*+(?:](?!]>)[^\\]]*+)*+(?:]]>)?)|[^>]*>?))/"
}

/// `wp_replace_in_html_tags( $haystack, $replace_pairs )`: replaces characters or
/// phrases within HTML elements only.
pub fn wp_replace_in_html_tags(haystack: &str, replace_pairs: &[(&str, &str)]) -> String {
    let mut textarr = wp_html_split(haystack);
    let mut changed = false;
    if replace_pairs.len() == 1 {
        let (needle, replace) = replace_pairs[0];
        let mut i = 1;
        while i < textarr.len() {
            if textarr[i].contains(needle) {
                textarr[i] = textarr[i].replace(needle, replace);
                changed = true;
            }
            i += 2;
        }
    } else {
        let mut i = 1;
        while i < textarr.len() {
            for (needle, _) in replace_pairs {
                if textarr[i].contains(needle) {
                    textarr[i] = crate::phpfn::strtr(&textarr[i], replace_pairs);
                    changed = true;
                    break;
                }
            }
            i += 2;
        }
    }
    if changed {
        textarr.concat()
    } else {
        haystack.to_string()
    }
}

/// `_autop_newline_preservation_helper( $matches )`.
pub fn _autop_newline_preservation_helper(m: &str) -> String {
    m.replace('\n', "<WPPreserveNewline />")
}

const ALLBLOCKS: &str = "(?:table|thead|tfoot|caption|col|colgroup|tbody|tr|td|th|div|dl|dd|dt|ul|ol|li|pre|form|map|area|blockquote|address|style|p|h[1-6]|hr|fieldset|legend|section|article|aside|hgroup|header|footer|nav|figure|figcaption|details|menu|summary)";

lazy_re!(RE_BR_BR, r"<br\s*/?>\s*<br\s*/?>");
static RE_BLOCK_OPEN: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"(<{ALLBLOCKS}[\s/>])")));
static RE_BLOCK_CLOSE: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"(</{ALLBLOCKS}>)")));
lazy_re!(RE_HR, r"(<hr\s*?/?>)");
lazy_re!(RE_OPTION_BEFORE, r"\s*<option");
lazy_re!(RE_OPTION_AFTER, r"</option>\s*");
lazy_re!(RE_OBJECT_OPEN, r"(<object[^>]*>)\s*");
lazy_re!(RE_OBJECT_CLOSE, r"\s*</object>");
lazy_re!(RE_PARAM_EMBED, r"\s*(</?(?:param|embed)[^>]*>)\s*");
lazy_re!(RE_AV_OPEN, r"([<\[](?:audio|video)[^>\]]*[>\]])\s*");
lazy_re!(RE_AV_CLOSE, r"\s*([<\[]/(?:audio|video)[>\]])");
lazy_re!(RE_SOURCE_TRACK, r"\s*(<(?:source|track)[^>]*>)\s*");
lazy_re!(RE_FIGCAPTION_OPEN, r"\s*(<figcaption[^>]*>)");
lazy_re!(RE_FIGCAPTION_CLOSE, r"</figcaption>\s*");
lazy_re!(RE_MULTI_NL, r"\n\n+");
lazy_re!(RE_PARA_SPLIT, r"\n\s*\n");
lazy_re!(RE_EMPTY_P, r"<p>\s*</p>");
lazy_re!(RE_P_UNCLOSED, r"<p>([^<]+)</(div|address|form)>");
static RE_P_WRAPPED_BLOCK: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"<p>\s*(</?{ALLBLOCKS}[^>]*>)\s*</p>")));
lazy_re!(RE_P_LI, r"<p>(<li.+?)</p>");
lazy_re!(
    RE_P_BLOCKQUOTE,
    r#"(?i)<p><blockquote((?:[^>"']|"[^"]*"|'[^']*')*)>"#
);
static RE_P_BEFORE_BLOCK: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"<p>\s*(</?{ALLBLOCKS}[^>]*>)")));
static RE_BLOCK_BEFORE_P_CLOSE: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"(</?{ALLBLOCKS}[^>]*>)\s*</p>")));
static RE_BLOCK_BR: once_cell::sync::Lazy<regex::bytes::Regex> =
    once_cell::sync::Lazy::new(|| preg::re(&format!(r"(</?{ALLBLOCKS}[^>]*>)\s*<br />")));
lazy_re!(
    RE_BR_BEFORE_BLOCK,
    r"<br />(\s*</?(?:p|li|div|dl|dd|dt|th|pre|td|ul|ol)[^>]*>)"
);

/// `preg_replace_callback( '/<(script|style|svg|math).*?<\/\\1>/s', '_autop_newline_preservation_helper', $text )`.
fn preserve_newlines_in_raw_elements(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            let mut matched = None;
            for name in ["script", "style", "svg", "math"] {
                if b[i + 1..].starts_with(name.as_bytes()) {
                    let close = format!("</{name}>");
                    if let Some(off) = text[i + 1 + name.len()..].find(&close) {
                        matched = Some(i + 1 + name.len() + off + close.len());
                    }
                    break;
                }
            }
            if let Some(end) = matched {
                out.push_str(&text[last..i]);
                out.push_str(&_autop_newline_preservation_helper(&text[i..end]));
                i = end;
                last = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

/// `preg_replace( '|(?<!<br />)\s*\n|', "<br />\n", $text )`.
fn newlines_to_br(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 64);
    let mut last = 0;
    let mut p = 0;
    while p < b.len() {
        if crate::phpfn::is_pcre_space(b[p]) && !(p >= 6 && &b[p - 6..p] == b"<br />") {
            // \s* greedy then backtrack to the last \n of the whitespace run
            let mut q = p;
            let mut last_nl = None;
            while q < b.len() && crate::phpfn::is_pcre_space(b[q]) {
                if b[q] == b'\n' {
                    last_nl = Some(q);
                }
                q += 1;
            }
            if let Some(nl) = last_nl {
                out.push_str(&text[last..p]);
                out.push_str("<br />\n");
                p = nl + 1;
                last = p;
                continue;
            }
            // no newline in this whitespace run: no match can start inside it
            p = q;
            continue;
        }
        p += 1;
    }
    out.push_str(&text[last..]);
    out
}

/// `wpautop( $text, $br )`: replaces double line breaks with paragraph elements.
pub fn wpautop(text: &str, br: bool) -> String {
    if crate::phpfn::trim(text).is_empty() {
        return String::new();
    }
    let mut text = format!("{text}\n");
    let mut pre_tags: Vec<(String, String)> = Vec::new();

    if text.contains("<pre") {
        let mut parts: Vec<&str> = text.split("</pre>").collect();
        let last_part = parts.pop().unwrap_or("").to_string();
        let mut t = String::new();
        let mut i = 0;
        for part in parts {
            match part.find("<pre") {
                None => t.push_str(part),
                Some(start) => {
                    let name = format!("<pre wp-pre-tag-{i}></pre>");
                    pre_tags.push((name.clone(), format!("{}</pre>", &part[start..])));
                    t.push_str(&part[..start]);
                    t.push_str(&name);
                    i += 1;
                }
            }
        }
        t.push_str(&last_part);
        text = t;
    }

    text = preg::replace(&RE_BR_BR, &text, "\n\n");
    text = preg::replace(&RE_BLOCK_OPEN, &text, "\n\n$1");
    text = preg::replace(&RE_BLOCK_CLOSE, &text, "$1\n\n");
    text = preg::replace(&RE_HR, &text, "$1\n\n");
    text = text.replace("\r\n", "\n").replace('\r', "\n");
    text = wp_replace_in_html_tags(&text, &[("\n", " <!-- wpnl --> ")]);

    if text.contains("<option") {
        text = preg::replace(&RE_OPTION_BEFORE, &text, "<option");
        text = preg::replace(&RE_OPTION_AFTER, &text, "</option>");
    }
    if text.contains("</object>") {
        text = preg::replace(&RE_OBJECT_OPEN, &text, "$1");
        text = preg::replace(&RE_OBJECT_CLOSE, &text, "</object>");
        text = preg::replace(&RE_PARAM_EMBED, &text, "$1");
    }
    if text.contains("<source") || text.contains("<track") {
        text = preg::replace(&RE_AV_OPEN, &text, "$1");
        text = preg::replace(&RE_AV_CLOSE, &text, "$1");
        text = preg::replace(&RE_SOURCE_TRACK, &text, "$1");
    }
    if text.contains("<figcaption") {
        text = preg::replace(&RE_FIGCAPTION_OPEN, &text, "$1");
        text = preg::replace(&RE_FIGCAPTION_CLOSE, &text, "</figcaption>");
    }

    text = preg::replace(&RE_MULTI_NL, &text, "\n\n");
    let paragraphs = preg::split(&RE_PARA_SPLIT, &text, -1, false, true);
    let mut t = String::with_capacity(text.len() + paragraphs.len() * 8);
    for p in paragraphs {
        t.push_str("<p>");
        t.push_str(crate::phpfn::trim_chars(&p, b"\n"));
        t.push_str("</p>\n");
    }
    text = t;

    text = preg::replace(&RE_EMPTY_P, &text, "");
    text = preg::replace(&RE_P_UNCLOSED, &text, "<p>$1</p></$2>");
    text = preg::replace(&RE_P_WRAPPED_BLOCK, &text, "$1");
    text = preg::replace(&RE_P_LI, &text, "$1");
    text = preg::replace(&RE_P_BLOCKQUOTE, &text, "<blockquote$1><p>");
    text = text.replace("</blockquote></p>", "</p></blockquote>");
    text = preg::replace(&RE_P_BEFORE_BLOCK, &text, "$1");
    text = preg::replace(&RE_BLOCK_BEFORE_P_CLOSE, &text, "$1");

    if br {
        text = preserve_newlines_in_raw_elements(&text);
        text = text.replace("<br>", "<br />").replace("<br/>", "<br />");
        text = newlines_to_br(&text);
        text = text.replace("<WPPreserveNewline />", "\n");
    }

    text = preg::replace(&RE_BLOCK_BR, &text, "$1");
    text = preg::replace(&RE_BR_BEFORE_BLOCK, &text, "$1");
    // "|\n</p>$|" → '</p>' (`$` also matches before a final newline)
    if text.ends_with("\n</p>") {
        let n = text.len();
        text.replace_range(n - 5..n, "</p>");
    } else if text.ends_with("\n</p>\n") {
        let n = text.len();
        text.replace_range(n - 6..n - 1, "</p>");
    }

    if !pre_tags.is_empty() {
        for (k, v) in &pre_tags {
            text = text.replace(k, v);
        }
    }
    if text.contains("<!-- wpnl -->") {
        text = text
            .replace(" <!-- wpnl --> ", "\n")
            .replace("<!-- wpnl -->", "\n");
    }
    text
}

/// `shortcode_unautop( $text )`: removes the paragraphs `wpautop()` wrapped around
/// standalone shortcodes.
pub fn shortcode_unautop(ctx: &Ctx, text: &str) -> String {
    let tags = crate::shortcodes::shortcode_tag_names(ctx);
    shortcode_unautop_with_spaces(text, &tags, &Spaces::new(ctx))
}

/// `shortcode_unautop()` for an explicit list of shortcode names (default
/// `wp_spaces_regexp()`).
pub fn shortcode_unautop_with(text: &str, tags: &[String]) -> String {
    shortcode_unautop_with_spaces(text, tags, &Spaces::DEFAULT)
}

/// `shortcode_unautop()` for an explicit list of shortcode names and `$spaces` pattern.
pub fn shortcode_unautop_with_spaces(text: &str, tags: &[String], spaces: &Spaces) -> String {
    if tags.is_empty() {
        return text.to_string();
    }
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    'scan: while i < b.len() {
        if !b[i..].starts_with(b"<p>") {
            i += 1;
            continue;
        }
        let sc_start = spaces.skip(b, i + 3);
        if b.get(sc_start) == Some(&b'[') {
            for tag in tags {
                let t = tag.as_bytes();
                let name_at = sc_start + 1;
                if !b[name_at.min(b.len())..].starts_with(t) {
                    continue;
                }
                let k = name_at + t.len();
                if b.get(k)
                    .is_some_and(|&c| crate::phpfn::is_word(c) || c == b'-')
                {
                    continue;
                }
                let Some(r) = b[k..].iter().position(|&c| c == b']').map(|x| k + x) else {
                    continue;
                };
                let self_closing = r > k && b[r - 1] == b'/';
                let mut candidates = Vec::new();
                if !self_closing {
                    let closing = format!("[/{tag}]");
                    if let Some(off) = text[r + 1..].find(&closing) {
                        candidates.push(r + 1 + off + closing.len());
                    }
                }
                candidates.push(r + 1);
                for sc_end in candidates {
                    let after = spaces.skip(b, sc_end);
                    if b[after..].starts_with(b"</p>") {
                        out.push_str(&text[last..i]);
                        out.push_str(&text[sc_start..sc_end]);
                        i = after + 4;
                        last = i;
                        continue 'scan;
                    }
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_split() {
        assert_eq!(
            wp_html_split("a<b>c<!-- x > y -->d<![CDATA[ > ]]>e<f"),
            vec![
                "a",
                "<b>",
                "c",
                "<!-- x > y -->",
                "d",
                "<![CDATA[ > ]]>",
                "e",
                "<f",
                ""
            ]
        );
        assert_eq!(wp_html_split("plain"), vec!["plain"]);
    }

    #[test]
    fn autop_basic() {
        assert_eq!(wpautop("a\n\nb", true), "<p>a</p>\n<p>b</p>\n");
        assert_eq!(wpautop("a\nb", true), "<p>a<br />\nb</p>\n");
        assert_eq!(wpautop("", true), "");
    }

    #[test]
    fn unautop() {
        let tags = vec!["gallery".to_string(), "caption".to_string()];
        assert_eq!(
            shortcode_unautop_with("<p>[gallery ids=\"1\"]</p>\n", &tags),
            "[gallery ids=\"1\"]\n"
        );
        assert_eq!(
            shortcode_unautop_with("<p>&nbsp;[caption]x[/caption] </p>", &tags),
            "[caption]x[/caption]"
        );
        assert_eq!(
            shortcode_unautop_with("<p>[gallery] text</p>", &tags),
            "<p>[gallery] text</p>"
        );
    }
}
