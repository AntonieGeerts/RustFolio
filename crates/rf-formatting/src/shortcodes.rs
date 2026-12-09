//! A port of `wp-includes/shortcodes.php`: the Shortcode API.
//!
//! WordPress keeps `$shortcode_tags` in a global; RustFolio has a boot-time
//! [`ShortcodeRegistry`] (filled by each crate's `register()`, e.g. rf-media's
//! `[gallery]`/`[caption]`) that is copied into per-request state the first time a
//! request touches shortcodes. [`add_shortcode`]/[`remove_shortcode`] change only the
//! current request.
//!
//! The PCRE pattern of `get_shortcode_regex()` (back-references, possessive
//! quantifiers) is implemented by a hand-written matcher with identical semantics.

use crate::lazy_re;
use crate::preg;
use crate::util::vstr;
use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, apply_filters_str, has_filter, remove_filter};
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

/// A shortcode callback: `( $attr, $content, $tag ) → string`. `content` is `Some("")`
/// for self-closing shortcodes, exactly like the PHP callback's `$content` argument.
pub type ShortcodeCallback =
    Arc<dyn Fn(&Ctx, &ShortcodeAttrs, Option<&str>, &str) -> String + Send + Sync>;

/// Shortcode attributes as returned by `shortcode_parse_atts()`: named attributes
/// (lower-cased names) and positional ones (keys `"0"`, `"1"`, ...), in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcodeAttrs {
    entries: IndexMap<String, String>,
    next_index: i64,
}

fn php_int_key(k: &str) -> Option<i64> {
    if k == "0" {
        return Some(0);
    }
    let digits = k.strip_prefix('-').unwrap_or(k);
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    k.parse().ok()
}

impl ShortcodeAttrs {
    pub fn new() -> Self {
        Self::default()
    }
    /// `$atts[ $name ] = $value`.
    pub fn insert(&mut self, name: &str, value: impl Into<String>) {
        if let Some(i) = php_int_key(name)
            && i >= self.next_index
        {
            self.next_index = i + 1;
        }
        self.entries.insert(name.to_string(), value.into());
    }
    /// `$atts[] = $value`.
    pub fn push(&mut self, value: impl Into<String>) {
        let k = self.next_index.to_string();
        self.next_index += 1;
        self.entries.insert(k, value.into());
    }
    /// `$atts[ $name ]`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries.get(name).map(String::as_str)
    }
    /// `$atts[ $i ]` for positional attributes.
    pub fn positional(&self, i: usize) -> Option<&str> {
        self.get(&i.to_string())
    }
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
    /// `$atts[ $name ] = ...` for mutation through filters.
    pub fn entries_mut(&mut self) -> &mut IndexMap<String, String> {
        &mut self.entries
    }
    /// The attributes as a PHP array value (an object; empty → `[]`).
    pub fn to_value(&self) -> Value {
        if self.entries.is_empty() {
            return Value::Array(vec![]);
        }
        Value::Object(
            self.entries
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        )
    }
    /// Build from a PHP array value (as returned by filters).
    pub fn from_value(v: &Value) -> ShortcodeAttrs {
        let mut a = ShortcodeAttrs::new();
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    a.insert(k, vstr(v));
                }
            }
            Value::Array(l) => {
                for v in l {
                    a.push(vstr(v));
                }
            }
            _ => {}
        }
        a
    }
}

/// Boot-time shortcode registry (`$shortcode_tags` defaults). Crates register their
/// shortcodes here from `register()`.
#[derive(Default, Clone)]
pub struct ShortcodeRegistry {
    pub tags: IndexMap<String, ShortcodeCallback>,
}

impl ShortcodeRegistry {
    /// `add_shortcode()` at boot. Invalid names are ignored (WordPress `_doing_it_wrong`).
    pub fn add<F>(&mut self, tag: &str, f: F)
    where
        F: Fn(&Ctx, &ShortcodeAttrs, Option<&str>, &str) -> String + Send + Sync + 'static,
    {
        if valid_shortcode_name(tag) {
            self.tags.insert(tag.to_string(), Arc::new(f));
        } else {
            tracing::warn!("add_shortcode: invalid shortcode name {tag:?}");
        }
    }
    /// `remove_shortcode()` at boot.
    pub fn remove(&mut self, tag: &str) {
        self.tags.shift_remove(tag);
    }
}

/// Register a boot-time shortcode on an [`AppBuilder`].
pub fn register_shortcode<F>(b: &mut AppBuilder, tag: &str, f: F)
where
    F: Fn(&Ctx, &ShortcodeAttrs, Option<&str>, &str) -> String + Send + Sync + 'static,
{
    b.registry::<ShortcodeRegistry>().add(tag, f);
}

/// Per-request `$shortcode_tags`.
#[derive(Default)]
struct ShortcodeState {
    init: bool,
    tags: IndexMap<String, ShortcodeCallback>,
}

fn with_state<T>(ctx: &Ctx, f: impl FnOnce(&mut IndexMap<String, ShortcodeCallback>) -> T) -> T {
    let st = ctx.st::<ShortcodeState>();
    let mut st = st.borrow_mut();
    if !st.init {
        st.init = true;
        if let Some(reg) = ctx.reg::<ShortcodeRegistry>() {
            st.tags = reg.tags.clone();
        }
    }
    f(&mut st.tags)
}

/// The registered shortcode names in registration order (`array_keys( $shortcode_tags )`).
pub fn shortcode_tag_names(ctx: &Ctx) -> Vec<String> {
    with_state(ctx, |t| t.keys().cloned().collect())
}

fn get_callback(ctx: &Ctx, tag: &str) -> Option<ShortcodeCallback> {
    with_state(ctx, |t| t.get(tag).cloned())
}

fn valid_shortcode_name(tag: &str) -> bool {
    !crate::phpfn::trim(tag).is_empty()
        && !tag
            .bytes()
            .any(|c| matches!(c, b'<' | b'>' | b'&' | b'/' | b'[' | b']' | b'=' | 0..=0x20))
}

/// `add_shortcode( $tag, $callback )` for the current request.
pub fn add_shortcode<F>(ctx: &Ctx, tag: &str, f: F)
where
    F: Fn(&Ctx, &ShortcodeAttrs, Option<&str>, &str) -> String + Send + Sync + 'static,
{
    add_shortcode_arc(ctx, tag, Arc::new(f));
}

/// `add_shortcode()` with a shared callback.
pub fn add_shortcode_arc(ctx: &Ctx, tag: &str, cb: ShortcodeCallback) {
    if !valid_shortcode_name(tag) {
        tracing::warn!("add_shortcode: invalid shortcode name {tag:?}");
        return;
    }
    with_state(ctx, |t| {
        t.insert(tag.to_string(), cb);
    });
}

/// `remove_shortcode( $tag )`.
pub fn remove_shortcode(ctx: &Ctx, tag: &str) {
    with_state(ctx, |t| {
        t.shift_remove(tag);
    });
}

/// `remove_all_shortcodes()`.
pub fn remove_all_shortcodes(ctx: &Ctx) {
    with_state(ctx, |t| t.clear());
}

/// `shortcode_exists( $tag )`.
pub fn shortcode_exists(ctx: &Ctx, tag: &str) -> bool {
    with_state(ctx, |t| t.contains_key(tag))
}

/// The `$shortcode_tags` table: tag → callback, in registration order.
pub type ShortcodeTags = IndexMap<String, ShortcodeCallback>;

/// `$shortcode_tags[ $tag ]`: the callback registered for `tag`, if any.
pub fn get_shortcode_callback(ctx: &Ctx, tag: &str) -> Option<ShortcodeCallback> {
    get_callback(ctx, tag)
}

/// A copy of the whole `$shortcode_tags` table (PHP `$orig = $shortcode_tags;`).
pub fn get_shortcode_tags(ctx: &Ctx) -> ShortcodeTags {
    with_state(ctx, |t| t.clone())
}

/// `$shortcode_tags = $tags;`: replaces the whole table for the current request (no name
/// validation, like assigning the PHP global).
pub fn set_shortcode_tags(ctx: &Ctx, tags: ShortcodeTags) {
    with_state(ctx, |t| *t = tags);
}

/// Replaces the table and returns the previous one, for the save/restore idiom of
/// `WP_Embed::run_shortcode()`:
/// ```ignore
/// let orig = replace_shortcode_tags(ctx, ShortcodeTags::new()); // remove_all_shortcodes()
/// add_shortcode(ctx, "embed", ...);
/// let out = do_shortcode(ctx, content, true);
/// set_shortcode_tags(ctx, orig);
/// ```
pub fn replace_shortcode_tags(ctx: &Ctx, tags: ShortcodeTags) -> ShortcodeTags {
    with_state(ctx, |t| std::mem::replace(t, tags))
}

/// One match of the shortcode regex (the `$m` array of `do_shortcode_tag()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcodeMatch {
    /// `$m[0]`: the whole match.
    pub full: String,
    /// `$m[1]`: `[` for escaped shortcodes (`[[tag]]`), else empty.
    pub open_escape: String,
    /// `$m[2]`: the shortcode name.
    pub tag: String,
    /// `$m[3]`: the raw attribute string.
    pub attrs: String,
    /// `$m[4]`: `/` for self-closing shortcodes.
    pub self_closing: String,
    /// `$m[5]`: enclosed content, `None` when there is no closing tag.
    pub content: Option<String>,
    /// `$m[6]`: `]` for escaped shortcodes, else empty.
    pub close_escape: String,
    /// Byte range of the match.
    pub start: usize,
    pub end: usize,
}

impl ShortcodeMatch {
    /// `$m` as a PHP array value (as passed to `pre_do_shortcode_tag` / `do_shortcode_tag`).
    pub fn to_value(&self) -> Value {
        json!([
            self.full,
            self.open_escape,
            self.tag,
            self.attrs,
            self.self_closing,
            self.content.clone().unwrap_or_default(),
            self.close_escape
        ])
    }
}

/// Try to match `get_shortcode_regex( $tagnames )` at byte offset `p` (which must be `[`).
pub fn match_shortcode_at(text: &str, p: usize, tagnames: &[String]) -> Option<ShortcodeMatch> {
    let b = text.as_bytes();
    if b.get(p) != Some(&b'[') {
        return None;
    }
    let esc = b.get(p + 1) == Some(&b'[');
    let name_at = p + 1 + esc as usize;
    for tag in tagnames {
        let t = tag.as_bytes();
        if t.is_empty() || !b[name_at.min(b.len())..].starts_with(t) {
            continue;
        }
        let k = name_at + t.len();
        if b.get(k)
            .is_some_and(|&c| crate::phpfn::is_word(c) || c == b'-')
        {
            continue;
        }
        // group 3 runs to the first `]`; a `/` right before it makes the tag self-closing.
        let Some(r) = b[k..].iter().position(|&c| c == b']').map(|i| k + i) else {
            continue;
        };
        let (attrs_end, self_closing) = if r > k && b[r - 1] == b'/' {
            (r - 1, true)
        } else {
            (r, false)
        };
        let mut end = r + 1;
        let mut content = None;
        if !self_closing {
            let closing = format!("[/{tag}]");
            if let Some(off) = text[end..].find(&closing) {
                content = Some(text[end..end + off].to_string());
                end = end + off + closing.len();
            }
        }
        let close_esc = b.get(end) == Some(&b']');
        if close_esc {
            end += 1;
        }
        return Some(ShortcodeMatch {
            full: text[p..end].to_string(),
            open_escape: if esc { "[".into() } else { String::new() },
            tag: tag.clone(),
            attrs: text[k..attrs_end].to_string(),
            self_closing: if self_closing {
                "/".into()
            } else {
                String::new()
            },
            content,
            close_escape: if close_esc { "]".into() } else { String::new() },
            start: p,
            end,
        });
    }
    None
}

/// All non-overlapping matches of the shortcode regex in `text` (`preg_match_all`).
pub fn find_shortcodes(text: &str, tagnames: &[String]) -> Vec<ShortcodeMatch> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'['
            && let Some(m) = match_shortcode_at(text, i, tagnames)
        {
            i = m.end;
            out.push(m);
            continue;
        }
        i += 1;
    }
    out
}

/// `preg_replace_callback( "/$pattern/", $cb, $text )` for the shortcode regex.
/// Returns the new text and the number of replacements.
pub fn replace_shortcodes(
    text: &str,
    tagnames: &[String],
    mut cb: impl FnMut(&ShortcodeMatch) -> String,
) -> (String, usize) {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'['
            && let Some(m) = match_shortcode_at(text, i, tagnames)
        {
            out.push_str(&text[last..i]);
            out.push_str(&cb(&m));
            n += 1;
            i = m.end;
            last = i;
            continue;
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    (out, n)
}

/// `get_shortcode_regex( $tagnames )`: the PCRE pattern string, for API parity
/// (use [`find_shortcodes`] / [`match_shortcode_at`] to match).
pub fn get_shortcode_regex(ctx: &Ctx, tagnames: Option<&[String]>) -> String {
    let names = match tagnames {
        Some(t) if !t.is_empty() => t.to_vec(),
        _ => shortcode_tag_names(ctx),
    };
    let tagregexp = names
        .iter()
        .map(|t| preg_quote(t, None))
        .collect::<Vec<_>>()
        .join("|");
    format!(
        "\\[(\\[?)({tagregexp})(?![\\w-])([^\\]\\/]*(?:\\/(?!\\])[^\\]\\/]*)*?)(?:(\\/)\\]|\\](?:([^\\[]*+(?:\\[(?!\\/\\2\\])[^\\[]*+)*+)\\[\\/\\2\\])?)(\\]?)"
    )
}

/// PHP `preg_quote( $s, $delimiter )`.
pub fn preg_quote(s: &str, delimiter: Option<char>) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if ".\\+*?[^]$(){}=!<>|:-#/".contains(c) && (c != '/' || delimiter == Some('/'))
            || Some(c) == delimiter
        {
            out.push('\\');
            out.push(c);
        } else if c == '\0' {
            out.push_str("\\000");
        } else {
            out.push(c);
        }
    }
    out
}

/// Names after `[` (`preg_match_all( '@\[([^<>&/\[\]\x00-\x20=]++)@' )`).
fn names_in_content(content: &str) -> Vec<String> {
    let b = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let s = i + 1;
            let mut j = s;
            while j < b.len()
                && !matches!(
                    b[j],
                    b'<' | b'>' | b'&' | b'/' | b'[' | b']' | b'=' | 0..=0x20
                )
            {
                j += 1;
            }
            if j > s {
                out.push(preg::to_string(b[s..j].to_vec()));
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// `has_shortcode( $content, $tag )`.
pub fn has_shortcode(ctx: &Ctx, content: &str, tag: &str) -> bool {
    if !content.contains('[') {
        return false;
    }
    if shortcode_exists(ctx, tag) {
        let names = shortcode_tag_names(ctx);
        for m in find_shortcodes(content, &names) {
            if m.tag == tag {
                return true;
            }
            if let Some(c) = &m.content
                && !c.is_empty()
                && c != "0"
                && has_shortcode(ctx, c, tag)
            {
                return true;
            }
        }
    }
    false
}

/// `get_shortcode_tags_in_content( $content )`.
pub fn get_shortcode_tags_in_content(ctx: &Ctx, content: &str) -> Vec<String> {
    if !content.contains('[') {
        return Vec::new();
    }
    let names = shortcode_tag_names(ctx);
    let mut tags = Vec::new();
    for m in find_shortcodes(content, &names) {
        tags.push(m.tag.clone());
        if let Some(c) = &m.content
            && !c.is_empty()
            && c != "0"
        {
            tags.extend(get_shortcode_tags_in_content(ctx, c));
        }
    }
    tags
}

/// `apply_shortcodes( $content, $ignore_html )`.
pub fn apply_shortcodes(ctx: &Ctx, content: &str, ignore_html: bool) -> String {
    do_shortcode(ctx, content, ignore_html)
}

/// `do_shortcode( $content, $ignore_html )`.
pub fn do_shortcode(ctx: &Ctx, content: &str, ignore_html: bool) -> String {
    if !content.contains('[') {
        return content.to_string();
    }
    let all = shortcode_tag_names(ctx);
    if all.is_empty() {
        return content.to_string();
    }
    let found = names_in_content(content);
    let tagnames: Vec<String> = all.into_iter().filter(|t| found.contains(t)).collect();
    if tagnames.is_empty() {
        return content.to_string();
    }
    let has = ctx
        .hooks
        .borrow()
        .has_filter(
            "wp_get_attachment_image_context",
            Some("_filter_do_shortcode_context"),
        )
        .is_some();
    let mut filter_added = false;
    if !has {
        add_filter(
            ctx,
            "wp_get_attachment_image_context",
            "_filter_do_shortcode_context",
            10,
            |_, _, _| json!("do_shortcode"),
        );
        filter_added = true;
    }
    let content = do_shortcodes_in_html_tags(ctx, content, ignore_html, &tagnames);
    let (content, _) = replace_shortcodes(&content, &tagnames, |m| do_shortcode_tag(ctx, m));
    let content = unescape_invalid_shortcodes(&content);
    if filter_added {
        remove_filter(
            ctx,
            "wp_get_attachment_image_context",
            "_filter_do_shortcode_context",
            None,
        );
    }
    content
}

/// `_filter_do_shortcode_context()`.
pub fn _filter_do_shortcode_context() -> &'static str {
    "do_shortcode"
}

/// `do_shortcode_tag( $m )`: runs one shortcode callback.
pub fn do_shortcode_tag(ctx: &Ctx, m: &ShortcodeMatch) -> String {
    if m.open_escape == "[" && m.close_escape == "]" {
        return m.full[1..m.full.len() - 1].to_string();
    }
    let attr = shortcode_parse_atts(&m.attrs);
    let Some(cb) = get_callback(ctx, &m.tag) else {
        tracing::warn!(
            "Attempting to parse a shortcode without a valid callback: {}",
            m.tag
        );
        return m.full.clone();
    };
    if has_filter(ctx, "pre_do_shortcode_tag") {
        let r = apply_filters(
            ctx,
            "pre_do_shortcode_tag",
            Value::Bool(false),
            &[json!(m.tag), attr.to_value(), m.to_value()],
        );
        if r != Value::Bool(false) {
            return vstr(&r);
        }
    }
    let content = m.content.clone().unwrap_or_default();
    let output = format!(
        "{}{}{}",
        m.open_escape,
        cb(ctx, &attr, Some(&content), &m.tag),
        m.close_escape
    );
    apply_filters_str(
        ctx,
        "do_shortcode_tag",
        output,
        &[json!(m.tag), attr.to_value(), m.to_value()],
    )
}

/// `do_shortcodes_in_html_tags( $content, $ignore_html, $tagnames )`: processes
/// shortcodes inside HTML attributes and escapes `[`/`]` in elements.
pub fn do_shortcodes_in_html_tags(
    ctx: &Ctx,
    content: &str,
    ignore_html: bool,
    tagnames: &[String],
) -> String {
    let content = crate::phpfn::strtr(content, &[("&#91;", "&#091;"), ("&#93;", "&#093;")]);
    let trans: [(&str, &str); 2] = [("[", "&#91;"), ("]", "&#93;")];
    let mut textarr = crate::autop::wp_html_split(&content);
    lazy_re!(RE_UNFILTERED, r"^<\s*\[\[?[^\[\]]+\]");
    for element in textarr.iter_mut() {
        if element.is_empty() || !element.starts_with('<') {
            continue;
        }
        let noopen = !element.contains('[');
        let noclose = !element.contains(']');
        if noopen || noclose {
            if noopen ^ noclose {
                *element = crate::phpfn::strtr(element, &trans);
            }
            continue;
        }
        if ignore_html || element.starts_with("<!--") || element.starts_with("<![CDATA[") {
            *element = crate::phpfn::strtr(element, &trans);
            continue;
        }
        let Some(mut attributes) = crate::kses::wp_kses_attr_parse(element) else {
            if RE_UNFILTERED.is_match(element.as_bytes()) {
                *element = replace_shortcodes(element, tagnames, |m| do_shortcode_tag(ctx, m)).0;
            }
            *element = crate::phpfn::strtr(element, &trans);
            continue;
        };
        let front = attributes.remove(0);
        let back = attributes.pop().unwrap_or_default();
        let elname: String = {
            let fb = front.as_bytes();
            let s = fb
                .iter()
                .position(|c| c.is_ascii_alphanumeric())
                .unwrap_or(fb.len());
            let e = fb[s..]
                .iter()
                .position(|c| !c.is_ascii_alphanumeric())
                .map(|i| s + i)
                .unwrap_or(fb.len());
            front[s..e].to_string()
        };
        for attr in attributes.iter_mut() {
            let (Some(open), Some(_close)) = (attr.find('['), attr.find(']')) else {
                continue;
            };
            let double = attr.find('"');
            let single = attr.find('\'');
            if single.is_none_or(|s| open < s) && double.is_none_or(|d| open < d) {
                *attr = replace_shortcodes(attr, tagnames, |m| do_shortcode_tag(ctx, m)).0;
            } else {
                let (new_attr, count) =
                    replace_shortcodes(attr, tagnames, |m| do_shortcode_tag(ctx, m));
                if count > 0 {
                    let new_attr = crate::kses::wp_kses_one_attr(ctx, &new_attr, &elname);
                    if !crate::phpfn::trim(&new_attr).is_empty() {
                        *attr = new_attr;
                    }
                }
            }
        }
        let joined = format!("{front}{}{back}", attributes.concat());
        *element = crate::phpfn::strtr(&joined, &trans);
    }
    textarr.concat()
}

/// `unescape_invalid_shortcodes( $content )`.
pub fn unescape_invalid_shortcodes(content: &str) -> String {
    crate::phpfn::strtr(content, &[("&#91;", "["), ("&#93;", "]")])
}

/// `get_shortcode_atts_regex()`: the PCRE pattern string.
pub fn get_shortcode_atts_regex() -> &'static str {
    r#"/([\w-]+)\s*=\s*"([^"]*)"(?:\s|$)|([\w-]+)\s*=\s*'([^']*)'(?:\s|$)|([\w-]+)\s*=\s*([^\s'"]+)(?:\s|$)|"([^"]*)"(?:\s|$)|'([^']*)'(?:\s|$)|(\S+)(?:\s|$)/"#
}

lazy_re!(
    RE_ATTS,
    r#"([\w-]+)\s*=\s*"([^"]*)"(?:\s|\z)|([\w-]+)\s*=\s*'([^']*)'(?:\s|\z)|([\w-]+)\s*=\s*([^\s'"]+)(?:\s|\z)|"([^"]*)"(?:\s|\z)|'([^']*)'(?:\s|\z)|(\S+)(?:\s|\z)"#
);
lazy_re!(RE_ATT_ESCAPE, r"(?s)\\(?:x[0-9A-Fa-f]{1,2}|[0-7]{1,3}|.)");

/// The attribute value decoder of `shortcode_parse_atts()` (like `stripcslashes()`, but
/// hex/octal escapes producing `< > " '` become entities).
fn decode_att(value: &str) -> String {
    if !value.contains('\\') {
        return value.to_string();
    }
    preg::replace_callback(&RE_ATT_ESCAPE, value, |c| {
        let m = c.get(0).map(|m| m.as_bytes()).unwrap_or(b"");
        let decoded = crate::phpfn::stripcslashes(&String::from_utf8_lossy(m));
        if m.len() == 2 {
            return stripcslashes_bytes(m);
        }
        match decoded.as_str() {
            "<" => b"&lt;".to_vec(),
            ">" => b"&gt;".to_vec(),
            "\"" => b"&quot;".to_vec(),
            "'" => b"&#039;".to_vec(),
            _ => stripcslashes_bytes(m),
        }
    })
}

fn stripcslashes_bytes(m: &[u8]) -> Vec<u8> {
    // Escapes are ASCII except `\` + a UTF-8 lead byte, which decodes to that byte.
    if m.len() == 2 && m[1] >= 0x80 {
        return vec![m[1]];
    }
    let s = crate::phpfn::stripcslashes(&String::from_utf8_lossy(m));
    // Octal/hex escapes may produce a single non-ASCII byte.
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c == '\u{FFFD}'
        && m.len() > 2
    {
        // recompute the raw byte
        let body = &m[1..];
        let v = if body[0] == b'x' {
            u8::from_str_radix(std::str::from_utf8(&body[1..]).unwrap_or("0"), 16).unwrap_or(0)
        } else {
            (u32::from_str_radix(std::str::from_utf8(body).unwrap_or("0"), 8).unwrap_or(0) & 0xff)
                as u8
        };
        return vec![v];
    }
    s.into_bytes()
}

/// `shortcode_parse_atts( $text )`.
pub fn shortcode_parse_atts(text: &str) -> ShortcodeAttrs {
    let mut atts = ShortcodeAttrs::new();
    // preg_replace( "/[\x{00a0}\x{200b}]+/u", ' ', $text )
    let mut t = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        if c == '\u{a0}' || c == '\u{200b}' {
            if !in_run {
                t.push(' ');
                in_run = true;
            }
        } else {
            in_run = false;
            t.push(c);
        }
    }
    let nonempty = |c: &regex::bytes::Captures, i: usize| {
        c.get(i)
            .is_some_and(|m| !m.as_bytes().is_empty() && m.as_bytes() != b"0")
    };
    let mut any = false;
    for c in RE_ATTS.captures_iter(t.as_bytes()) {
        any = true;
        let g = |i: usize| preg::group(&c, i);
        if nonempty(&c, 1) {
            atts.insert(&g(1).to_ascii_lowercase(), decode_att(&g(2)));
        } else if nonempty(&c, 3) {
            atts.insert(&g(3).to_ascii_lowercase(), decode_att(&g(4)));
        } else if nonempty(&c, 5) {
            atts.insert(&g(5).to_ascii_lowercase(), decode_att(&g(6)));
        } else if c.get(7).is_some_and(|m| !m.as_bytes().is_empty()) {
            atts.push(decode_att(&g(7)));
        } else if c.get(8).is_some_and(|m| !m.as_bytes().is_empty()) {
            atts.push(decode_att(&g(8)));
        } else if c.get(9).is_some() {
            atts.push(decode_att(&g(9)));
        }
    }
    if any {
        for v in atts.entries.values_mut() {
            if v.contains('<') && !balanced_angles(v) {
                v.clear();
            }
        }
    }
    atts
}

/// `/^[^<]*+(?:<[^>]*+>[^<]*+)*+$/`
fn balanced_angles(v: &str) -> bool {
    let b = v.as_bytes();
    let mut i = 0;
    loop {
        while i < b.len() && b[i] != b'<' {
            i += 1;
        }
        if i >= b.len() {
            return true;
        }
        match b[i + 1..].iter().position(|&c| c == b'>') {
            Some(p) => i = i + 1 + p + 1,
            None => return false,
        }
    }
}

/// `shortcode_atts( $pairs, $atts, $shortcode )`: combines user attributes with known
/// attributes and fills in defaults. `pairs` is a PHP array value (object); the result
/// is an object. Applies `shortcode_atts_{$shortcode}` when `shortcode` is non-empty.
pub fn shortcode_atts(ctx: &Ctx, pairs: &Value, atts: &ShortcodeAttrs, shortcode: &str) -> Value {
    let mut out = serde_json::Map::new();
    if let Value::Object(p) = pairs {
        for (name, default) in p {
            match atts.get(name) {
                Some(v) => out.insert(name.clone(), Value::String(v.to_string())),
                None => out.insert(name.clone(), default.clone()),
            };
        }
    }
    let out = Value::Object(out);
    if !shortcode.is_empty() {
        let tag = format!("shortcode_atts_{shortcode}");
        if has_filter(ctx, &tag) {
            return apply_filters(
                ctx,
                &tag,
                out,
                &[pairs.clone(), atts.to_value(), json!(shortcode)],
            );
        }
    }
    out
}

/// `shortcode_atts()` for string-only defaults, returning strings.
pub fn shortcode_atts_str(
    ctx: &Ctx,
    pairs: &[(&str, &str)],
    atts: &ShortcodeAttrs,
    shortcode: &str,
) -> IndexMap<String, String> {
    let p = Value::Object(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
            .collect(),
    );
    let v = shortcode_atts(ctx, &p, atts, shortcode);
    match v {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, vstr(&v))).collect(),
        _ => IndexMap::new(),
    }
}

/// `strip_shortcodes( $content )` (filter `strip_shortcodes_tagnames`).
pub fn strip_shortcodes(ctx: &Ctx, content: &str) -> String {
    if !content.contains('[') {
        return content.to_string();
    }
    let all = shortcode_tag_names(ctx);
    if all.is_empty() {
        return content.to_string();
    }
    let found = names_in_content(content);
    let to_remove = if has_filter(ctx, "strip_shortcodes_tagnames") {
        crate::util::value_to_string_list(&apply_filters(
            ctx,
            "strip_shortcodes_tagnames",
            crate::util::string_list_value(&all),
            &[json!(content)],
        ))
    } else {
        all
    };
    let tagnames: Vec<String> = to_remove
        .into_iter()
        .filter(|t| found.contains(t))
        .collect();
    if tagnames.is_empty() {
        return content.to_string();
    }
    let content = do_shortcodes_in_html_tags(ctx, content, true, &tagnames);
    let (content, _) = replace_shortcodes(&content, &tagnames, strip_shortcode_tag);
    unescape_invalid_shortcodes(&content)
}

/// `strip_shortcode_tag( $m )`.
pub fn strip_shortcode_tag(m: &ShortcodeMatch) -> String {
    if m.open_escape == "[" && m.close_escape == "]" {
        return m.full[1..m.full.len() - 1].to_string();
    }
    format!("{}{}", m.open_escape, m.close_escape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_atts() {
        let a =
            shortcode_parse_atts(r#"a=1 B="2" 3 'q' c='x y' d="<b>" e="<b" f="\x3c" g="\n" 5=z w"#);
        assert_eq!(a.get("a"), Some("1"));
        assert_eq!(a.get("b"), Some("2"));
        assert_eq!(a.get("0"), Some("3"));
        assert_eq!(a.get("1"), Some("q"));
        assert_eq!(a.get("c"), Some("x y"));
        assert_eq!(a.get("d"), Some("<b>"));
        assert_eq!(a.get("e"), Some(""));
        assert_eq!(a.get("f"), Some("&lt;"));
        assert_eq!(a.get("g"), Some("\n"));
        assert_eq!(a.get("5"), Some("z"));
        assert_eq!(a.get("6"), Some("w"));
    }

    #[test]
    fn matcher() {
        let tags = vec!["t".to_string()];
        let m = find_shortcodes("x [t] [t a=1/] [t]in[/t] [[t]]", &tags);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].content.as_deref(), Some(" [t a=1/] [t]in"));
        assert_eq!(m[1].full, "[[t]]");
        let m = find_shortcodes("[t a/b /]", &tags);
        assert_eq!(m[0].attrs, " a/b ");
        assert_eq!(m[0].self_closing, "/");
        assert!(find_shortcodes("[tx]", &tags).is_empty());
        assert!(find_shortcodes("[t-x]", &tags).is_empty());
    }
}
