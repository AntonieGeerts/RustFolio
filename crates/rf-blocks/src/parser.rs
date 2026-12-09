//! The block parser: a faithful port of `WP_Block_Parser`, `WP_Block_Parser_Block` and
//! `WP_Block_Parser_Frame` (wp-includes/class-wp-block-parser*.php), plus `parse_blocks()`.
//!
//! The PCRE tokenizer regex of WordPress
//!
//! ```text
//! /<!--[ \t\f\r\n]+(?P<closer>\/)?wp:(?P<namespace>[a-z][a-z0-9_-]*\/)?(?P<name>[a-z][a-z0-9_-]*)
//!  [ \t\f\r\n]+(?P<attrs>{(?:(?:[^}]+|}+(?=})|(?!}[ \t\f\r\n]+\/?-->).)*+)?}[ \t\f\r\n]+)?(?P<void>\/)?-->/s
//! ```
//!
//! is implemented by hand with identical matching semantics (leftmost match, possessive
//! attribute body that ends at the first `}` followed by whitespace and `/?-->`).

use crate::php_json::{php_empty_str, php_json_decode_assoc, php_shape};
use rf_core::Value;
use serde::de::Deserializer;
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Map;

/// A parsed block — the PHP array produced by `parse_blocks()` (`WP_Block_Parser_Block`
/// cast to an array).
///
/// JSON (de)serialization uses the same keys and shape as PHP's
/// `json_encode( parse_blocks( ... ) )`: `blockName` (null for freeform HTML), `attrs`
/// (`[]` when empty, `null` when the attribute JSON was invalid), `innerBlocks`,
/// `innerHTML` and `innerContent` (strings and `null` placeholders for inner blocks).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedBlock {
    /// `blockName` — fully qualified block name, `None` for freeform HTML.
    pub block_name: Option<String>,
    /// `attrs` — decoded attribute map. A JSON object normally; `Value::Null` when the
    /// block delimiter carried invalid JSON (PHP `json_decode()` returned null).
    pub attrs: Value,
    /// `innerBlocks`
    pub inner_blocks: Vec<ParsedBlock>,
    /// `innerHTML`
    pub inner_html: String,
    /// `innerContent` — `None` marks where an inner block goes.
    pub inner_content: Vec<Option<String>>,
}

impl Default for ParsedBlock {
    fn default() -> Self {
        ParsedBlock {
            block_name: None,
            attrs: Value::Object(Map::new()),
            inner_blocks: Vec::new(),
            inner_html: String::new(),
            inner_content: Vec::new(),
        }
    }
}

impl ParsedBlock {
    /// `new WP_Block_Parser_Block( $name, $attrs, $inner_blocks, $inner_html, $inner_content )`.
    pub fn new(
        block_name: Option<String>,
        attrs: Value,
        inner_blocks: Vec<ParsedBlock>,
        inner_html: String,
        inner_content: Vec<Option<String>>,
    ) -> Self {
        ParsedBlock { block_name, attrs, inner_blocks, inner_html, inner_content }
    }

    /// A block with only a name (empty attrs, no content) — e.g. a hooked block.
    pub fn named(name: &str) -> Self {
        ParsedBlock { block_name: Some(name.to_string()), ..Default::default() }
    }

    /// `WP_Block_Parser::freeform()` — a freeform (classic) HTML chunk.
    pub fn freeform(inner_html: &str) -> Self {
        ParsedBlock {
            block_name: None,
            attrs: Value::Object(Map::new()),
            inner_blocks: Vec::new(),
            inner_html: inner_html.to_string(),
            inner_content: vec![Some(inner_html.to_string())],
        }
    }

    /// The block name or `""`.
    pub fn name(&self) -> &str {
        self.block_name.as_deref().unwrap_or("")
    }

    /// The attribute map, if the attributes are a map.
    pub fn attrs_map(&self) -> Option<&Map<String, Value>> {
        self.attrs.as_object()
    }

    /// `$block['attrs'][ $key ]` (None when unset or null).
    pub fn attr(&self, key: &str) -> Option<&Value> {
        match &self.attrs {
            Value::Object(m) => m.get(key).filter(|v| !v.is_null()),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        }
    }

    /// Mutable attribute map; PHP-style auto-vivification turns `null` attrs into a map.
    pub fn attrs_mut(&mut self) -> &mut Map<String, Value> {
        crate::php_json::ensure_object(&mut self.attrs)
    }

    /// `$block['attrs'][ $key ] = $value`.
    pub fn set_attr(&mut self, key: &str, value: Value) {
        self.attrs_mut().insert(key.to_string(), value);
    }

    /// Whether `attrs` is "empty" in the PHP sense.
    pub fn attrs_empty(&self) -> bool {
        match &self.attrs {
            Value::Object(m) => m.is_empty(),
            Value::Array(a) => a.is_empty(),
            _ => true,
        }
    }

    /// The PHP array as a [`Value`] in `json_encode()` shape (keys in WP order, `attrs`
    /// normalized like a PHP array).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("blockName".into(), self.block_name.clone().map(Value::String).unwrap_or(Value::Null));
        m.insert("attrs".into(), php_shape(&self.attrs));
        m.insert("innerBlocks".into(), Value::Array(self.inner_blocks.iter().map(|b| b.to_value()).collect()));
        m.insert("innerHTML".into(), Value::String(self.inner_html.clone()));
        m.insert(
            "innerContent".into(),
            Value::Array(self.inner_content.iter().map(|c| c.clone().map(Value::String).unwrap_or(Value::Null)).collect()),
        );
        Value::Object(m)
    }

    /// [`ParsedBlock::to_value`] followed by `extra` (keys a filter added to the block
    /// array, e.g. `parentLayout` from `wp_add_parent_layout_to_parsed_block()`).
    pub fn to_value_with_extra(&self, extra: &Map<String, Value>) -> Value {
        let mut v = self.to_value();
        if !extra.is_empty()
            && let Value::Object(m) = &mut v
        {
            for (k, x) in extra {
                m.insert(k.clone(), x.clone());
            }
        }
        v
    }

    /// The keys of a PHP block array other than `blockName`, `attrs`, `innerBlocks`,
    /// `innerHTML` and `innerContent`, in order. `WP_Block::$parsed_block` keeps them (they
    /// reach `render_block` filters); [`ParsedBlock`] itself has no room for them.
    pub fn extra_keys(v: &Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m.iter().filter(|(k, _)| !STANDARD_KEYS.contains(&k.as_str())).map(|(k, x)| (k.clone(), x.clone())).collect(),
            _ => Map::new(),
        }
    }

    /// [`ParsedBlock::from_value`] plus the [`ParsedBlock::extra_keys`] of the array.
    pub fn from_value_with_extra(v: &Value) -> Option<(ParsedBlock, Map<String, Value>)> {
        Some((ParsedBlock::from_value(v)?, ParsedBlock::extra_keys(v)))
    }

    /// Lenient conversion from a PHP block array (as returned by filters such as
    /// `render_block_data` or `hooked_block`). Missing keys take their defaults; returns
    /// `None` when the value is not an array.
    pub fn from_value(v: &Value) -> Option<ParsedBlock> {
        let m = v.as_object()?;
        let block_name = match m.get("blockName") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Null) | None => None,
            Some(other) => Some(rf_core::php::to_php_string(other)),
        };
        let attrs = match m.get("attrs") {
            None => Value::Object(Map::new()),
            Some(a) => normalize_attrs(a.clone()),
        };
        let inner_blocks = m
            .get("innerBlocks")
            .map(|ib| crate::php_json::php_values(ib).into_iter().filter_map(ParsedBlock::from_value).collect())
            .unwrap_or_default();
        let inner_html = m.get("innerHTML").map(rf_core::php::to_php_string).unwrap_or_default();
        let inner_content = m
            .get("innerContent")
            .map(|ic| {
                crate::php_json::php_values(ic)
                    .into_iter()
                    .map(|c| match c {
                        Value::String(s) => Some(s.clone()),
                        Value::Null => None,
                        other => Some(rf_core::php::to_php_string(other)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(ParsedBlock { block_name, attrs, inner_blocks, inner_html, inner_content })
    }
}

/// The five keys of a `WP_Block_Parser_Block` array.
const STANDARD_KEYS: [&str; 5] = ["blockName", "attrs", "innerBlocks", "innerHTML", "innerContent"];

/// Attribute values coming from JSON lists (`[]`) are PHP arrays: keep maps, turn lists
/// into index-keyed maps, keep null.
fn normalize_attrs(a: Value) -> Value {
    match a {
        Value::Array(list) => Value::Object(list.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect()),
        Value::Object(_) | Value::Null => a,
        _ => Value::Object(Map::new()),
    }
}

impl Serialize for ParsedBlock {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("ParsedBlock", 5)?;
        st.serialize_field("blockName", &self.block_name)?;
        st.serialize_field("attrs", &php_shape(&self.attrs))?;
        st.serialize_field("innerBlocks", &self.inner_blocks)?;
        st.serialize_field("innerHTML", &self.inner_html)?;
        st.serialize_field("innerContent", &self.inner_content)?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for ParsedBlock {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        ParsedBlock::from_value(&v).ok_or_else(|| serde::de::Error::custom("parsed block must be a JSON object"))
    }
}

/// `WP_Block_Parser_Frame` — a block that has been opened but not yet closed.
#[derive(Debug, Clone)]
pub struct BlockParserFrame {
    /// Full or partial block.
    pub block: ParsedBlock,
    /// Byte offset into the document where the opening delimiter starts.
    pub token_start: usize,
    /// Byte length of the opening delimiter.
    pub token_length: usize,
    /// Byte offset where the next inner HTML starts.
    pub prev_offset: usize,
    /// Byte offset of leading freeform HTML before this block, if any.
    pub leading_html_start: Option<usize>,
}

impl BlockParserFrame {
    /// `new WP_Block_Parser_Frame( $block, $token_start, $token_length, $prev_offset, $leading_html_start )`.
    pub fn new(
        block: ParsedBlock,
        token_start: usize,
        token_length: usize,
        prev_offset: Option<usize>,
        leading_html_start: Option<usize>,
    ) -> Self {
        BlockParserFrame {
            block,
            token_start,
            token_length,
            prev_offset: prev_offset.unwrap_or(token_start + token_length),
            leading_html_start,
        }
    }
}

/// Token types returned by [`BlockParser::next_token`].
#[derive(Debug, Clone, PartialEq)]
pub enum BlockToken {
    /// `no-more-tokens`
    NoMoreTokens,
    /// `void-block`: name, attrs, start offset, length.
    VoidBlock(String, Value, usize, usize),
    /// `block-opener`: name, attrs, start offset, length.
    BlockOpener(String, Value, usize, usize),
    /// `block-closer`: name, start offset, length.
    BlockCloser(String, usize, usize),
}

/// `WP_Block_Parser`.
#[derive(Debug, Default)]
pub struct BlockParser<'a> {
    /// Input document being parsed.
    pub document: &'a str,
    /// Tracks parsing progress through the document (byte offset).
    pub offset: usize,
    /// List of parsed blocks.
    pub output: Vec<ParsedBlock>,
    /// Stack of partially-parsed structures in memory during parse.
    pub stack: Vec<BlockParserFrame>,
    /// Block delimiters opened beyond [`MAX_BLOCK_DEPTH`] and not closed yet: they are kept
    /// as HTML text of the deepest block instead of becoming blocks.
    overflow: usize,
}

/// RustFolio's block nesting cap (roadmap P0-H1, audit 03 S-02): blocks nested deeper than
/// this are not parsed as blocks. Their delimiters stay in the `innerHTML` of the block at
/// the cap as plain text, so rendering, serializing and kses never recurse deeper than this
/// (a post with thousands of nesting levels used to overflow the stack and abort the whole
/// server). Every walker over parsed blocks inherits the bound. `serialize_blocks(
/// parse_blocks( $content ) )` still reproduces the content. Differs from WordPress only
/// for content nested deeper than 512 levels, which the block editor cannot produce.
pub const MAX_BLOCK_DEPTH: usize = 512;

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0c | b'\r' | b'\n')
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_lowercase()
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-'
}

/// Parsed block delimiter at a given `<!--` position.
struct RawToken<'a> {
    closer: bool,
    void: bool,
    name: String,
    attrs: Option<&'a str>,
    len: usize,
}

/// Try to match the block delimiter regex anchored at `pos` (which points at `<!--`).
fn match_delimiter_at(doc: &str, pos: usize) -> Option<RawToken<'_>> {
    let b = doc.as_bytes();
    let n = b.len();
    let mut i = pos + 4;
    let ws_start = i;
    while i < n && is_ws(b[i]) {
        i += 1;
    }
    if i == ws_start {
        return None;
    }
    let mut closer = false;
    if i < n && b[i] == b'/' {
        closer = true;
        i += 1;
    }
    if !doc[i..].starts_with("wp:") {
        return None;
    }
    i += 3;
    // First identifier: either the namespace (when followed by '/') or the name.
    let id_start = i;
    if i >= n || !is_name_start(b[i]) {
        return None;
    }
    i += 1;
    while i < n && is_name_char(b[i]) {
        i += 1;
    }
    let first = &doc[id_start..i];
    let name = if i < n && b[i] == b'/' {
        i += 1;
        let ns_end = i;
        if i >= n || !is_name_start(b[i]) {
            return None;
        }
        i += 1;
        while i < n && is_name_char(b[i]) {
            i += 1;
        }
        format!("{}{}", &doc[id_start..ns_end], &doc[ns_end..i])
    } else {
        format!("core/{first}")
    };
    // Mandatory whitespace after the name.
    let ws_start = i;
    while i < n && is_ws(b[i]) {
        i += 1;
    }
    if i == ws_start {
        return None;
    }
    let mut attrs = None;
    if i < n && b[i] == b'{' {
        // Possessive body: consume until the first `}` followed by `[ws]+/?-->`.
        let mut p = i + 1;
        let mut found = None;
        while p < n {
            if b[p] == b'}' && closes_attrs(b, p + 1) {
                found = Some(p);
                break;
            }
            p += 1;
        }
        let close = found?;
        let mut j = close + 1;
        while j < n && is_ws(b[j]) {
            j += 1;
        }
        attrs = Some(&doc[i..j]);
        i = j;
    }
    let mut void = false;
    if i < n && b[i] == b'/' {
        void = true;
        i += 1;
    }
    if !doc[i..].starts_with("-->") {
        return None;
    }
    i += 3;
    Some(RawToken { closer, void, name, attrs, len: i - pos })
}

/// Lookahead `[ \t\f\r\n]+\/?-->` at `p`.
fn closes_attrs(b: &[u8], mut p: usize) -> bool {
    let start = p;
    while p < b.len() && is_ws(b[p]) {
        p += 1;
    }
    if p == start {
        return false;
    }
    if p < b.len() && b[p] == b'/' {
        p += 1;
    }
    b[p..].starts_with(b"-->")
}

impl<'a> BlockParser<'a> {
    /// A parser for `document`.
    pub fn new(document: &'a str) -> Self {
        BlockParser { document, offset: 0, output: Vec::new(), stack: Vec::new(), overflow: 0 }
    }

    /// `WP_Block_Parser::parse()` — parses a document and returns a list of block structures.
    pub fn parse(mut self) -> Vec<ParsedBlock> {
        self.offset = 0;
        self.output.clear();
        self.stack.clear();
        self.overflow = 0;
        while self.proceed() {}
        self.output
    }

    /// `WP_Block_Parser::proceed()` — processes the next token from the input document.
    /// Returns whether to proceed eating more tokens.
    pub fn proceed(&mut self) -> bool {
        let token = self.next_token();
        let stack_depth = self.stack.len();
        let start_offset = match &token {
            BlockToken::NoMoreTokens => None,
            BlockToken::VoidBlock(_, _, s, _) | BlockToken::BlockOpener(_, _, s, _) | BlockToken::BlockCloser(_, s, _) => Some(*s),
        };
        // We may have some HTML soup before the next block.
        let leading_html_start = match start_offset {
            Some(s) if s > self.offset => Some(self.offset),
            _ => None,
        };

        // Nesting cap: delimiters beyond MAX_BLOCK_DEPTH (and the closers matching them) are
        // skipped, i.e. left in the HTML of the block at the cap.
        match &token {
            BlockToken::BlockOpener(_, _, start, len) | BlockToken::VoidBlock(_, _, start, len)
                if self.overflow > 0 || stack_depth >= MAX_BLOCK_DEPTH =>
            {
                if matches!(token, BlockToken::BlockOpener(..)) {
                    self.overflow += 1;
                }
                self.offset = start + len;
                return true;
            }
            BlockToken::BlockCloser(_, start, len) if self.overflow > 0 => {
                self.overflow -= 1;
                self.offset = start + len;
                return true;
            }
            _ => {}
        }
        match token {
            BlockToken::NoMoreTokens => {
                // If not in a block then flush output.
                if stack_depth == 0 {
                    self.add_freeform(None);
                    return false;
                }
                // For the easy case we'll assume an implicit closer.
                if stack_depth == 1 {
                    self.add_block_from_stack(None);
                    return false;
                }
                // For the nested case, collapse the whole stack piecewise.
                while !self.stack.is_empty() {
                    self.add_block_from_stack(None);
                }
                false
            }
            BlockToken::VoidBlock(name, attrs, start, len) => {
                // Easy case: a void block at the top level of the document.
                if stack_depth == 0 {
                    if let Some(l) = leading_html_start {
                        self.output.push(ParsedBlock::freeform(&self.document[l..start]));
                    }
                    self.output.push(ParsedBlock::new(Some(name), attrs, Vec::new(), String::new(), Vec::new()));
                    self.offset = start + len;
                    return true;
                }
                // Otherwise we found an inner block.
                self.add_inner_block(ParsedBlock::new(Some(name), attrs, Vec::new(), String::new(), Vec::new()), start, len, None);
                self.offset = start + len;
                true
            }
            BlockToken::BlockOpener(name, attrs, start, len) => {
                // Track all newly-opened blocks on the stack.
                self.stack.push(BlockParserFrame::new(
                    ParsedBlock::new(Some(name), attrs, Vec::new(), String::new(), Vec::new()),
                    start,
                    len,
                    Some(start + len),
                    leading_html_start,
                ));
                self.offset = start + len;
                true
            }
            BlockToken::BlockCloser(_name, start, len) => {
                // If we're missing an opener we're in trouble: treat the rest as freeform.
                if stack_depth == 0 {
                    self.add_freeform(None);
                    return false;
                }
                // If we're not nesting then this is easy - close the block.
                if stack_depth == 1 {
                    self.add_block_from_stack(Some(start));
                    self.offset = start + len;
                    return true;
                }
                // Otherwise we're nested and we have to close out the current block and
                // add it as a new innerBlock to the parent.
                let mut stack_top = self.stack.pop().expect("stack depth > 1");
                let html = &self.document[stack_top.prev_offset..start];
                stack_top.block.inner_html.push_str(html);
                stack_top.block.inner_content.push(Some(html.to_string()));
                stack_top.prev_offset = start + len;
                self.add_inner_block(stack_top.block, stack_top.token_start, stack_top.token_length, Some(start + len));
                self.offset = start + len;
                true
            }
        }
    }

    /// `WP_Block_Parser::next_token()` — scans the document from the current offset for
    /// the next block delimiter.
    pub fn next_token(&self) -> BlockToken {
        let doc = self.document;
        let mut search = self.offset;
        while search <= doc.len() {
            let Some(rel) = doc[search..].find("<!--") else {
                return BlockToken::NoMoreTokens;
            };
            let pos = search + rel;
            if let Some(t) = match_delimiter_at(doc, pos) {
                // Attributes are JSON-decoded as associative arrays; invalid JSON → null.
                let attrs = match t.attrs {
                    Some(a) => php_json_decode_assoc(a).map(normalize_attrs).unwrap_or(Value::Null),
                    None => Value::Object(Map::new()),
                };
                // A closer with void flag or attributes is still a closer (ignored extras),
                // but the void check comes first, exactly as in WordPress.
                if t.void {
                    return BlockToken::VoidBlock(t.name, attrs, pos, t.len);
                }
                if t.closer {
                    return BlockToken::BlockCloser(t.name, pos, t.len);
                }
                return BlockToken::BlockOpener(t.name, attrs, pos, t.len);
            }
            search = pos + 1;
        }
        BlockToken::NoMoreTokens
    }

    /// `WP_Block_Parser::add_freeform()` — pushes a length of text from the input document
    /// to the output list as a freeform block.
    pub fn add_freeform(&mut self, length: Option<usize>) {
        let length = match length {
            Some(l) if l > 0 => l,
            _ => self.document.len() - self.offset,
        };
        if length == 0 {
            return;
        }
        let chunk = &self.document[self.offset..self.offset + length];
        self.output.push(ParsedBlock::freeform(chunk));
    }

    /// `WP_Block_Parser::add_inner_block()` — given a block structure from memory, pushes a
    /// new block to the output list.
    pub fn add_inner_block(&mut self, block: ParsedBlock, token_start: usize, token_length: usize, last_offset: Option<usize>) {
        let doc = self.document;
        let parent = self.stack.last_mut().expect("add_inner_block requires an open parent");
        parent.block.inner_blocks.push(block);
        let html = if token_start >= parent.prev_offset { &doc[parent.prev_offset..token_start] } else { "" };
        if !php_empty_str(html) {
            parent.block.inner_html.push_str(html);
            parent.block.inner_content.push(Some(html.to_string()));
        }
        parent.block.inner_content.push(None);
        parent.prev_offset = match last_offset {
            Some(o) if o > 0 => o,
            _ => token_start + token_length,
        };
    }

    /// `WP_Block_Parser::add_block_from_stack()` — pushes the top block from the parsing
    /// stack to the output list.
    pub fn add_block_from_stack(&mut self, end_offset: Option<usize>) {
        let Some(mut stack_top) = self.stack.pop() else { return };
        let prev_offset = stack_top.prev_offset;
        let html = match end_offset {
            Some(e) if e >= prev_offset => &self.document[prev_offset..e],
            Some(_) => "",
            None => &self.document[prev_offset.min(self.document.len())..],
        };
        if !php_empty_str(html) {
            stack_top.block.inner_html.push_str(html);
            stack_top.block.inner_content.push(Some(html.to_string()));
        }
        if let Some(l) = stack_top.leading_html_start {
            self.output.push(ParsedBlock::freeform(&self.document[l..stack_top.token_start]));
        }
        self.output.push(stack_top.block);
    }
}

/// `parse_blocks( $content )` — parses blocks out of a content string.
///
/// The `block_parser_class` filter cannot swap parser classes in Rust; the WordPress
/// parser is always used.
pub fn parse_blocks(content: &str) -> Vec<ParsedBlock> {
    BlockParser::new(content).parse()
}

/// `json_encode( parse_blocks( $content ) )` — convenient for differential testing.
pub fn parse_blocks_json(content: &str) -> String {
    let v = Value::Array(parse_blocks(content).iter().map(ParsedBlock::to_value).collect());
    crate::php_json::php_json_encode_default(&v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn simple_and_freeform() {
        let out = parse_blocks("a<!-- wp:p {\"x\":1} -->b<!-- /wp:p -->c");
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].block_name, None);
        assert_eq!(out[0].inner_html, "a");
        assert_eq!(out[1].block_name.as_deref(), Some("core/p"));
        assert_eq!(out[1].attrs, json!({"x":1}));
        assert_eq!(out[1].inner_content, vec![Some("b".to_string())]);
        assert_eq!(out[2].inner_html, "c");
    }

    #[test]
    fn nested_and_void() {
        let doc = "<!-- wp:group --><div><!-- wp:my/void /--><!-- wp:paragraph --><p>x</p><!-- /wp:paragraph --></div><!-- /wp:group -->";
        let out = parse_blocks(doc);
        assert_eq!(out.len(), 1);
        let g = &out[0];
        assert_eq!(g.inner_blocks.len(), 2);
        assert_eq!(g.inner_blocks[0].block_name.as_deref(), Some("my/void"));
        assert_eq!(g.inner_content, vec![Some("<div>".into()), None, None, Some("</div>".into())]);
        assert_eq!(g.inner_html, "<div></div>");
    }

    #[test]
    fn attrs_with_braces() {
        let out = parse_blocks("<!-- wp:a {\"b\":{\"c\":\"}}x\"}} /-->");
        assert_eq!(out[0].attrs, json!({"b":{"c":"}}x"}}));
        let out = parse_blocks("<!-- wp:a {\"b\": bad} /-->");
        assert_eq!(out[0].attrs, Value::Null);
    }
}
