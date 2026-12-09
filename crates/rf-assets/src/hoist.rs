//! `wp_hoist_late_printed_styles()` (script-loader.php, WordPress 6.9+): for classic themes
//! that load block styles on demand, the styles printed late (at `wp_footer`) are captured
//! and moved into the `HEAD` of the template enhancement output buffer.
//!
//! PHP drives the buffer rewrite with an anonymous `WP_HTML_Tag_Processor` subclass. This
//! crate cannot depend on rf-html, so [`TagScanner`] implements the subset of tag-processor
//! semantics the rewrite needs: visiting tags and tag closers in document order while
//! skipping comments, bogus comments/doctypes and the contents of the special "atomic"
//! elements (`SCRIPT`, `STYLE`, `TEXTAREA`, `TITLE`, `IFRAME`, `NOEMBED`, `NOFRAMES`,
//! `XMP`), whose token spans the whole element as in the HTML API.

use crate::env;
use crate::esc;
use crate::styles::{self, with_styles};
use rf_core::hooks;
use rf_core::{Ctx, Value, json};

/// A tag token found by [`TagScanner`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScannedTag {
    /// Upper-case tag name (`STYLE`, `HEAD` …).
    pub name: String,
    pub is_closer: bool,
    /// Byte offset of the token start (`<`).
    pub start: usize,
    /// Byte length of the token; for atomic elements it includes the text and the closer.
    pub length: usize,
    /// Attributes (lower-case names, first occurrence wins) — `None` value = boolean attribute.
    pub attributes: Vec<(String, Option<String>)>,
    /// Modifiable text span (`start`, `length`) of atomic elements.
    pub text: Option<(usize, usize)>,
}

impl ScannedTag {
    /// `get_attribute( $name )` (values are returned raw; ids never contain references
    /// in the markup produced by WordPress, so no decoding is performed).
    pub fn get_attribute(&self, name: &str) -> Option<Option<&str>> {
        let name = name.to_ascii_lowercase();
        self.attributes
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_deref())
    }
}

/// A minimal forward-only tag scanner over an HTML document.
pub struct TagScanner<'a> {
    html: &'a str,
    pos: usize,
}

const ATOMIC: &[&str] = &[
    "SCRIPT", "STYLE", "TEXTAREA", "TITLE", "IFRAME", "NOEMBED", "NOFRAMES", "XMP",
];

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

impl<'a> TagScanner<'a> {
    pub fn new(html: &'a str) -> Self {
        TagScanner { html, pos: 0 }
    }

    /// `next_tag( array( 'tag_closers' => 'visit' ) )`. Returns `None` at the end of the
    /// document or on incomplete input.
    pub fn next_tag(&mut self) -> Option<ScannedTag> {
        let bytes = self.html.as_bytes();
        loop {
            let lt = self.pos + self.html.get(self.pos..)?.find('<')?;
            let rest = &bytes[lt..];
            // Comments.
            if rest.starts_with(b"<!--") {
                // `<!-->` and `<!--->` are complete (empty) comments.
                if rest.starts_with(b"<!-->") {
                    self.pos = lt + 5;
                    continue;
                }
                if rest.starts_with(b"<!--->") {
                    self.pos = lt + 6;
                    continue;
                }
                let close = self.html[lt + 4..].find("-->")?;
                self.pos = lt + 4 + close + 3;
                continue;
            }
            // Doctype, CDATA lookalikes, processing instructions, bogus comments.
            if rest.starts_with(b"<!") || rest.starts_with(b"<?") {
                let close = self.html[lt + 2..].find('>')?;
                self.pos = lt + 2 + close + 1;
                continue;
            }
            let is_closer = rest.get(1) == Some(&b'/');
            let name_at = lt + if is_closer { 2 } else { 1 };
            if !bytes.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
                // `</>` is skipped entirely; `</` + non-alpha is a bogus comment.
                if is_closer {
                    if bytes.get(name_at) == Some(&b'>') {
                        self.pos = name_at + 1;
                    } else {
                        let close = self.html[name_at..].find('>')?;
                        self.pos = name_at + close + 1;
                    }
                } else {
                    self.pos = lt + 1;
                }
                continue;
            }
            let mut i = name_at;
            while i < bytes.len() && !is_ws(bytes[i]) && bytes[i] != b'/' && bytes[i] != b'>' {
                i += 1;
            }
            let name = self.html[name_at..i].to_ascii_uppercase();
            // Attributes.
            let mut attributes: Vec<(String, Option<String>)> = Vec::new();
            loop {
                while i < bytes.len() && (is_ws(bytes[i]) || bytes[i] == b'/') {
                    i += 1;
                }
                if i >= bytes.len() {
                    return None;
                }
                if bytes[i] == b'>' {
                    i += 1;
                    break;
                }
                let an_start = i;
                // The first character of an attribute name may be `=`.
                i += 1;
                while i < bytes.len() && !is_ws(bytes[i]) && !matches!(bytes[i], b'/' | b'>' | b'=')
                {
                    i += 1;
                }
                let an = self.html[an_start..i].to_ascii_lowercase();
                while i < bytes.len() && is_ws(bytes[i]) {
                    i += 1;
                }
                let mut value = None;
                if bytes.get(i) == Some(&b'=') {
                    i += 1;
                    while i < bytes.len() && is_ws(bytes[i]) {
                        i += 1;
                    }
                    match bytes.get(i) {
                        Some(q @ (b'"' | b'\'')) => {
                            let q = *q as char;
                            let end = self.html[i + 1..].find(q)?;
                            value = Some(self.html[i + 1..i + 1 + end].to_string());
                            i = i + 1 + end + 1;
                        }
                        Some(_) => {
                            let s = i;
                            while i < bytes.len() && !is_ws(bytes[i]) && bytes[i] != b'>' {
                                i += 1;
                            }
                            value = Some(self.html[s..i].to_string());
                        }
                        None => return None,
                    }
                }
                if !attributes.iter().any(|(n, _)| *n == an) {
                    attributes.push((an, value));
                }
            }
            let mut tag = ScannedTag {
                name,
                is_closer,
                start: lt,
                length: i - lt,
                attributes,
                text: None,
            };
            if !is_closer && ATOMIC.contains(&tag.name.as_str()) {
                // Find the matching closer: `</name` followed by whitespace, `/` or `>`.
                let lower = self.html[i..].to_ascii_lowercase();
                let needle = format!("</{}", tag.name.to_ascii_lowercase());
                let mut from = 0;
                let closer_at = loop {
                    let at = from + lower[from..].find(&needle)?;
                    let after = i + at + needle.len();
                    match bytes.get(after) {
                        Some(b) if is_ws(*b) || *b == b'/' || *b == b'>' => break at,
                        None => return None,
                        _ => from = at + needle.len(),
                    }
                };
                let closer_start = i + closer_at;
                let gt = self.html[closer_start..].find('>')?;
                let end = closer_start + gt + 1;
                tag.text = Some((i, closer_start - i));
                tag.length = end - lt;
                i = end;
            }
            self.pos = i;
            return Some(tag);
        }
    }
}

/// A pending lexical update (`WP_HTML_Text_Replacement`).
#[derive(Debug, Clone)]
struct Replacement {
    start: usize,
    length: usize,
    text: String,
}

fn apply_replacements(html: &str, mut updates: Vec<Replacement>) -> String {
    // `WP_HTML_Tag_Processor::sort_start_ascending()`.
    updates.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.text.cmp(&b.text))
            .then_with(|| a.length.cmp(&b.length))
    });
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    for u in updates {
        if u.start < at {
            continue;
        }
        out.push_str(&html[at..u.start]);
        out.push_str(&u.text);
        at = u.start + u.length;
    }
    out.push_str(&html[at..]);
    out
}

/// `set_modifiable_text()` for `STYLE`: `</style` cannot appear in the text.
fn escape_style_text(css: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)</(style)").unwrap());
    RE.replace_all(css, r"\3c\2f$1").into_owned()
}

/// PHP `uniqid( $prefix )`.
pub fn uniqid(prefix: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{prefix}{:08x}{:05x}", now.as_secs(), now.subsec_micros())
}

/// The styles captured at `wp_print_footer_scripts` (or `wp_footer`).
#[derive(Debug, Default, Clone)]
pub struct HoistedStyles {
    pub core_block_styles: String,
    pub other_block_styles: String,
    pub global_styles: String,
    pub late_styles: String,
}

fn capture_items(ctx: &Ctx, handles: Vec<String>) -> String {
    crate::output::capture(ctx, || {
        with_styles(ctx, (), |s| {
            s.do_items(ctx, Some(handles), None);
        });
    })
}

/// The `$capture_late_styles` closure of `wp_hoist_late_printed_styles()`.
pub fn capture_late_styles(ctx: &Ctx) {
    let mut core_handles: Vec<String> = Vec::new();
    let mut other_handles: Vec<String> = Vec::new();
    let blocks = env::block_types(ctx);
    for b in blocks {
        let target = if b.name.starts_with("core/") {
            &mut core_handles
        } else {
            &mut other_handles
        };
        target.extend(b.style_handles.iter().cloned());
    }
    let queue = with_styles(ctx, Vec::new(), |s| s.deps.queue.clone());
    let intersect = |all: &[String]| -> Vec<String> {
        all.iter().filter(|h| queue.contains(h)).cloned().collect()
    };
    let mut captured = HoistedStyles::default();
    let enqueued_core = intersect(&core_handles);
    if !enqueued_core.is_empty() {
        captured.core_block_styles = capture_items(ctx, enqueued_core);
    }
    let enqueued_other = intersect(&other_handles);
    if !enqueued_other.is_empty() {
        captured.other_block_styles = capture_items(ctx, enqueued_other);
    }
    if styles::wp_style_is(ctx, "global-styles", "enqueued") {
        captured.global_styles = capture_items(ctx, vec!["global-styles".into()]);
    }
    captured.late_styles = crate::output::capture(ctx, || {
        with_styles(ctx, (), |s| {
            s.do_footer_items(ctx);
        });
    });
    *ctx.st::<HoistedStyles>().borrow_mut() = captured;
}

/// `wp_hoist_late_printed_styles()`.
pub fn wp_hoist_late_printed_styles(ctx: &Ctx) {
    if env::is_embed(ctx) {
        return;
    }
    let placeholder = format!("/*{}*/", uniqid("wp_block_styles_on_demand_placeholder:"));
    let registered = styles::wp_style_is(ctx, "wp-block-library", "registered");
    if registered {
        let has_after = with_styles(ctx, false, |s| {
            s.deps.get_data("wp-block-library", "after").is_some()
        });
        if !has_after {
            styles::wp_add_inline_style(ctx, "wp-block-library", &placeholder);
        } else {
            with_styles(ctx, (), |s| {
                if let Some(d) = s.deps.get_mut("wp-block-library")
                    && let Some(Value::Array(after)) = d.extra.get_mut("after")
                {
                    after.insert(0, json!(placeholder));
                }
            });
        }
    }

    let (footer_scripts_priority, footer_hooked) = {
        let h = ctx.hooks.borrow();
        (
            h.has_filter("wp_print_footer_scripts", Some("_wp_footer_scripts")),
            h.has_filter("wp_footer", Some("wp_print_footer_scripts"))
                .is_some(),
        )
    };
    match footer_scripts_priority {
        Some(priority) if footer_hooked => {
            hooks::remove_filter(
                ctx,
                "wp_print_footer_scripts",
                "_wp_footer_scripts",
                Some(priority),
            );
            hooks::add_action(
                ctx,
                "wp_print_footer_scripts",
                "wp_hoist_late_printed_styles:footer_scripts",
                priority,
                |ctx, _| {
                    capture_late_styles(ctx);
                    crate::loader::print_footer_scripts(ctx);
                },
            );
        }
        _ => {
            hooks::add_action(
                ctx,
                "wp_footer",
                "wp_hoist_late_printed_styles:capture_late_styles",
                20,
                |ctx, _| capture_late_styles(ctx),
            );
        }
    }

    hooks::add_filter(
        ctx,
        "wp_template_enhancement_output_buffer",
        "wp_hoist_late_printed_styles",
        10,
        move |ctx, buffer, _| {
            let buffer = rf_core::php::to_php_string(&buffer);
            json!(hoist_into_buffer(ctx, &buffer, &placeholder))
        },
    );
}

/// The `wp_template_enhancement_output_buffer` filter of `wp_hoist_late_printed_styles()`.
pub fn hoist_into_buffer(ctx: &Ctx, buffer: &str, placeholder: &str) -> String {
    let captured = ctx.st::<HoistedStyles>().borrow().clone();
    let mut printed_core = captured.core_block_styles;
    let mut printed_other = captured.other_block_styles;
    let mut printed_global = captured.global_styles;
    let printed_late = captured.late_styles;

    let mut global_placeholder: Option<ScannedTag> = None;
    let mut block_placeholder: Option<ScannedTag> = None;
    let mut block_library: Option<ScannedTag> = None;
    let mut head_end: Option<ScannedTag> = None;
    let mut scanner = TagScanner::new(buffer);
    while let Some(tag) = scanner.next_tag() {
        let id = if tag.name == "STYLE" && !tag.is_closer {
            tag.get_attribute("id").flatten().map(str::to_string)
        } else {
            None
        };
        match id.as_deref() {
            Some("wp-global-styles-placeholder-inline-css") => global_placeholder = Some(tag),
            Some("wp-block-styles-placeholder-inline-css") => block_placeholder = Some(tag),
            Some("wp-block-library-inline-css") => block_library = Some(tag),
            _ if tag.name == "HEAD" && tag.is_closer => {
                head_end = Some(tag);
                break;
            }
            _ => {}
        }
    }

    let mut updates: Vec<Replacement> = Vec::new();
    if let Some(t) = &global_placeholder {
        updates.push(Replacement {
            start: t.start,
            length: t.length,
            text: std::mem::take(&mut printed_global),
        });
    }

    if let Some(t) = &block_library {
        let (text_at, text_len) = t.text.unwrap_or((t.start + t.length, 0));
        let mut css_text = buffer[text_at..text_at + text_len].to_string();
        let mut extra_inline_styles = String::new();
        if let Some((before, after)) = css_text.clone().split_once(placeholder) {
            css_text = before.to_string();
            if !css_text.trim().is_empty() {
                let inlined_src = with_styles(ctx, None, |s| {
                    s.deps
                        .get_data("wp-block-library", "inlined_src")
                        .filter(|v| rf_core::php::truthy(v))
                        .map(rf_core::php::to_php_string)
                });
                if let Some(src) = inlined_src {
                    css_text.push_str(&format!(
                        "\n/*# sourceURL={} */\n",
                        esc::esc_url_raw(ctx, &src)
                    ));
                }
            }
            extra_inline_styles = after.to_string();
        }
        if css_text.trim().is_empty() {
            updates.push(Replacement {
                start: t.start,
                length: t.length,
                text: String::new(),
            });
        } else {
            updates.push(Replacement {
                start: text_at,
                length: text_len,
                text: escape_style_text(&css_text),
            });
        }
        let mut inserted_after = std::mem::take(&mut printed_core);
        static SOURCE_URL_ONLY: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| {
                regex::Regex::new(r"(?s)^\s*(/\*# sourceURL=\S+? \*/\s*)?$").unwrap()
            });
        if !SOURCE_URL_ONLY.is_match(&extra_inline_styles) {
            inserted_after.push_str(&format!(
                "<style id=\"wp-block-library-inline-css-extra\">{}</style>\n",
                escape_style_text(&extra_inline_styles)
            ));
        }
        if !inserted_after.is_empty() {
            updates.push(Replacement {
                start: t.start + t.length,
                length: 0,
                text: format!("\n{inserted_after}"),
            });
        }
    }

    if let Some(t) = &block_placeholder {
        let text = if printed_other.is_empty() {
            String::new()
        } else {
            format!("\n{printed_other}")
        };
        printed_other = String::new();
        updates.push(Replacement {
            start: t.start,
            length: t.length,
            text,
        });
    }

    let remaining = format!("{printed_core}{printed_other}{printed_global}{printed_late}");
    if !remaining.is_empty()
        && let Some(t) = &head_end
    {
        updates.push(Replacement {
            start: t.start,
            length: 0,
            text: format!("{remaining}\n"),
        });
    }
    apply_replacements(buffer, updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_skips_comments_and_rawtext() {
        let html = "<!DOCTYPE html><html><head><title>a</head></title><!-- </head> --><script>x='</head>'</script><style id=\"s\" data-x='1'>a{}</style ></head><body>";
        let mut s = TagScanner::new(html);
        let mut seen = Vec::new();
        while let Some(t) = s.next_tag() {
            seen.push(format!("{}{}", if t.is_closer { "/" } else { "" }, t.name));
            if t.name == "STYLE" {
                assert_eq!(t.get_attribute("id"), Some(Some("s")));
                let (a, l) = t.text.unwrap();
                assert_eq!(&html[a..a + l], "a{}");
                assert!(html[t.start..t.start + t.length].ends_with("</style >"));
            }
        }
        assert_eq!(
            seen,
            ["HTML", "HEAD", "TITLE", "SCRIPT", "STYLE", "/HEAD", "BODY"]
        );
    }

    #[test]
    fn replacements_and_escape() {
        let out = apply_replacements(
            "abcdef",
            vec![
                Replacement {
                    start: 4,
                    length: 0,
                    text: "X".into(),
                },
                Replacement {
                    start: 1,
                    length: 2,
                    text: "".into(),
                },
            ],
        );
        assert_eq!(out, "adXef");
        assert_eq!(escape_style_text("a</STYLE>"), "a\\3c\\2fSTYLE>");
        assert!(uniqid("p:").starts_with("p:") && uniqid("").len() == 13);
    }
}
