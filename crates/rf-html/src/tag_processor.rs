//! Port of `WP_HTML_Tag_Processor` (`wp-includes/html-api/class-wp-html-tag-processor.php`).
//!
//! A linear scanner over an HTML document that finds tags and other tokens and enqueues
//! lexical updates (attribute changes, class changes, modifiable-text changes) which are
//! applied in document order by [`TagProcessor::get_updated_html`], producing output
//! byte-identical to WordPress.

use crate::decoder::{self, DecodeContext};
use crate::doctype::DoctypeInfo;
use crate::esc;
use crate::types::*;
use indexmap::IndexMap;

pub(crate) const WS: &[u8] = b" \t\x0c\r\n";

// ---- PHP byte-string helpers -------------------------------------------------------------

/// PHP `strspn( $h, $accept, $at )`.
pub(crate) fn strspn(h: &[u8], accept: &[u8], at: usize) -> usize {
    if at >= h.len() {
        return 0;
    }
    h[at..].iter().take_while(|c| accept.contains(c)).count()
}
/// PHP `strspn( $h, $accept, $at, $max )`.
pub(crate) fn strspn_max(h: &[u8], accept: &[u8], at: usize, max: usize) -> usize {
    if at >= h.len() {
        return 0;
    }
    h[at..]
        .iter()
        .take(max)
        .take_while(|c| accept.contains(c))
        .count()
}
/// PHP `strcspn( $h, $reject, $at )`.
pub(crate) fn strcspn(h: &[u8], reject: &[u8], at: usize) -> usize {
    if at >= h.len() {
        return 0;
    }
    h[at..].iter().take_while(|c| !reject.contains(c)).count()
}
/// PHP `strpos( $h, $needle, $at )`.
pub(crate) fn strpos(h: &[u8], needle: &[u8], at: usize) -> Option<usize> {
    if at > h.len() || needle.is_empty() {
        return None;
    }
    if needle.len() == 1 {
        return h[at..].iter().position(|&c| c == needle[0]).map(|p| p + at);
    }
    h[at..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + at)
}
/// PHP `stripos( $h, $needle )` (ASCII case-insensitive).
pub(crate) fn stripos(h: &str, needle: &str) -> Option<usize> {
    let h = h.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}
/// `$html[ $i ]` with PHP's out-of-range read returning an empty string (here: 0).
#[inline]
pub(crate) fn at(h: &[u8], i: usize) -> u8 {
    h.get(i).copied().unwrap_or(0)
}
/// Byte slice → `&str`, tolerant of offsets that are not on char boundaries.
pub(crate) fn sub(s: &str, start: usize, len: usize) -> std::borrow::Cow<'_, str> {
    let end = start.saturating_add(len).min(s.len());
    let start = start.min(end);
    match s.get(start..end) {
        Some(x) => std::borrow::Cow::Borrowed(x),
        None => String::from_utf8_lossy(&s.as_bytes()[start..end]),
    }
}

/// PHP `substr( $s, $offset, $length )` for a non-negative offset, including PHP's handling of
/// a negative `$length` (counted back from the end of the string).
pub(crate) fn php_substr(s: &str, offset: usize, length: isize) -> std::borrow::Cow<'_, str> {
    if offset >= s.len() {
        return std::borrow::Cow::Borrowed("");
    }
    if length >= 0 {
        return sub(s, offset, length as usize);
    }
    let end = s.len() as isize + length;
    if end <= offset as isize {
        return std::borrow::Cow::Borrowed("");
    }
    sub(s, offset, end as usize - offset)
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn doing_it_wrong(method: &str, message: &str, version: &str) {
    tracing::warn!(target: "rf_html", "_doing_it_wrong: {method}: {message} (This message was added in version {version}.)");
}

/// Escaping used by `set_attribute()` and `set_modifiable_text()` for plain values:
/// `strtr( $value, array( '<' => '&lt;', '>' => '&gt;', '&' => '&amp;', '"' => '&quot;', "'" => '&apos;' ) )`.
pub(crate) fn escape_attribute_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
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

/// What `get_enqueued_attribute_value()` returns: `false`, `null`, `true` or a string.
enum Enqueued {
    NotFound,
    Removed,
    True,
    Value(String),
}

/// A lexical update; named updates (attribute names, `modifiable text`) correspond to PHP's
/// string array keys and unnamed ones to integer keys.
#[derive(Clone, Debug)]
struct LexicalUpdate {
    name: Option<String>,
    r: TextReplacement,
}

/// Port of `WP_HTML_Tag_Processor`.
#[derive(Clone, Debug)]
pub struct TagProcessor {
    pub(crate) html: String,
    sought_tag_name: Option<String>,
    sought_class_name: Option<String>,
    sought_match_offset: i64,
    stop_on_tag_closers: bool,
    pub(crate) parser_state: ParserState,
    pub(crate) compat_mode: CompatMode,
    pub(crate) parsing_namespace: Namespace,
    pub(crate) comment_type: Option<CommentType>,
    pub(crate) text_node_classification: TextNodeClassification,
    pub(crate) bytes_already_parsed: usize,
    pub(crate) token_starts_at: Option<usize>,
    pub(crate) token_length: Option<usize>,
    has_self_closing_flag: bool,
    pub(crate) tag_name_starts_at: Option<usize>,
    pub(crate) tag_name_length: Option<usize>,
    pub(crate) text_starts_at: Option<usize>,
    pub(crate) text_length: usize,
    pub(crate) is_closing_tag: Option<bool>,
    attributes: IndexMap<String, AttributeToken>,
    duplicate_attributes: Option<IndexMap<String, Vec<Span>>>,
    classname_updates: IndexMap<String, bool>,
    pub(crate) bookmarks: IndexMap<String, Span>,
    lexical_updates: Vec<LexicalUpdate>,
    pub(crate) seek_count: usize,
    skip_newline_at: Option<usize>,
    /// `static::MAX_BOOKMARKS` (10 for the Tag Processor, 10 000 for the HTML Processor).
    pub(crate) max_bookmarks: usize,
    /// Set by the HTML Processor: overrides `get_namespace()` with the current element's
    /// namespace (PHP virtual dispatch to `WP_HTML_Processor::get_namespace()`).
    pub(crate) namespace_override: Option<Namespace>,
    /// Set by the HTML Processor: enables its `get_tag()` override (`IMAGE` → `IMG`).
    pub(crate) html_processor_mode: bool,
}

/// `WP_HTML_Tag_Processor::MAX_BOOKMARKS`.
pub const MAX_BOOKMARKS: usize = 10;
/// `WP_HTML_Tag_Processor::MAX_SEEK_OPS`.
pub const MAX_SEEK_OPS: usize = 1000;

impl TagProcessor {
    /// `new WP_HTML_Tag_Processor( $html )`.
    pub fn new(html: impl Into<String>) -> Self {
        TagProcessor {
            html: html.into(),
            sought_tag_name: None,
            sought_class_name: None,
            sought_match_offset: 1,
            stop_on_tag_closers: false,
            parser_state: ParserState::Ready,
            compat_mode: CompatMode::NoQuirks,
            parsing_namespace: Namespace::Html,
            comment_type: None,
            text_node_classification: TextNodeClassification::Generic,
            bytes_already_parsed: 0,
            token_starts_at: None,
            token_length: None,
            has_self_closing_flag: false,
            tag_name_starts_at: None,
            tag_name_length: None,
            text_starts_at: None,
            text_length: 0,
            is_closing_tag: None,
            attributes: IndexMap::new(),
            duplicate_attributes: None,
            classname_updates: IndexMap::new(),
            bookmarks: IndexMap::new(),
            lexical_updates: Vec::new(),
            seek_count: 0,
            skip_newline_at: None,
            max_bookmarks: MAX_BOOKMARKS,
            namespace_override: None,
            html_processor_mode: false,
        }
    }

    /// The current (unflushed) document; the PHP `$this->html` property. Subclass-style
    /// extensions (e.g. block render callbacks that extend the Tag Processor) use this.
    pub fn html(&self) -> &str {
        &self.html
    }

    /// Current parser state.
    pub fn parser_state(&self) -> ParserState {
        self.parser_state
    }

    /// Document compatibility mode.
    pub fn compat_mode(&self) -> CompatMode {
        self.compat_mode
    }

    /// Sets the compatibility mode (affects class matching).
    pub fn set_compat_mode(&mut self, mode: CompatMode) {
        self.compat_mode = mode;
    }

    /// `change_parsing_namespace()`.
    pub fn change_parsing_namespace(&mut self, new_namespace: &str) -> bool {
        match Namespace::parse(new_namespace) {
            Some(ns) => {
                self.parsing_namespace = ns;
                true
            }
            None => false,
        }
    }

    pub(crate) fn set_parsing_namespace(&mut self, ns: Namespace) {
        self.parsing_namespace = ns;
    }

    /// `next_tag( $query )`.
    pub fn next_tag(&mut self, query: impl IntoTagQuery) -> bool {
        self.parse_query(query.into_tag_query());
        let mut already_found = 0;
        loop {
            if !self.next_token() {
                return false;
            }
            if self.parser_state != ParserState::MatchedTag {
                continue;
            }
            if self.matches() {
                already_found += 1;
            }
            if already_found >= self.sought_match_offset {
                break;
            }
        }
        true
    }

    /// `next_token()`.
    pub fn next_token(&mut self) -> bool {
        self.base_class_next_token()
    }

    pub(crate) fn base_class_next_token(&mut self) -> bool {
        let was_at = self.bytes_already_parsed;
        self.after_tag();

        if self.parser_state == ParserState::Complete
            || self.parser_state == ParserState::IncompleteInput
        {
            return false;
        }

        self.parser_state = ParserState::Ready;

        if self.bytes_already_parsed >= self.html.len() {
            self.parser_state = ParserState::Complete;
            return false;
        }

        if !self.parse_next_tag() {
            if self.parser_state == ParserState::IncompleteInput {
                self.bytes_already_parsed = was_at;
            }
            return false;
        }

        if self.parser_state != ParserState::IncompleteInput
            && self.parser_state != ParserState::Complete
            && self.parser_state != ParserState::MatchedTag
        {
            return true;
        }

        while self.parse_next_attribute() {}

        if self.parser_state == ParserState::IncompleteInput
            || self.bytes_already_parsed >= self.html.len()
        {
            self.parser_state = ParserState::IncompleteInput;
            self.bytes_already_parsed = was_at;
            return false;
        }

        let Some(tag_ends_at) = strpos(self.html.as_bytes(), b">", self.bytes_already_parsed)
        else {
            self.parser_state = ParserState::IncompleteInput;
            self.bytes_already_parsed = was_at;
            return false;
        };
        self.parser_state = ParserState::MatchedTag;
        self.bytes_already_parsed = tag_ends_at + 1;
        self.token_length = Some(self.bytes_already_parsed - self.token_starts_at.unwrap_or(0));

        let tns = self.tag_name_starts_at.unwrap_or(0);
        if self.is_closing_tag == Some(true)
            || self.parsing_namespace != Namespace::Html
            || strspn_max(self.html.as_bytes(), b"iIlLnNpPsStTxX", tns, 1) != 1
        {
            return true;
        }

        let tag_name = self.raw_tag_name_upper();

        if tag_name == "LISTING" || tag_name == "PRE" {
            self.skip_newline_at = Some(self.bytes_already_parsed);
            return true;
        }

        let tag_name_starts_at = self.tag_name_starts_at;
        let tag_name_length = self.tag_name_length;
        let tag_ends_at = self.token_starts_at.unwrap_or(0) + self.token_length.unwrap_or(0);
        let has_self_closing_flag = self.has_self_closing_flag;
        let attributes = std::mem::take(&mut self.attributes);
        let duplicate_attributes = self.duplicate_attributes.take();

        let found_closer = match tag_name.as_str() {
            "SCRIPT" => self.skip_script_data(),
            "TEXTAREA" | "TITLE" => self.skip_rcdata(&tag_name),
            "IFRAME" | "NOEMBED" | "NOFRAMES" | "STYLE" | "XMP" => self.skip_rawtext(&tag_name),
            _ => {
                self.attributes = attributes;
                self.duplicate_attributes = duplicate_attributes;
                return true;
            }
        };

        if !found_closer {
            self.parser_state = ParserState::IncompleteInput;
            self.bytes_already_parsed = was_at;
            // Attributes are left as parsed (they are reset by the next `after_tag()`).
            self.attributes = attributes;
            self.duplicate_attributes = duplicate_attributes;
            return false;
        }

        self.token_starts_at = Some(was_at);
        self.token_length = Some(self.bytes_already_parsed - was_at);
        self.text_starts_at = Some(tag_ends_at);
        self.text_length = self
            .tag_name_starts_at
            .unwrap_or(0)
            .saturating_sub(tag_ends_at);
        self.tag_name_starts_at = tag_name_starts_at;
        self.tag_name_length = tag_name_length;
        self.has_self_closing_flag = has_self_closing_flag;
        self.attributes = attributes;
        self.duplicate_attributes = duplicate_attributes;

        true
    }

    /// `paused_at_incomplete_token()`.
    pub fn paused_at_incomplete_token(&self) -> bool {
        self.parser_state == ParserState::IncompleteInput
    }

    /// `class_list()` — the unique class names of the matched tag (decoded).
    pub fn class_list(&mut self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        if self.parser_state != ParserState::MatchedTag {
            return seen;
        }
        let class = match self.get_attribute("class") {
            Some(AttributeValue::Str(s)) => s,
            _ => return seen,
        };
        let is_quirks = self.compat_mode == CompatMode::Quirks;
        let b = class.as_bytes();
        let mut at = 0;
        while at < b.len() {
            at += strspn(b, WS, at);
            if at >= b.len() {
                break;
            }
            let length = strcspn(b, WS, at);
            if length == 0 {
                break;
            }
            let mut name = class[at..at + length].to_string();
            if is_quirks {
                name = name.to_ascii_lowercase();
            }
            at += length;
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
        }
        seen
    }

    /// `has_class()`; `None` when not stopped on a tag.
    pub fn has_class(&mut self, wanted_class: &str) -> Option<bool> {
        if self.parser_state != ParserState::MatchedTag {
            return None;
        }
        let case_insensitive = self.compat_mode == CompatMode::Quirks;
        for class_name in self.class_list() {
            if class_name.len() == wanted_class.len()
                && (if case_insensitive {
                    class_name.eq_ignore_ascii_case(wanted_class)
                } else {
                    class_name == wanted_class
                })
            {
                return Some(true);
            }
        }
        Some(false)
    }

    /// `set_bookmark()`.
    pub fn set_bookmark(&mut self, name: &str) -> bool {
        if self.parser_state == ParserState::Complete
            || self.parser_state == ParserState::IncompleteInput
        {
            return false;
        }
        if !self.bookmarks.contains_key(name) && self.bookmarks.len() >= self.max_bookmarks {
            doing_it_wrong(
                "WP_HTML_Tag_Processor::set_bookmark",
                "Too many bookmarks: cannot create any more.",
                "6.2.0",
            );
            return false;
        }
        let (Some(start), Some(length)) = (self.token_starts_at, self.token_length) else {
            return false;
        };
        self.bookmarks
            .insert(name.to_string(), Span::new(start, length));
        true
    }

    /// Direct bookmark insertion (PHP `$this->bookmarks[ $name ] = new WP_HTML_Span(...)`).
    pub(crate) fn insert_bookmark_span(&mut self, name: &str, span: Span) {
        self.bookmarks.insert(name.to_string(), span);
    }

    /// `release_bookmark()`.
    pub fn release_bookmark(&mut self, name: &str) -> bool {
        self.bookmarks.shift_remove(name).is_some()
    }

    /// `has_bookmark()`.
    pub fn has_bookmark(&self, name: &str) -> bool {
        self.bookmarks.contains_key(name)
    }

    /// Read access to a bookmark's span (PHP subclasses read `$this->bookmarks[ $name ]`).
    pub fn get_bookmark(&self, name: &str) -> Option<Span> {
        self.bookmarks.get(name).copied()
    }

    /// Enqueues a raw lexical update (PHP subclasses append to `$this->lexical_updates[]`).
    pub fn add_lexical_update(&mut self, update: TextReplacement) {
        self.lexical_updates.push(LexicalUpdate {
            name: None,
            r: update,
        });
    }

    fn skip_rawtext(&mut self, tag_name: &str) -> bool {
        self.skip_rcdata(tag_name)
    }

    fn skip_rcdata(&mut self, tag_name: &str) -> bool {
        let doc_length = self.html.len();
        let tag = tag_name.as_bytes();
        let tag_length = tag.len();
        let mut at = self.bytes_already_parsed;

        'outer: while at < doc_length {
            let html = self.html.as_bytes();
            let found = strpos(html, b"</", at);
            self.tag_name_starts_at = found;
            let Some(found) = found else {
                return false;
            };
            at = found;
            if at + 2 + tag_length >= doc_length {
                return false;
            }
            at += 2;
            for (i, &tag_char) in tag.iter().enumerate() {
                let html_char = at_byte(html, at + i);
                if html_char != tag_char && html_char.to_ascii_uppercase() != tag_char {
                    at += i;
                    continue 'outer;
                }
            }
            at += tag_length;
            self.bytes_already_parsed = at;
            if at >= html.len() {
                return false;
            }
            let c = html[at];
            if !matches!(c, b' ' | b'\t' | 0x0c | b'\r' | b'\n' | b'/' | b'>') {
                continue;
            }
            while self.parse_next_attribute() {}
            let html = self.html.as_bytes();
            at = self.bytes_already_parsed;
            if at >= html.len() {
                return false;
            }
            if html[at] == b'>' {
                self.bytes_already_parsed = at + 1;
                return true;
            }
            if at + 1 >= html.len() {
                return false;
            }
            if html[at] == b'/' && html[at + 1] == b'>' {
                self.bytes_already_parsed = at + 2;
                return true;
            }
        }
        false
    }

    fn skip_script_data(&mut self) -> bool {
        #[derive(PartialEq)]
        enum S {
            Unescaped,
            Escaped,
            DoubleEscaped,
        }
        let mut state = S::Unescaped;
        let doc_length = self.html.len();
        let mut at = self.bytes_already_parsed;
        let mut closer_potentially_starts_at = 0;

        while at < doc_length {
            let html = self.html.as_bytes();
            at += strcspn(html, b"-<", at);
            if at + 8 >= doc_length {
                return false;
            }
            if html[at] == b'-' && html[at + 1] == b'-' && html[at + 2] == b'>' {
                at += 3;
                state = S::Unescaped;
                continue;
            }
            let c = html[at];
            at += 1;
            if c != b'<' {
                continue;
            }
            if state == S::Unescaped
                && html[at] == b'!'
                && html[at + 1] == b'-'
                && html[at + 2] == b'-'
            {
                at += 3;
                at += strspn(html, b"-", at);
                if at < doc_length && html[at] == b'>' {
                    at += 1;
                    continue;
                }
                state = S::Escaped;
                continue;
            }
            let is_closing;
            if at_byte(html, at) == b'/' {
                closer_potentially_starts_at = at - 1;
                is_closing = true;
                at += 1;
            } else {
                is_closing = false;
            }
            let word = b"script";
            let mut ok = true;
            for (k, w) in word.iter().enumerate() {
                if at_byte(html, at + k).to_ascii_lowercase() != *w {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            at += 6;
            let c = at_byte(html, at);
            if !matches!(c, b'>' | b' ' | b'\n' | b'/' | b'\t' | 0x0c | b'\r') {
                continue;
            }
            if state == S::Escaped && !is_closing {
                state = S::DoubleEscaped;
                continue;
            }
            if state == S::DoubleEscaped && is_closing {
                state = S::Escaped;
                continue;
            }
            if is_closing {
                self.bytes_already_parsed = closer_potentially_starts_at;
                self.tag_name_starts_at = Some(closer_potentially_starts_at);
                if self.bytes_already_parsed >= doc_length {
                    return false;
                }
                while self.parse_next_attribute() {}
                if self.bytes_already_parsed >= doc_length {
                    return false;
                }
                if self.html.as_bytes()[self.bytes_already_parsed] == b'>' {
                    self.bytes_already_parsed += 1;
                    return true;
                }
            }
            at += 1;
        }
        false
    }

    fn parse_next_tag(&mut self) -> bool {
        self.after_tag();
        let html = self.html.as_bytes();
        let doc_length = html.len();
        let was_at = self.bytes_already_parsed;
        let mut at = was_at;

        while at < doc_length {
            let Some(found) = strpos(html, b"<", at) else {
                break;
            };
            at = found;

            if at > was_at {
                if strspn_max(
                    html,
                    b"!/?abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
                    at + 1,
                    1,
                ) != 1
                {
                    at += 1;
                    continue;
                }
                self.parser_state = ParserState::TextNode;
                self.token_starts_at = Some(was_at);
                self.token_length = Some(at - was_at);
                self.text_starts_at = Some(was_at);
                self.text_length = at - was_at;
                self.bytes_already_parsed = at;
                return true;
            }

            self.token_starts_at = Some(at);
            let token_starts_at = at;

            if at + 1 < doc_length && html[at + 1] == b'/' {
                self.is_closing_tag = Some(true);
                at += 1;
            } else {
                self.is_closing_tag = Some(false);
            }
            let is_closing_tag = self.is_closing_tag == Some(true);

            let tag_name_prefix_length = strspn(
                html,
                b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
                at + 1,
            );
            if tag_name_prefix_length > 0 {
                at += 1;
                self.parser_state = ParserState::MatchedTag;
                self.tag_name_starts_at = Some(at);
                let len = tag_name_prefix_length
                    + strcspn(html, b" \t\x0c\r\n/>", at + tag_name_prefix_length);
                self.tag_name_length = Some(len);
                self.bytes_already_parsed = at + len;
                return true;
            }

            if at + 1 >= doc_length {
                self.parser_state = ParserState::IncompleteInput;
                return false;
            }

            if !is_closing_tag && html[at + 1] == b'!' {
                if html.get(at + 2..at + 4) == Some(b"--") {
                    let mut closer_at = at + 4;
                    if doc_length <= closer_at {
                        self.parser_state = ParserState::IncompleteInput;
                        return false;
                    }
                    let span_of_dashes = strspn(html, b"-", closer_at);
                    if doc_length <= span_of_dashes + closer_at {
                        self.parser_state = ParserState::IncompleteInput;
                        return false;
                    }
                    if html[closer_at + span_of_dashes] == b'>' {
                        self.parser_state = ParserState::Comment;
                        self.comment_type = Some(CommentType::AbruptlyClosedComment);
                        self.token_length = Some(closer_at + span_of_dashes + 1 - token_starts_at);
                        if span_of_dashes >= 2 {
                            self.comment_type = Some(CommentType::HtmlComment);
                            self.text_starts_at = Some(token_starts_at + 4);
                            self.text_length = span_of_dashes - 2;
                        }
                        self.bytes_already_parsed = closer_at + span_of_dashes + 1;
                        return true;
                    }

                    closer_at -= 1;
                    loop {
                        closer_at += 1;
                        if closer_at >= doc_length {
                            break;
                        }
                        let Some(c) = strpos(html, b"--", closer_at) else {
                            self.parser_state = ParserState::IncompleteInput;
                            return false;
                        };
                        closer_at = c;
                        if closer_at + 2 < doc_length && html[closer_at + 2] == b'>' {
                            self.parser_state = ParserState::Comment;
                            self.comment_type = Some(CommentType::HtmlComment);
                            self.token_length = Some(closer_at + 3 - token_starts_at);
                            self.text_starts_at = Some(token_starts_at + 4);
                            self.text_length = closer_at - (token_starts_at + 4);
                            self.bytes_already_parsed = closer_at + 3;
                            return true;
                        }
                        if closer_at + 3 < doc_length
                            && html[closer_at + 2] == b'!'
                            && html[closer_at + 3] == b'>'
                        {
                            self.parser_state = ParserState::Comment;
                            self.comment_type = Some(CommentType::HtmlComment);
                            self.token_length = Some(closer_at + 4 - token_starts_at);
                            self.text_starts_at = Some(token_starts_at + 4);
                            self.text_length = closer_at - (token_starts_at + 4);
                            self.bytes_already_parsed = closer_at + 4;
                            return true;
                        }
                    }
                }

                if doc_length > at + 8 && html[at + 2..at + 9].eq_ignore_ascii_case(b"DOCTYPE") {
                    let Some(closer_at) = strpos(html, b">", at + 9) else {
                        self.parser_state = ParserState::IncompleteInput;
                        return false;
                    };
                    self.parser_state = ParserState::Doctype;
                    self.token_length = Some(closer_at + 1 - token_starts_at);
                    self.text_starts_at = Some(token_starts_at + 9);
                    self.text_length = closer_at - (token_starts_at + 9);
                    self.bytes_already_parsed = closer_at + 1;
                    return true;
                }

                if self.parsing_namespace != Namespace::Html
                    && html.len() > at + 8
                    && &html[at + 2..at + 9] == b"[CDATA["
                {
                    let Some(closer_at) = strpos(html, b"]]>", at + 9) else {
                        self.parser_state = ParserState::IncompleteInput;
                        return false;
                    };
                    self.parser_state = ParserState::CdataNode;
                    self.text_starts_at = Some(at + 9);
                    self.text_length = closer_at - (at + 9);
                    self.token_length = Some(closer_at + 3 - token_starts_at);
                    self.bytes_already_parsed = closer_at + 3;
                    return true;
                }

                let Some(closer_at) = strpos(html, b">", at + 1) else {
                    self.parser_state = ParserState::IncompleteInput;
                    return false;
                };
                self.parser_state = ParserState::Comment;
                self.comment_type = Some(CommentType::InvalidHtml);
                let token_length = closer_at + 1 - token_starts_at;
                self.token_length = Some(token_length);
                self.text_starts_at = Some(token_starts_at + 2);
                self.text_length = closer_at - (token_starts_at + 2);
                self.bytes_already_parsed = closer_at + 1;

                if token_length >= 10
                    && &html[token_starts_at + 2..token_starts_at + 9] == b"[CDATA["
                    && html[closer_at - 1] == b']'
                    && html[closer_at - 2] == b']'
                {
                    self.parser_state = ParserState::Comment;
                    self.comment_type = Some(CommentType::CdataLookalike);
                    self.text_starts_at = Some(token_starts_at + 2 + 7);
                    self.text_length -= 9;
                }
                return true;
            }

            if html[at + 1] == b'>' {
                if !is_closing_tag {
                    at += 1;
                    continue;
                }
                self.parser_state = ParserState::PresumptuousTag;
                self.token_length = Some(at + 2 - token_starts_at);
                self.bytes_already_parsed = at + 2;
                return true;
            }

            if !is_closing_tag && html[at + 1] == b'?' {
                let Some(closer_at) = strpos(html, b">", at + 2) else {
                    self.parser_state = ParserState::IncompleteInput;
                    return false;
                };
                let target_at = at + 2;
                let mut target_length = 0;
                let first_char = at_byte(html, target_at);
                if first_char.is_ascii_alphabetic() || first_char == b'_' {
                    target_length = 1 + strspn(
                        html,
                        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-",
                        target_at + 1,
                    );
                }
                let after_target = at_byte(html, target_at + target_length);
                let is_valid_pi = target_length != 0
                    && (after_target != 0 && b" \t\x0c\r\n?>".contains(&after_target))
                    && !(target_length == 3
                        && html[target_at..target_at + 3].eq_ignore_ascii_case(b"xml"))
                    && !(target_length == 14
                        && html[target_at..target_at + 14].eq_ignore_ascii_case(b"xml-stylesheet"));

                if is_valid_pi {
                    let mut data_at = target_at + target_length;
                    data_at += strspn(html, WS, data_at);
                    let mut data_length = closer_at as isize - data_at as isize;
                    if data_length > 0 && html[closer_at - 1] == b'?' {
                        data_length -= 1;
                    }
                    self.parser_state = ParserState::ProcessingInstruction;
                    self.tag_name_starts_at = Some(target_at);
                    self.tag_name_length = Some(target_length);
                    self.token_length = Some(closer_at + 1 - token_starts_at);
                    self.text_starts_at = Some(data_at);
                    self.text_length = data_length.max(0) as usize;
                    self.bytes_already_parsed = closer_at + 1;
                    return true;
                }

                self.parser_state = ParserState::Comment;
                self.comment_type = Some(CommentType::InvalidHtml);
                let token_length = closer_at + 1 - token_starts_at;
                self.token_length = Some(token_length);
                self.text_starts_at = Some(token_starts_at + 2);
                self.text_length = closer_at - (token_starts_at + 2);
                self.bytes_already_parsed = closer_at + 1;

                if token_length >= 5 && html[closer_at - 1] == b'?' {
                    let comment_text =
                        &html[token_starts_at + 2..token_starts_at + 2 + (token_length - 4)];
                    let mut pi_target_length = strspn(
                        comment_text,
                        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ:_",
                        0,
                    );
                    if pi_target_length > 0 {
                        pi_target_length += strspn(
                            comment_text,
                            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789:_-.",
                            pi_target_length,
                        );
                        self.comment_type = Some(CommentType::PiNodeLookalike);
                        self.tag_name_starts_at = Some(token_starts_at + 2);
                        self.tag_name_length = Some(pi_target_length);
                        self.text_starts_at = Some(token_starts_at + 2 + pi_target_length);
                        self.text_length = self.text_length.saturating_sub(pi_target_length + 1);
                    }
                }
                return true;
            }

            if is_closing_tag {
                if at + 3 > doc_length {
                    self.parser_state = ParserState::IncompleteInput;
                    return false;
                }
                let Some(closer_at) = strpos(html, b">", at + 2) else {
                    self.parser_state = ParserState::IncompleteInput;
                    return false;
                };
                self.parser_state = ParserState::FunkyComment;
                self.token_length = Some(closer_at + 1 - token_starts_at);
                self.text_starts_at = Some(token_starts_at + 2);
                self.text_length = closer_at - (token_starts_at + 2);
                self.bytes_already_parsed = closer_at + 1;
                return true;
            }

            at += 1;
        }

        self.parser_state = ParserState::TextNode;
        self.token_starts_at = Some(was_at);
        self.token_length = Some(doc_length - was_at);
        self.text_starts_at = Some(was_at);
        self.text_length = doc_length - was_at;
        self.bytes_already_parsed = doc_length;
        true
    }

    fn parse_next_attribute(&mut self) -> bool {
        let html = self.html.as_bytes();
        let doc_length = html.len();

        let skipped_length = strspn(html, b" \t\x0c\r\n/", self.bytes_already_parsed);
        self.bytes_already_parsed += skipped_length;
        if self.bytes_already_parsed >= doc_length {
            self.parser_state = ParserState::IncompleteInput;
            return false;
        }

        if html[self.bytes_already_parsed] == b'>' {
            if skipped_length > 0 && html[self.bytes_already_parsed - 1] == b'/' {
                self.has_self_closing_flag = true;
            }
            return false;
        }

        let name_length = if html[self.bytes_already_parsed] == b'=' {
            1 + strcspn(html, b"=/> \t\x0c\r\n", self.bytes_already_parsed + 1)
        } else {
            strcspn(html, b"=/> \t\x0c\r\n", self.bytes_already_parsed)
        };

        if name_length == 0 || self.bytes_already_parsed + name_length >= doc_length {
            return false;
        }

        let attribute_start = self.bytes_already_parsed;
        let attribute_name = sub(&self.html, attribute_start, name_length).into_owned();
        self.bytes_already_parsed += name_length;
        if self.bytes_already_parsed >= doc_length {
            self.parser_state = ParserState::IncompleteInput;
            return false;
        }

        self.skip_whitespace();
        if self.bytes_already_parsed >= doc_length {
            self.parser_state = ParserState::IncompleteInput;
            return false;
        }

        let has_value = self.html.as_bytes()[self.bytes_already_parsed] == b'=';
        let value_start;
        let value_length;
        let attribute_end;
        if has_value {
            self.bytes_already_parsed += 1;
            self.skip_whitespace();
            if self.bytes_already_parsed >= doc_length {
                self.parser_state = ParserState::IncompleteInput;
                return false;
            }
            let html = self.html.as_bytes();
            match html[self.bytes_already_parsed] {
                q @ (b'\'' | b'"') => {
                    value_start = self.bytes_already_parsed + 1;
                    let end_quote_at = strpos(html, &[q], value_start).unwrap_or(doc_length);
                    value_length = end_quote_at - value_start;
                    attribute_end = end_quote_at + 1;
                    self.bytes_already_parsed = attribute_end;
                }
                _ => {
                    value_start = self.bytes_already_parsed;
                    value_length = strcspn(html, b"> \t\x0c\r\n", value_start);
                    attribute_end = value_start + value_length;
                    self.bytes_already_parsed = attribute_end;
                }
            }
        } else {
            value_start = self.bytes_already_parsed;
            value_length = 0;
            attribute_end = attribute_start + name_length;
        }

        if attribute_end >= doc_length {
            self.parser_state = ParserState::IncompleteInput;
            return false;
        }

        if self.is_closing_tag == Some(true) {
            return true;
        }

        let comparable_name = attribute_name
            .replace('\0', "\u{FFFD}")
            .to_ascii_lowercase();

        if !self.attributes.contains_key(&comparable_name) {
            self.attributes.insert(
                comparable_name,
                AttributeToken {
                    name: attribute_name,
                    value_starts_at: value_start,
                    value_length,
                    start: attribute_start,
                    length: attribute_end - attribute_start,
                    is_true: !has_value,
                },
            );
            return true;
        }

        let duplicate_span = Span::new(attribute_start, attribute_end - attribute_start);
        self.duplicate_attributes
            .get_or_insert_with(IndexMap::new)
            .entry(comparable_name)
            .or_default()
            .push(duplicate_span);
        true
    }

    fn skip_whitespace(&mut self) {
        self.bytes_already_parsed += strspn(self.html.as_bytes(), WS, self.bytes_already_parsed);
    }

    fn after_tag(&mut self) {
        self.class_name_updates_to_attributes_updates();

        if self.lexical_updates.len() > 1000 {
            self.get_updated_html();
        }

        // Named updates are converted into unnamed updates appended at the end, unless an
        // update appears after the cursor, in which case all updates are flushed.
        let snapshot: Vec<(Option<String>, usize)> = self
            .lexical_updates
            .iter()
            .map(|u| (u.name.clone(), u.r.start))
            .collect();
        for (name, start) in snapshot {
            if start >= self.bytes_already_parsed {
                self.get_updated_html();
                break;
            }
            let Some(name) = name else {
                continue;
            };
            if let Some(pos) = self
                .lexical_updates
                .iter()
                .position(|u| u.name.as_deref() == Some(name.as_str()))
            {
                let mut u = self.lexical_updates.remove(pos);
                u.name = None;
                self.lexical_updates.push(u);
            }
        }

        self.token_starts_at = None;
        self.token_length = None;
        self.has_self_closing_flag = false;
        self.tag_name_starts_at = None;
        self.tag_name_length = None;
        self.text_starts_at = Some(0);
        self.text_length = 0;
        self.is_closing_tag = None;
        self.attributes.clear();
        self.comment_type = None;
        self.text_node_classification = TextNodeClassification::Generic;
        self.duplicate_attributes = None;
    }

    fn named_update(&self, name: &str) -> Option<&TextReplacement> {
        self.lexical_updates
            .iter()
            .find(|u| u.name.as_deref() == Some(name))
            .map(|u| &u.r)
    }

    fn set_named_update(&mut self, name: &str, r: TextReplacement) {
        if let Some(u) = self
            .lexical_updates
            .iter_mut()
            .find(|u| u.name.as_deref() == Some(name))
        {
            u.r = r;
        } else {
            self.lexical_updates.push(LexicalUpdate {
                name: Some(name.to_string()),
                r,
            });
        }
    }

    fn class_name_updates_to_attributes_updates(&mut self) {
        if self.classname_updates.is_empty() {
            return;
        }

        let existing_class = match self.get_enqueued_attribute_value("class") {
            Enqueued::Removed | Enqueued::True => String::new(),
            Enqueued::Value(s) => s,
            Enqueued::NotFound => match self.attributes.get("class") {
                Some(attr) => {
                    let attr = attr.clone();
                    self.get_decoded_attribute_value(&attr)
                }
                None => String::new(),
            },
        };

        let mut class = String::new();
        let mut at = 0;
        let mut modified = false;
        let mut seen: Vec<String> = Vec::new();
        let is_quirks = self.compat_mode == CompatMode::Quirks;
        // PHP stores class names as array keys: canonical integer strings become integer
        // keys, which never match the (string) class names in strict `in_array()` checks
        // unless lower-cased (quirks mode). Reproduce that behavior exactly.
        let to_remove: Vec<String> = self
            .classname_updates
            .iter()
            .filter(|(n, add)| !**add && (is_quirks || !is_php_int_key(n)))
            .map(|(n, _)| {
                if is_quirks {
                    n.to_ascii_lowercase()
                } else {
                    n.clone()
                }
            })
            .collect();

        let eb = existing_class.as_bytes();
        let existing_class_length = eb.len();
        while at < existing_class_length {
            let ws_at = at;
            let ws_length = strspn(eb, WS, ws_at);
            at += ws_length;

            let name_length = strcspn(eb, WS, at);
            if name_length == 0 {
                break;
            }
            let name = &existing_class[at..at + name_length];
            let comparable_class_name = if is_quirks {
                name.to_ascii_lowercase()
            } else {
                name.to_string()
            };
            at += name_length;

            if to_remove.contains(&comparable_class_name) {
                modified = true;
                continue;
            }
            if seen.contains(&comparable_class_name) {
                continue;
            }
            seen.push(comparable_class_name);

            if !class.is_empty() {
                class.push_str(&existing_class[ws_at..ws_at + ws_length]);
            }
            class.push_str(name);
        }

        for (name, add) in &self.classname_updates {
            let comparable_name = if is_quirks {
                name.to_ascii_lowercase()
            } else {
                name.clone()
            };
            let int_key = !is_quirks && is_php_int_key(name);
            if *add && (int_key || !seen.contains(&comparable_name)) {
                modified = true;
                if !class.is_empty() {
                    class.push(' ');
                }
                class.push_str(name);
            }
        }

        self.classname_updates.clear();
        if !modified {
            return;
        }

        if !class.is_empty() {
            self.set_attribute("class", class);
        } else {
            self.remove_attribute("class");
        }
    }

    fn apply_attributes_updates(&mut self, shift_this_point: usize) -> isize {
        if self.lexical_updates.is_empty() {
            return 0;
        }
        let mut accumulated_shift_for_given_point: isize = 0;

        self.lexical_updates.sort_by(|a, b| {
            a.r.start
                .cmp(&b.r.start)
                .then_with(|| a.r.text.as_bytes().cmp(b.r.text.as_bytes()))
                .then_with(|| a.r.length.cmp(&b.r.length))
        });

        let mut bytes_already_copied = 0;
        let mut output = String::with_capacity(self.html.len() + 64);
        let mut bap = self.bytes_already_parsed as isize;
        for diff in &self.lexical_updates {
            let d = &diff.r;
            let shift = d.text.len() as isize - d.length as isize;
            if (d.start as isize) < bap {
                bap += shift;
            }
            if d.start < shift_this_point {
                accumulated_shift_for_given_point += shift;
            }
            // PHP: `substr( $html, $bytes_already_copied, $diff->start - $bytes_already_copied )`.
            // Overlapping updates (e.g. a duplicate attribute removed twice) yield a negative
            // length, which PHP's substr() interprets as "stop that many bytes before the end".
            output.push_str(&php_substr(
                &self.html,
                bytes_already_copied,
                d.start as isize - bytes_already_copied as isize,
            ));
            output.push_str(&d.text);
            bytes_already_copied = d.start + d.length;
        }
        if bytes_already_copied < self.html.len() {
            output.push_str(&sub(
                &self.html,
                bytes_already_copied,
                self.html.len() - bytes_already_copied,
            ));
        }
        self.html = output;
        self.bytes_already_parsed = bap.max(0) as usize;

        let names: Vec<String> = self.bookmarks.keys().cloned().collect();
        'bookmarks: for name in names {
            let Some(bookmark) = self.bookmarks.get(&name).copied() else {
                continue;
            };
            let bookmark_end = bookmark.start + bookmark.length;
            let mut head_delta: isize = 0;
            let mut tail_delta: isize = 0;
            for diff in &self.lexical_updates {
                let d = &diff.r;
                let diff_end = d.start + d.length;
                if bookmark.start < d.start && bookmark_end < d.start {
                    break;
                }
                if bookmark.start >= d.start && bookmark_end < diff_end {
                    // PHP calls `$this->release_bookmark( $name )`, which dispatches to
                    // `WP_HTML_Processor::release_bookmark()` in the HTML Processor and so
                    // releases `"_{$name}"` instead: the swallowed bookmark itself survives,
                    // unadjusted. Reproduce that so later seeks behave identically.
                    if self.html_processor_mode {
                        self.bookmarks.shift_remove(&format!("_{name}"));
                    } else {
                        self.bookmarks.shift_remove(&name);
                    }
                    continue 'bookmarks;
                }
                let delta = d.text.len() as isize - d.length as isize;
                if bookmark.start >= d.start {
                    head_delta += delta;
                }
                if bookmark_end >= diff_end {
                    tail_delta += delta;
                }
            }
            if let Some(b) = self.bookmarks.get_mut(&name) {
                b.start = (b.start as isize + head_delta).max(0) as usize;
                b.length = (b.length as isize + tail_delta - head_delta).max(0) as usize;
            }
        }

        self.lexical_updates.clear();
        accumulated_shift_for_given_point
    }

    /// `seek()`.
    pub fn seek(&mut self, bookmark_name: &str) -> bool {
        match self.seek_prepare(bookmark_name) {
            None => false,
            Some(true) => true,
            Some(false) => self.next_token(),
        }
    }

    /// The part of `WP_HTML_Tag_Processor::seek()` before its final (virtually dispatched)
    /// `$this->next_token()`: `None` → return false, `Some(true)` → already there,
    /// `Some(false)` → positioned, the caller must call its own `next_token()`.
    pub(crate) fn seek_prepare(&mut self, bookmark_name: &str) -> Option<bool> {
        let Some(existing) = self.bookmarks.get(bookmark_name).copied() else {
            doing_it_wrong(
                "WP_HTML_Tag_Processor::seek",
                "Unknown bookmark name.",
                "6.2.0",
            );
            return None;
        };
        if self.token_starts_at == Some(existing.start)
            && self.token_length == Some(existing.length)
        {
            return Some(true);
        }
        self.seek_count += 1;
        if self.seek_count > MAX_SEEK_OPS {
            doing_it_wrong(
                "WP_HTML_Tag_Processor::seek",
                "Too many calls to seek() - this can lead to performance issues.",
                "6.2.0",
            );
            return None;
        }
        self.get_updated_html();
        let b = self.bookmarks.get(bookmark_name).copied()?;
        self.bytes_already_parsed = b.start;
        self.parser_state = ParserState::Ready;
        Some(false)
    }

    fn get_enqueued_attribute_value(&self, comparable_name: &str) -> Enqueued {
        if self.parser_state != ParserState::MatchedTag {
            return Enqueued::NotFound;
        }
        let Some(u) = self.named_update(comparable_name) else {
            return Enqueued::NotFound;
        };
        let enqueued_text = &u.text;
        if enqueued_text.is_empty() {
            return Enqueued::Removed;
        }
        let Some(equals_at) = enqueued_text.find('=') else {
            return Enqueued::True;
        };
        // substr( $enqueued_text, $equals_at + 2, -1 )
        let start = equals_at + 2;
        let end = enqueued_text.len().saturating_sub(1);
        let value = if start <= end {
            sub(enqueued_text, start, end - start).into_owned()
        } else {
            String::new()
        };
        Enqueued::Value(decoder::decode_attribute(&value))
    }

    /// `get_attribute()` — `None` for missing attributes (or when not on a tag),
    /// [`AttributeValue::True`] for boolean attributes, otherwise the decoded value.
    pub fn get_attribute(&mut self, name: &str) -> Option<AttributeValue> {
        if self.parser_state != ParserState::MatchedTag {
            return None;
        }
        let comparable = name.to_ascii_lowercase();
        if comparable == "class" {
            self.class_name_updates_to_attributes_updates();
        }
        match self.get_enqueued_attribute_value(&comparable) {
            Enqueued::NotFound => {}
            Enqueued::Removed => return None,
            Enqueued::True => return Some(AttributeValue::True),
            Enqueued::Value(s) => return Some(AttributeValue::Str(s)),
        }
        let attribute = self.attributes.get(&comparable)?.clone();
        if attribute.is_true {
            return Some(AttributeValue::True);
        }
        Some(AttributeValue::Str(
            self.get_decoded_attribute_value(&attribute),
        ))
    }

    /// Convenience: `get_attribute()` returning only string values.
    pub fn get_attribute_str(&mut self, name: &str) -> Option<String> {
        match self.get_attribute(name) {
            Some(AttributeValue::Str(s)) => Some(s),
            _ => None,
        }
    }

    fn get_decoded_attribute_value(&self, attribute: &AttributeToken) -> String {
        let raw = sub(
            &self.html,
            attribute.value_starts_at,
            attribute.value_length,
        );
        let raw = normalize_newlines(&raw).replace('\0', "\u{FFFD}");
        decoder::decode_attribute(&raw)
    }

    /// `get_attribute_names_with_prefix()` — lower-cased names; `None` when not on a tag opener.
    pub fn get_attribute_names_with_prefix(&mut self, prefix: &str) -> Option<Vec<String>> {
        if self.parser_state != ParserState::MatchedTag || self.is_closing_tag == Some(true) {
            return None;
        }
        let comparable = prefix.to_ascii_lowercase();
        let has_class = self.attributes.contains_key("class");
        if comparable.is_empty() || "class".starts_with(&comparable) {
            let needs_flush = self
                .classname_updates
                .values()
                .any(|&add| (has_class && !add) || (!has_class && add));
            if needs_flush {
                self.class_name_updates_to_attributes_updates();
            }
        }

        let mut additions: Vec<String> = Vec::new();
        let mut removals: Vec<String> = Vec::new();
        for u in &self.lexical_updates {
            let Some(name) = &u.name else {
                continue;
            };
            if name == "modifiable text" {
                continue;
            }
            if u.r.text.is_empty() {
                removals.push(name.clone());
            } else if !self.attributes.contains_key(name) && name.starts_with(&comparable) {
                additions.push(name.clone());
            }
        }

        let mut matches: Vec<String> = self
            .attributes
            .keys()
            .filter(|n| n.starts_with(&comparable) && !removals.contains(n))
            .cloned()
            .collect();
        if additions.is_empty() {
            return Some(matches);
        }
        additions.append(&mut matches);
        Some(additions)
    }

    /// `get_namespace()`.
    pub fn get_namespace(&self) -> Namespace {
        self.namespace_override.unwrap_or(self.parsing_namespace)
    }

    fn raw_tag_name_upper(&self) -> String {
        match (self.tag_name_starts_at, self.tag_name_length) {
            (Some(s), Some(l)) => sub(&self.html, s, l)
                .replace('\0', "\u{FFFD}")
                .to_ascii_uppercase(),
            _ => String::new(),
        }
    }

    /// `get_tag()` of the Tag Processor (without the HTML Processor's virtual-node handling).
    pub(crate) fn base_get_tag(&self) -> Option<String> {
        let (start, len) = (self.tag_name_starts_at?, self.tag_name_length.unwrap_or(0));
        let tag_name = sub(&self.html, start, len).replace('\0', "\u{FFFD}");
        if self.parser_state == ParserState::MatchedTag {
            return Some(tag_name.to_ascii_uppercase());
        }
        if self.parser_state == ParserState::ProcessingInstruction {
            return Some(tag_name);
        }
        if self.parser_state == ParserState::Comment
            && self.get_comment_type() == Some(CommentType::PiNodeLookalike)
        {
            return Some(tag_name);
        }
        None
    }

    /// `get_tag()` — upper-cased tag name, PI target, or `None`.
    pub fn get_tag(&self) -> Option<String> {
        let tag = self.base_get_tag();
        if self.html_processor_mode
            && tag.as_deref() == Some("IMAGE")
            && self.get_namespace() == Namespace::Html
            && self.parser_state == ParserState::MatchedTag
        {
            return Some("IMG".into());
        }
        tag
    }

    /// `get_qualified_tag_name()`.
    pub fn get_qualified_tag_name(&self) -> Option<String> {
        let tag_name = self.get_tag()?;
        qualified_tag_name(&tag_name, self.get_namespace())
    }

    /// `get_qualified_attribute_name()`.
    pub fn get_qualified_attribute_name(&self, attribute_name: &str) -> Option<String> {
        if self.parser_state != ParserState::MatchedTag {
            return None;
        }
        Some(qualified_attribute_name(
            attribute_name,
            self.get_namespace(),
        ))
    }

    /// `has_self_closing_flag()`.
    pub fn has_self_closing_flag(&self) -> bool {
        self.parser_state == ParserState::MatchedTag && self.has_self_closing_flag
    }

    /// `is_tag_closer()` (`</br>` is never a closer).
    pub fn is_tag_closer(&self) -> bool {
        self.parser_state == ParserState::MatchedTag
            && self.is_closing_tag == Some(true)
            && self.get_tag().as_deref() != Some("BR")
    }

    /// `get_token_type()`: `#tag`, `#doctype`, `#text`, `#comment`, `#cdata-section`,
    /// `#presumptuous-tag`, `#funky-comment`, `#processing-instruction` or `None`.
    pub fn get_token_type(&self) -> Option<String> {
        match self.parser_state {
            ParserState::MatchedTag => Some("#tag".into()),
            ParserState::Doctype => Some("#doctype".into()),
            _ => self.get_token_name(),
        }
    }

    /// `get_token_name()`.
    pub fn get_token_name(&self) -> Option<String> {
        match self.parser_state {
            ParserState::MatchedTag => self.get_tag(),
            ParserState::TextNode => Some("#text".into()),
            ParserState::CdataNode => Some("#cdata-section".into()),
            ParserState::Comment => Some("#comment".into()),
            ParserState::Doctype => Some("html".into()),
            ParserState::PresumptuousTag => Some("#presumptuous-tag".into()),
            ParserState::FunkyComment => Some("#funky-comment".into()),
            ParserState::ProcessingInstruction => Some("#processing-instruction".into()),
            _ => None,
        }
    }

    /// `get_comment_type()`.
    pub fn get_comment_type(&self) -> Option<CommentType> {
        if self.parser_state != ParserState::Comment {
            return None;
        }
        self.comment_type
    }

    /// `get_full_comment_text()`.
    pub fn get_full_comment_text(&self) -> Option<String> {
        if self.parser_state == ParserState::FunkyComment {
            return Some(self.get_modifiable_text());
        }
        if self.parser_state != ParserState::Comment {
            return None;
        }
        match self.get_comment_type()? {
            CommentType::HtmlComment | CommentType::AbruptlyClosedComment => {
                Some(self.get_modifiable_text())
            }
            CommentType::CdataLookalike => Some(format!("[CDATA[{}]]", self.get_modifiable_text())),
            CommentType::PiNodeLookalike => Some(format!(
                "?{}{}?",
                self.get_tag().unwrap_or_default(),
                self.get_modifiable_text()
            )),
            CommentType::InvalidHtml => {
                let preceding = at(
                    self.html.as_bytes(),
                    self.text_starts_at.unwrap_or(0).wrapping_sub(1),
                );
                let start = if preceding == b'?' { "?" } else { "" };
                Some(format!("{start}{}", self.get_modifiable_text()))
            }
        }
    }

    /// `subdivide_text_appropriately()`.
    pub fn subdivide_text_appropriately(&mut self) -> bool {
        if self.parser_state != ParserState::TextNode {
            return false;
        }
        self.text_node_classification = TextNodeClassification::Generic;
        let html = self.html.as_bytes();
        let ts = self.text_starts_at.unwrap_or(0);
        let leading_nulls = strspn_max(html, b"\0", ts, self.text_length);
        if leading_nulls > 0 {
            self.token_length = Some(leading_nulls);
            self.text_length = leading_nulls;
            self.bytes_already_parsed = self.token_starts_at.unwrap_or(0) + leading_nulls;
            self.text_node_classification = TextNodeClassification::NullSequence;
            return true;
        }

        let mut at_ = ts;
        let end = ts + self.text_length;
        while at_ < end {
            let skipped = strspn_max(html, WS, at_, end - at_);
            at_ += skipped;
            if at_ < end && html[at_] == b'&'
                && let Some((replacement, matched)) =
                    decoder::read_character_reference_bytes(DecodeContext::Data, html, at_)
                    && strspn_max(replacement.as_bytes(), WS, 0, usize::MAX) == 1 {
                        at_ += matched;
                        continue;
                    }
            break;
        }

        if at_ > ts {
            let new_length = at_ - ts;
            self.text_length = new_length;
            self.token_length = Some(new_length);
            self.bytes_already_parsed = at_;
            self.text_node_classification = TextNodeClassification::Whitespace;
            return true;
        }
        false
    }

    /// The text node classification from the last `subdivide_text_appropriately()`.
    pub fn text_node_classification(&self) -> TextNodeClassification {
        self.text_node_classification
    }

    /// `get_modifiable_text()`.
    pub fn get_modifiable_text(&self) -> String {
        let enqueued = self.named_update("modifiable text");
        let has_enqueued_update = enqueued.is_some();
        if !has_enqueued_update && (self.text_starts_at.is_none() || self.text_length == 0) {
            return String::new();
        }
        let mut text = match enqueued {
            Some(u) => u.text.clone(),
            None => sub(
                &self.html,
                self.text_starts_at.unwrap_or(0),
                self.text_length,
            )
            .into_owned(),
        };

        if has_enqueued_update && self.parser_state == ParserState::ProcessingInstruction {
            let skip = strspn(text.as_bytes(), WS, 0);
            let end = text.len().saturating_sub(2);
            text = if skip <= end {
                sub(&text, skip, end - skip).into_owned()
            } else {
                String::new()
            };
        }

        let text = normalize_newlines(&text);

        if matches!(
            self.parser_state,
            ParserState::CdataNode
                | ParserState::Comment
                | ParserState::Doctype
                | ParserState::FunkyComment
                | ParserState::ProcessingInstruction
        ) {
            return text.replace('\0', "\u{FFFD}");
        }

        let tag_name = self.get_token_name();
        let tn = tag_name.as_deref().unwrap_or("");
        if matches!(
            tn,
            "SCRIPT" | "IFRAME" | "NOEMBED" | "NOFRAMES" | "STYLE" | "XMP"
        ) {
            return text.replace('\0', "\u{FFFD}");
        }

        let mut decoded = decoder::decode_text_node(&text);

        if decoded.starts_with('\n')
            && ((self.skip_newline_at.is_some()
                && self.skip_newline_at == self.token_starts_at
                && tn == "#text")
                || tn == "TEXTAREA")
        {
            decoded.remove(0);
        }

        if tn == "#text" && self.get_namespace() == Namespace::Html {
            decoded.replace('\0', "")
        } else {
            decoded.replace('\0', "\u{FFFD}")
        }
    }

    /// `set_modifiable_text()`.
    pub fn set_modifiable_text(&mut self, plaintext_content: &str) -> bool {
        let method = "WP_HTML_Tag_Processor::set_modifiable_text";
        if self.parser_state == ParserState::TextNode {
            let r = TextReplacement::new(
                self.text_starts_at.unwrap_or(0),
                self.text_length,
                escape_attribute_like(plaintext_content),
            );
            self.set_named_update("modifiable text", r);
            return true;
        }

        if self.parser_state == ParserState::Comment
            && self.comment_type == Some(CommentType::HtmlComment)
        {
            let b = plaintext_content.as_bytes();
            let closes = b.starts_with(b">")
                || b.starts_with(b"->")
                || plaintext_content.contains("-->")
                || plaintext_content.contains("--!>");
            if closes {
                doing_it_wrong(
                    method,
                    "Comment text cannot contain a comment closer.",
                    "7.1.0",
                );
                return false;
            }
            let r = TextReplacement::new(
                self.text_starts_at.unwrap_or(0),
                self.text_length,
                plaintext_content,
            );
            self.set_named_update("modifiable text", r);
            return true;
        }

        if self.parser_state == ParserState::ProcessingInstruction {
            if plaintext_content.contains('>') {
                doing_it_wrong(
                    method,
                    "Processing instruction data cannot contain \">\".",
                    "7.1.0",
                );
                return false;
            }
            if strspn(plaintext_content.as_bytes(), WS, 0) != 0 {
                doing_it_wrong(
                    method,
                    "Processing instruction data cannot start with whitespace. Try ltrim( $plaintext_content, \" \\t\\f\\r\\n\" ).",
                    "7.1.0",
                );
                return false;
            }
            let data_at = self.tag_name_starts_at.unwrap_or(0) + self.tag_name_length.unwrap_or(0);
            let end = self.token_starts_at.unwrap_or(0) + self.token_length.unwrap_or(0);
            let r = TextReplacement::new(
                data_at,
                end.saturating_sub(data_at),
                format!(" {plaintext_content}?>"),
            );
            self.set_named_update("modifiable text", r);
            return true;
        }

        if self.parser_state != ParserState::MatchedTag || self.get_namespace() != Namespace::Html {
            doing_it_wrong(
                method,
                "This token does not support setting modifiable text.",
                "7.1.0",
            );
            return false;
        }

        let tag = self.get_tag().unwrap_or_default();
        let ts = self.text_starts_at.unwrap_or(0);
        let tl = self.text_length;
        match tag.as_str() {
            "SCRIPT" => {
                match self.get_script_content_type() {
                    Some("javascript") | Some("json") => {
                        let r = TextReplacement::new(
                            ts,
                            tl,
                            escape_javascript_script_contents(plaintext_content),
                        );
                        self.set_named_update("modifiable text", r);
                        return true;
                    }
                    _ => {}
                }
                if stripos(plaintext_content, "<script").is_some()
                    || stripos(plaintext_content, "</script").is_some()
                {
                    doing_it_wrong(
                        method,
                        "SCRIPT text with an unrecognized content type cannot contain a SCRIPT tag. Apply the escaping appropriate for the content type.",
                        "7.1.0",
                    );
                    return false;
                }
                self.set_named_update(
                    "modifiable text",
                    TextReplacement::new(ts, tl, plaintext_content),
                );
                true
            }
            "IFRAME" | "NOEMBED" | "NOFRAMES" | "XMP" => {
                if stripos(plaintext_content, &format!("</{tag}")).is_some() {
                    doing_it_wrong(
                        method,
                        &format!("{tag} text cannot contain its own closing tag."),
                        "7.1.0",
                    );
                    return false;
                }
                self.set_named_update(
                    "modifiable text",
                    TextReplacement::new(ts, tl, plaintext_content),
                );
                true
            }
            "STYLE" => {
                let content =
                    replace_closing_tag_ci(plaintext_content, "style", |m| format!("\\3c\\2f{m}"));
                self.set_named_update("modifiable text", TextReplacement::new(ts, tl, content));
                true
            }
            "TEXTAREA" | "TITLE" => {
                let mut content =
                    replace_closing_tag_ci(plaintext_content, &tag, |m| format!("&lt;/{m}"));
                if tag == "TEXTAREA"
                    && matches!(content.as_bytes().first(), Some(b'\n') | Some(b'\r'))
                {
                    content = format!("\n{content}");
                }
                self.set_named_update("modifiable text", TextReplacement::new(ts, tl, content));
                true
            }
            _ => {
                doing_it_wrong(
                    method,
                    "Only the IFRAME, NOEMBED, NOFRAMES, SCRIPT, STYLE, TEXTAREA, TITLE, and XMP tags support setting modifiable text.",
                    "7.1.0",
                );
                false
            }
        }
    }

    fn get_script_content_type(&mut self) -> Option<&'static str> {
        if self.get_tag().as_deref() != Some("SCRIPT") || self.get_namespace() != Namespace::Html {
            return None;
        }
        let ty = self.get_attribute("type");
        let lang = self.get_attribute("language");
        match &ty {
            Some(AttributeValue::True) => return Some("javascript"),
            Some(AttributeValue::Str(s)) if s.is_empty() => return Some("javascript"),
            _ => {}
        }
        if ty.is_none() && matches!(&lang, None | Some(AttributeValue::True)) {
            return Some("javascript");
        }
        if ty.is_none() && matches!(&lang, Some(AttributeValue::Str(s)) if s.is_empty()) {
            return Some("javascript");
        }
        let type_string = match (&ty, &lang) {
            (Some(AttributeValue::Str(t)), _) => t
                .trim_matches(|c| matches!(c, ' ' | '\t' | '\x0c' | '\r' | '\n'))
                .to_string(),
            (_, Some(AttributeValue::Str(l))) => format!("text/{l}"),
            _ => "text/".to_string(),
        };
        match type_string.to_ascii_lowercase().as_str() {
            "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript" => Some("javascript"),
            "module" => Some("javascript"),
            "importmap" | "speculationrules" => Some("json"),
            "application/json" | "text/json" => Some("json"),
            _ => None,
        }
    }

    /// `set_attribute( $name, $value )` — `false` removes the attribute, `true` sets a boolean
    /// attribute, strings are escaped (URI attributes through `esc_url()`).
    pub fn set_attribute(&mut self, name: &str, value: impl Into<SetAttributeValue>) -> bool {
        self.set_attribute_impl(name, value.into(), None)
    }

    /// `set_attribute( $name, $value )` for a request: URI attributes (per the filtered
    /// `wp_kses_uri_attributes()`) are escaped with the filter-aware `esc_url()`
    /// ([`esc::esc_url_ctx`]), exactly like PHP. Prefer this over [`Self::set_attribute`]
    /// whenever a `Ctx` is at hand.
    pub fn set_attribute_ctx(&mut self, ctx: &rf_core::Ctx, name: &str, value: impl Into<SetAttributeValue>) -> bool {
        self.set_attribute_impl(name, value.into(), Some(ctx))
    }

    fn set_attribute_impl(&mut self, name: &str, value: SetAttributeValue, ctx: Option<&rf_core::Ctx>) -> bool {
        if self.parser_state != ParserState::MatchedTag || self.is_closing_tag == Some(true) {
            return false;
        }
        let name_bytes = name.as_bytes();
        if name_bytes.is_empty()
            || name_bytes.iter().any(|c| b"\"'>&</ =".contains(c))
            || name_bytes.iter().any(|&c| c < 0x20)
            || esc::wp_has_noncharacters(name)
        {
            doing_it_wrong(
                "WP_HTML_Tag_Processor::set_attribute",
                "Invalid attribute name.",
                "6.2.0",
            );
            return false;
        }

        let updated_attribute = match value {
            SetAttributeValue::Bool(false) => return self.remove_attribute(name),
            SetAttributeValue::Bool(true) => name.to_string(),
            SetAttributeValue::Str(value) => {
                let comparable_name = name.to_ascii_lowercase();
                let is_uri = match ctx {
                    Some(c) => esc::is_uri_attribute_ctx(c, &comparable_name),
                    None => esc::is_uri_attribute(&comparable_name),
                };
                let escaped = if is_uri {
                    match ctx {
                        Some(c) => esc::esc_url_ctx(c, &value),
                        None => esc::tag_processor_esc_url(&value),
                    }
                } else {
                    escape_attribute_like(&value)
                };
                if escaped.is_empty() && !value.is_empty() {
                    return false;
                }
                format!("{name}=\"{escaped}\"")
            }
        };

        let comparable_name = name.to_ascii_lowercase();
        if let Some(existing) = self.attributes.get(&comparable_name) {
            let r = TextReplacement::new(existing.start, existing.length, updated_attribute);
            self.set_named_update(&comparable_name, r);
        } else {
            let at_ = self.tag_name_starts_at.unwrap_or(0) + self.tag_name_length.unwrap_or(0);
            let r = TextReplacement::new(at_, 0, format!(" {updated_attribute}"));
            self.set_named_update(&comparable_name, r);
        }

        if comparable_name == "class" && !self.classname_updates.is_empty() {
            self.classname_updates.clear();
        }
        true
    }

    /// `remove_attribute()`.
    pub fn remove_attribute(&mut self, name: &str) -> bool {
        if self.parser_state != ParserState::MatchedTag || self.is_closing_tag == Some(true) {
            return false;
        }
        let name = name.to_ascii_lowercase();
        if name == "class" && !self.classname_updates.is_empty() {
            self.classname_updates.clear();
        }
        let Some(attr) = self.attributes.get(&name).cloned() else {
            if let Some(pos) = self
                .lexical_updates
                .iter()
                .position(|u| u.name.as_deref() == Some(name.as_str()))
            {
                self.lexical_updates.remove(pos);
            }
            return false;
        };
        self.set_named_update(&name, TextReplacement::new(attr.start, attr.length, ""));
        let dups: Vec<Span> = self
            .duplicate_attributes
            .as_ref()
            .and_then(|d| d.get(&name))
            .cloned()
            .unwrap_or_default();
        for d in dups {
            self.lexical_updates.push(LexicalUpdate {
                name: None,
                r: TextReplacement::new(d.start, d.length, ""),
            });
        }
        true
    }

    /// `add_class()`.
    pub fn add_class(&mut self, class_name: &str) -> bool {
        self.update_class(class_name, true)
    }

    /// `remove_class()`.
    pub fn remove_class(&mut self, class_name: &str) -> bool {
        self.update_class(class_name, false)
    }

    fn update_class(&mut self, class_name: &str, add: bool) -> bool {
        if self.parser_state != ParserState::MatchedTag || self.is_closing_tag == Some(true) {
            return false;
        }
        if self.compat_mode != CompatMode::Quirks {
            self.classname_updates.insert(class_name.to_string(), add);
            return true;
        }
        if let Some((_, v)) = self
            .classname_updates
            .iter_mut()
            .find(|(k, _)| k.len() == class_name.len() && k.eq_ignore_ascii_case(class_name))
        {
            *v = add;
            return true;
        }
        self.classname_updates.insert(class_name.to_string(), add);
        true
    }

    /// `get_updated_html()` — applies all pending updates and returns the document.
    pub fn get_updated_html(&mut self) -> String {
        if self.classname_updates.is_empty() && self.lexical_updates.is_empty() {
            return self.html.clone();
        }
        let before_current_tag = self.token_starts_at.unwrap_or(0);
        self.class_name_updates_to_attributes_updates();
        let shift = self.apply_attributes_updates(before_current_tag);
        let before_current_tag = (before_current_tag as isize + shift).max(0) as usize;
        self.bytes_already_parsed = before_current_tag;
        self.base_class_next_token();
        self.html.clone()
    }

    fn parse_query(&mut self, query: Option<TagQuery>) {
        self.sought_tag_name = None;
        self.sought_class_name = None;
        self.sought_match_offset = 1;
        self.stop_on_tag_closers = false;
        let Some(q) = query else {
            return;
        };
        self.sought_tag_name = q.tag_name;
        self.sought_class_name = q.class_name;
        if let Some(n) = q.match_offset
            && n > 0 {
                self.sought_match_offset = n;
            }
        self.stop_on_tag_closers = q.visit_closers;
    }

    fn matches(&mut self) -> bool {
        if self.is_closing_tag == Some(true) && !self.stop_on_tag_closers {
            return false;
        }
        if let Some(sought) = &self.sought_tag_name {
            let tag_name = self.get_tag().unwrap_or_default();
            if sought.len() != tag_name.len() || !tag_name.eq_ignore_ascii_case(sought) {
                return false;
            }
        }
        if let Some(class) = self.sought_class_name.clone()
            && self.has_class(&class) != Some(true) {
                return false;
            }
        true
    }

    /// `get_doctype_info()`.
    pub fn get_doctype_info(&self) -> Option<DoctypeInfo> {
        if self.parser_state != ParserState::Doctype {
            return None;
        }
        DoctypeInfo::from_doctype_token(&sub(
            &self.html,
            self.token_starts_at.unwrap_or(0),
            self.token_length.unwrap_or(0),
        ))
    }

    /// Byte span of the current token (`token_starts_at`, `token_length`).
    pub fn current_token_span(&self) -> Option<Span> {
        Some(Span::new(self.token_starts_at?, self.token_length?))
    }
}

impl std::fmt::Display for TagProcessor {
    /// `__toString()` shows the document with pending updates applied (without moving the cursor).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut c = self.clone();
        f.write_str(&c.get_updated_html())
    }
}

/// Whether PHP would convert this array key to an integer key.
pub(crate) fn is_php_int_key(k: &str) -> bool {
    let digits = k.strip_prefix('-').unwrap_or(k);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if digits.len() > 1 && digits.starts_with('0') || k == "-0" {
        return false;
    }
    k.parse::<i64>().is_ok()
}

#[inline]
fn at_byte(h: &[u8], i: usize) -> u8 {
    at(h, i)
}

/// `preg_replace_callback( '~</(?P<TAG_NAME>tag)~i', … )`.
fn replace_closing_tag_ci(content: &str, tag: &str, f: impl Fn(&str) -> String) -> String {
    let b = content.as_bytes();
    let t = tag.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut i = 0;
    let mut last = 0;
    while i + 2 + t.len() <= b.len() {
        if b[i] == b'<' && b[i + 1] == b'/' && b[i + 2..i + 2 + t.len()].eq_ignore_ascii_case(t) {
            out.push_str(&content[last..i]);
            out.push_str(&f(&content[i + 2..i + 2 + t.len()]));
            i += 2 + t.len();
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&content[last..]);
    out
}

/// `WP_HTML_Tag_Processor::escape_javascript_script_contents()`.
pub fn escape_javascript_script_contents(sourcecode: &str) -> String {
    let b = sourcecode.as_bytes();
    let end = b.len();
    let mut at_ = 0;
    let mut was_at = 0;
    let mut escaped = String::new();
    while at_ < end {
        let Some(tag_at) = strpos(b, b"<", at_) else {
            break;
        };
        let mut tag_name_at = tag_at + 1;
        let has_closing_slash = tag_name_at < end && b[tag_name_at] == b'/';
        if has_closing_slash {
            tag_name_at += 1;
        }
        if !(tag_name_at + 6 <= end
            && b[tag_name_at..tag_name_at + 6].eq_ignore_ascii_case(b"script"))
        {
            at_ = tag_at + 1;
            continue;
        }
        if strspn_max(b, b" \t\x0c\r\n/>", tag_name_at + 6, 1) != 1 {
            at_ = tag_name_at + 6;
            continue;
        }
        escaped.push_str(&sourcecode[was_at..tag_name_at]);
        escaped.push_str(if b[tag_name_at] == b's' {
            "\\u0073"
        } else {
            "\\u0053"
        });
        was_at = tag_name_at + 1;
        at_ = tag_name_at + 7;
    }
    if escaped.is_empty() {
        return sourcecode.to_string();
    }
    if was_at < end {
        escaped.push_str(&sourcecode[was_at..]);
    }
    escaped
}

/// Tag-name casing for foreign content (`get_qualified_tag_name()` logic).
pub fn qualified_tag_name(tag_name: &str, ns: Namespace) -> Option<String> {
    if ns == Namespace::Html {
        return Some(tag_name.to_string());
    }
    let lower = tag_name.to_ascii_lowercase();
    if ns == Namespace::Math {
        return Some(lower);
    }
    let fixed = match lower.as_str() {
        "altglyph" => "altGlyph",
        "altglyphdef" => "altGlyphDef",
        "altglyphitem" => "altGlyphItem",
        "animatecolor" => "animateColor",
        "animatemotion" => "animateMotion",
        "animatetransform" => "animateTransform",
        "clippath" => "clipPath",
        "feblend" => "feBlend",
        "fecolormatrix" => "feColorMatrix",
        "fecomponenttransfer" => "feComponentTransfer",
        "fecomposite" => "feComposite",
        "feconvolvematrix" => "feConvolveMatrix",
        "fediffuselighting" => "feDiffuseLighting",
        "fedisplacementmap" => "feDisplacementMap",
        "fedistantlight" => "feDistantLight",
        "fedropshadow" => "feDropShadow",
        "feflood" => "feFlood",
        "fefunca" => "feFuncA",
        "fefuncb" => "feFuncB",
        "fefuncg" => "feFuncG",
        "fefuncr" => "feFuncR",
        "fegaussianblur" => "feGaussianBlur",
        "feimage" => "feImage",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "femorphology" => "feMorphology",
        "feoffset" => "feOffset",
        "fepointlight" => "fePointLight",
        "fespecularlighting" => "feSpecularLighting",
        "fespotlight" => "feSpotLight",
        "fetile" => "feTile",
        "feturbulence" => "feTurbulence",
        "foreignobject" => "foreignObject",
        "glyphref" => "glyphRef",
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "textpath" => "textPath",
        _ => return Some(lower),
    };
    Some(fixed.to_string())
}

/// Attribute-name casing for foreign content (`get_qualified_attribute_name()` logic).
pub fn qualified_attribute_name(attribute_name: &str, ns: Namespace) -> String {
    let lower = attribute_name.to_ascii_lowercase();
    if ns == Namespace::Math && lower == "definitionurl" {
        return "definitionURL".into();
    }
    if ns == Namespace::Svg {
        let fixed = match lower.as_str() {
            "attributename" => Some("attributeName"),
            "attributetype" => Some("attributeType"),
            "basefrequency" => Some("baseFrequency"),
            "baseprofile" => Some("baseProfile"),
            "calcmode" => Some("calcMode"),
            "clippathunits" => Some("clipPathUnits"),
            "diffuseconstant" => Some("diffuseConstant"),
            "edgemode" => Some("edgeMode"),
            "filterunits" => Some("filterUnits"),
            "glyphref" => Some("glyphRef"),
            "gradienttransform" => Some("gradientTransform"),
            "gradientunits" => Some("gradientUnits"),
            "kernelmatrix" => Some("kernelMatrix"),
            "kernelunitlength" => Some("kernelUnitLength"),
            "keypoints" => Some("keyPoints"),
            "keysplines" => Some("keySplines"),
            "keytimes" => Some("keyTimes"),
            "lengthadjust" => Some("lengthAdjust"),
            "limitingconeangle" => Some("limitingConeAngle"),
            "markerheight" => Some("markerHeight"),
            "markerunits" => Some("markerUnits"),
            "markerwidth" => Some("markerWidth"),
            "maskcontentunits" => Some("maskContentUnits"),
            "maskunits" => Some("maskUnits"),
            "numoctaves" => Some("numOctaves"),
            "pathlength" => Some("pathLength"),
            "patterncontentunits" => Some("patternContentUnits"),
            "patterntransform" => Some("patternTransform"),
            "patternunits" => Some("patternUnits"),
            "pointsatx" => Some("pointsAtX"),
            "pointsaty" => Some("pointsAtY"),
            "pointsatz" => Some("pointsAtZ"),
            "preservealpha" => Some("preserveAlpha"),
            "preserveaspectratio" => Some("preserveAspectRatio"),
            "primitiveunits" => Some("primitiveUnits"),
            "refx" => Some("refX"),
            "refy" => Some("refY"),
            "repeatcount" => Some("repeatCount"),
            "repeatdur" => Some("repeatDur"),
            "requiredextensions" => Some("requiredExtensions"),
            "requiredfeatures" => Some("requiredFeatures"),
            "specularconstant" => Some("specularConstant"),
            "specularexponent" => Some("specularExponent"),
            "spreadmethod" => Some("spreadMethod"),
            "startoffset" => Some("startOffset"),
            "stddeviation" => Some("stdDeviation"),
            "stitchtiles" => Some("stitchTiles"),
            "surfacescale" => Some("surfaceScale"),
            "systemlanguage" => Some("systemLanguage"),
            "tablevalues" => Some("tableValues"),
            "targetx" => Some("targetX"),
            "targety" => Some("targetY"),
            "textlength" => Some("textLength"),
            "viewbox" => Some("viewBox"),
            "viewtarget" => Some("viewTarget"),
            "xchannelselector" => Some("xChannelSelector"),
            "ychannelselector" => Some("yChannelSelector"),
            "zoomandpan" => Some("zoomAndPan"),
            _ => None,
        };
        if let Some(f) = fixed {
            return f.into();
        }
    }
    if ns != Namespace::Html {
        let fixed = match lower.as_str() {
            "xlink:actuate" => Some("xlink actuate"),
            "xlink:arcrole" => Some("xlink arcrole"),
            "xlink:href" => Some("xlink href"),
            "xlink:role" => Some("xlink role"),
            "xlink:show" => Some("xlink show"),
            "xlink:title" => Some("xlink title"),
            "xlink:type" => Some("xlink type"),
            "xml:lang" => Some("xml lang"),
            "xml:space" => Some("xml space"),
            "xmlns" => Some("xmlns"),
            "xmlns:xlink" => Some("xmlns xlink"),
            _ => None,
        };
        if let Some(f) = fixed {
            return f.into();
        }
    }
    attribute_name.to_string()
}
