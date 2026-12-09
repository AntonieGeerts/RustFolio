//! `wp_pre_kses_block_attributes()` (formatting.php) and the parts of blocks.php it runs:
//! `filter_block_content()`, `_filter_block_content_callback()`, `filter_block_kses()`,
//! `filter_block_kses_value()`, `filter_block_core_template_part_attributes()`, plus a
//! private copy of `WP_Block_Parser` / `serialize_block()`.
//!
//! WordPress installs `wp_pre_kses_block_attributes` on `pre_kses`, so every `wp_kses()` call
//! re-parses its input as blocks, runs kses over every block attribute (keys and string
//! values) and re-serializes the blocks. This crate may only depend on rf-core, so the
//! parser and serializer are reimplemented here instead of using rf-blocks.
//!
//! Attributes are kept as PHP arrays ([`PhpVal`]), not as `serde_json::Value`, because the
//! round trip `json_decode( $json, true )` → kses → `json_encode()` depends on PHP array
//! semantics: numeric-string keys become integers, `{}` becomes `[]`, arrays keyed `0..n-1`
//! encode as JSON lists, integral floats lose their `.0`, and out-of-range integers become
//! floats.

use crate::kses::{AllowedHtml, wp_kses, wp_kses_allowed_html};
use crate::util::vstr;
use rf_core::hooks::{FilterFn, remove_filter};
use rf_core::{Ctx, Value};
use std::sync::Arc;

// ---------------------------------------------------------------------------------------
// PHP values
// ---------------------------------------------------------------------------------------

/// A PHP array key: integer or string (numeric strings are always stored as integers).
#[derive(Debug, Clone, PartialEq)]
pub enum PhpKey {
    /// An integer key.
    Int(i64),
    /// A string key that is not a canonical decimal integer.
    Str(String),
}

impl PhpKey {
    /// The key PHP uses for `$array[$s]`: canonical decimal integers in range become ints.
    pub fn from_string(s: String) -> PhpKey {
        let b = s.as_bytes();
        let digits = b.strip_prefix(b"-").unwrap_or(b);
        let canonical = !digits.is_empty()
            && digits.iter().all(u8::is_ascii_digit)
            && (digits[0] != b'0' || (digits.len() == 1 && b.len() == 1));
        if canonical && let Ok(i) = s.parse::<i64>() {
            return PhpKey::Int(i);
        }
        PhpKey::Str(s)
    }

    fn to_key_string(&self) -> String {
        match self {
            PhpKey::Int(i) => i.to_string(),
            PhpKey::Str(s) => s.clone(),
        }
    }
}

/// A PHP value as produced by `json_decode( $json, true )`.
#[derive(Debug, Clone, PartialEq)]
pub enum PhpVal {
    /// `null`
    Null,
    /// `bool`
    Bool(bool),
    /// `int`
    Int(i64),
    /// `float`
    Float(f64),
    /// `string`
    Str(String),
    /// An ordered PHP array.
    Arr(Vec<(PhpKey, PhpVal)>),
}

impl PhpVal {
    /// PHP `empty()`.
    pub fn is_empty(&self) -> bool {
        match self {
            PhpVal::Null => true,
            PhpVal::Bool(b) => !b,
            PhpVal::Int(i) => *i == 0,
            PhpVal::Float(f) => *f == 0.0,
            PhpVal::Str(s) => s.is_empty() || s == "0",
            PhpVal::Arr(a) => a.is_empty(),
        }
    }

    /// `$array[$key] = $value` (updates in place when the key exists).
    fn arr_set(arr: &mut Vec<(PhpKey, PhpVal)>, key: PhpKey, value: PhpVal) {
        if let Some(slot) = arr.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            arr.push((key, value));
        }
    }

    /// Converts to a `Value` (maps for arrays; lists for `0..n-1` arrays).
    pub fn to_value(&self) -> Value {
        match self {
            PhpVal::Null => Value::Null,
            PhpVal::Bool(b) => Value::Bool(*b),
            PhpVal::Int(i) => Value::from(*i),
            PhpVal::Float(f) => serde_json::Number::from_f64(*f)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            PhpVal::Str(s) => Value::String(s.clone()),
            PhpVal::Arr(a) => {
                if is_list(a) {
                    Value::Array(a.iter().map(|(_, v)| v.to_value()).collect())
                } else {
                    Value::Object(
                        a.iter()
                            .map(|(k, v)| (k.to_key_string(), v.to_value()))
                            .collect(),
                    )
                }
            }
        }
    }
}

fn is_list(a: &[(PhpKey, PhpVal)]) -> bool {
    a.iter()
        .enumerate()
        .all(|(i, (k, _))| *k == PhpKey::Int(i as i64))
}

// ---------------------------------------------------------------------------------------
// json_decode( $json, true )
// ---------------------------------------------------------------------------------------

/// PHP's default `json_decode()` depth.
const JSON_MAX_DEPTH: usize = 512;

struct JsonParser<'a> {
    s: &'a str,
    b: &'a [u8],
    p: usize,
    depth: usize,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while self.p < self.b.len() && matches!(self.b[self.p], b' ' | b'\t' | b'\n' | b'\r') {
            self.p += 1;
        }
    }

    fn value(&mut self) -> Option<PhpVal> {
        self.ws();
        let c = *self.b.get(self.p)?;
        match c {
            b'{' => {
                self.depth += 1;
                if self.depth > JSON_MAX_DEPTH {
                    return None;
                }
                self.p += 1;
                let mut arr = Vec::new();
                self.ws();
                if self.b.get(self.p) == Some(&b'}') {
                    self.p += 1;
                } else {
                    loop {
                        self.ws();
                        if self.b.get(self.p) != Some(&b'"') {
                            return None;
                        }
                        let k = self.string()?;
                        self.ws();
                        if self.b.get(self.p) != Some(&b':') {
                            return None;
                        }
                        self.p += 1;
                        let v = self.value()?;
                        PhpVal::arr_set(&mut arr, PhpKey::from_string(k), v);
                        self.ws();
                        match self.b.get(self.p) {
                            Some(b',') => self.p += 1,
                            Some(b'}') => {
                                self.p += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                self.depth -= 1;
                Some(PhpVal::Arr(arr))
            }
            b'[' => {
                self.depth += 1;
                if self.depth > JSON_MAX_DEPTH {
                    return None;
                }
                self.p += 1;
                let mut arr = Vec::new();
                self.ws();
                if self.b.get(self.p) == Some(&b']') {
                    self.p += 1;
                } else {
                    loop {
                        let v = self.value()?;
                        arr.push((PhpKey::Int(arr.len() as i64), v));
                        self.ws();
                        match self.b.get(self.p) {
                            Some(b',') => self.p += 1,
                            Some(b']') => {
                                self.p += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                self.depth -= 1;
                Some(PhpVal::Arr(arr))
            }
            b'"' => self.string().map(PhpVal::Str),
            b't' if self.s[self.p..].starts_with("true") => {
                self.p += 4;
                Some(PhpVal::Bool(true))
            }
            b'f' if self.s[self.p..].starts_with("false") => {
                self.p += 5;
                Some(PhpVal::Bool(false))
            }
            b'n' if self.s[self.p..].starts_with("null") => {
                self.p += 4;
                Some(PhpVal::Null)
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn digits(&mut self) -> usize {
        let st = self.p;
        while self.p < self.b.len() && self.b[self.p].is_ascii_digit() {
            self.p += 1;
        }
        self.p - st
    }

    fn number(&mut self) -> Option<PhpVal> {
        let st = self.p;
        if self.b[self.p] == b'-' {
            self.p += 1;
        }
        match self.b.get(self.p) {
            Some(b'0') => self.p += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return None,
        }
        let mut is_float = false;
        if self.b.get(self.p) == Some(&b'.') {
            self.p += 1;
            if self.digits() == 0 {
                return None;
            }
            is_float = true;
        }
        if matches!(self.b.get(self.p), Some(b'e' | b'E')) {
            self.p += 1;
            if matches!(self.b.get(self.p), Some(b'+' | b'-')) {
                self.p += 1;
            }
            if self.digits() == 0 {
                return None;
            }
            is_float = true;
        }
        let text = &self.s[st..self.p];
        if !is_float && let Ok(i) = text.parse::<i64>() {
            return Some(PhpVal::Int(i));
        }
        text.parse::<f64>().ok().map(PhpVal::Float)
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.s.get(self.p..self.p + 4)?;
        if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        self.p += 4;
        u32::from_str_radix(h, 16).ok()
    }

    /// A JSON string at `self.p` (which is `"`).
    fn string(&mut self) -> Option<String> {
        self.p += 1;
        let mut out = String::new();
        loop {
            let st = self.p;
            while self.p < self.b.len()
                && !matches!(self.b[self.p], b'"' | b'\\')
                && self.b[self.p] >= 0x20
            {
                self.p += 1;
            }
            out.push_str(&self.s[st..self.p]);
            match *self.b.get(self.p)? {
                b'"' => {
                    self.p += 1;
                    return Some(out);
                }
                b'\\' => {
                    self.p += 1;
                    let e = *self.b.get(self.p)?;
                    self.p += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let u = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&u) {
                                // A high surrogate must be followed by an escaped low surrogate.
                                if !self.s[self.p..].starts_with("\\u") {
                                    return None;
                                }
                                self.p += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return None;
                                }
                                0x10000 + ((u - 0xD800) << 10) + (lo - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&u) {
                                return None;
                            } else {
                                u
                            };
                            out.push(char::from_u32(cp)?);
                        }
                        _ => return None,
                    }
                }
                // Unescaped control character.
                _ => return None,
            }
        }
    }
}

/// `json_decode( $json, true )`; `None` stands for PHP's `null` result on any error.
pub fn php_json_decode(s: &str) -> Option<PhpVal> {
    let mut p = JsonParser {
        s,
        b: s.as_bytes(),
        p: 0,
        depth: 0,
    };
    let v = p.value()?;
    p.ws();
    (p.p == s.len()).then_some(v)
}

// ---------------------------------------------------------------------------------------
// json_encode( $value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE )
// ---------------------------------------------------------------------------------------

/// PHP float formatting with `serialize_precision = -1` (shortest round-trip digits; no `.0`
/// for integral values; exponent notation when the decimal exponent is below -4 or above 17).
fn php_float_repr(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let s = format!("{:e}", f.abs());
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let decpt = exp + 1;
    let mut out = String::new();
    if f < 0.0 {
        out.push('-');
    }
    if !(-3..=17).contains(&decpt) {
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() > 1 { &digits[1..] } else { "0" });
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        out.push_str(&exp.abs().to_string());
    } else if decpt <= 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-decpt) as usize));
        out.push_str(&digits);
    } else {
        let d = decpt as usize;
        if digits.len() <= d {
            out.push_str(&digits);
            out.push_str(&"0".repeat(d - digits.len()));
        } else {
            out.push_str(&digits[..d]);
            out.push('.');
            out.push_str(&digits[d..]);
        }
    }
    out
}

fn json_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Returns `false` (PHP's `json_encode()` failure) for INF/NAN.
fn json_enc(v: &PhpVal, out: &mut String) -> bool {
    match v {
        PhpVal::Null => out.push_str("null"),
        PhpVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        PhpVal::Int(i) => out.push_str(&i.to_string()),
        PhpVal::Float(f) => {
            if !f.is_finite() {
                return false;
            }
            out.push_str(&php_float_repr(*f));
        }
        PhpVal::Str(s) => json_str(s, out),
        PhpVal::Arr(a) => {
            let list = is_list(a);
            out.push(if list { '[' } else { '{' });
            for (i, (k, v)) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if !list {
                    json_str(&k.to_key_string(), out);
                    out.push(':');
                }
                if !json_enc(v, out) {
                    return false;
                }
            }
            out.push(if list { ']' } else { '}' });
        }
    }
    true
}

/// `serialize_block_attributes( $block_attributes )`.
pub fn serialize_block_attributes(attrs: &PhpVal) -> String {
    let mut encoded = String::new();
    if !json_enc(attrs, &mut encoded) {
        // strtr( false, ... ) === ''
        return String::new();
    }
    // strtr() with '\\' => '\u005c', '--' => '\u002d\u002d', '<' => '\u003c',
    // '>' => '\u003e', '&' => '\u0026', '\"' => '\u0022' (longest match first, no rescans).
    let b = encoded.as_bytes();
    let mut out = String::with_capacity(encoded.len() + 16);
    let (mut i, mut last) = (0, 0);
    while i < b.len() {
        let rep: Option<(&str, usize)> = match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'\\') => Some(("\\u005c", 2)),
            b'\\' if b.get(i + 1) == Some(&b'"') => Some(("\\u0022", 2)),
            b'-' if b.get(i + 1) == Some(&b'-') => Some(("\\u002d\\u002d", 2)),
            b'<' => Some(("\\u003c", 1)),
            b'>' => Some(("\\u003e", 1)),
            b'&' => Some(("\\u0026", 1)),
            _ => None,
        };
        if let Some((r, len)) = rep {
            out.push_str(&encoded[last..i]);
            out.push_str(r);
            i += len;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&encoded[last..]);
    out
}

// ---------------------------------------------------------------------------------------
// WP_Block_Parser
// ---------------------------------------------------------------------------------------

/// A parsed block (`WP_Block_Parser_Block` as an array).
#[derive(Debug, Clone, PartialEq)]
pub struct KsesBlock {
    /// `blockName` (`None` for freeform HTML).
    pub block_name: Option<String>,
    /// `attrs` — a PHP array, or `PhpVal::Null` when the delimiter carried invalid JSON.
    pub attrs: PhpVal,
    /// `innerBlocks`
    pub inner_blocks: Vec<KsesBlock>,
    /// `innerHTML`
    pub inner_html: String,
    /// `innerContent` (`None` marks an inner block).
    pub inner_content: Vec<Option<String>>,
}

impl KsesBlock {
    fn new(name: Option<String>, attrs: PhpVal) -> Self {
        KsesBlock {
            block_name: name,
            attrs,
            inner_blocks: Vec::new(),
            inner_html: String::new(),
            inner_content: Vec::new(),
        }
    }
    fn freeform(html: &str) -> Self {
        KsesBlock {
            block_name: None,
            attrs: PhpVal::Arr(Vec::new()),
            inner_blocks: Vec::new(),
            inner_html: html.to_string(),
            inner_content: vec![Some(html.to_string())],
        }
    }
}

struct Frame {
    block: KsesBlock,
    token_start: usize,
    token_length: usize,
    prev_offset: usize,
    leading_html_start: Option<usize>,
}

enum Token {
    None,
    Void(String, PhpVal, usize, usize),
    Opener(String, PhpVal, usize, usize),
    Closer(usize, usize),
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | 0x0c | b'\r' | b'\n')
}
fn is_name_char(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-'
}

/// `[ \t\f\r\n]+\/?-->` at `p`.
fn closes_attrs(b: &[u8], mut p: usize) -> bool {
    let st = p;
    while p < b.len() && is_ws(b[p]) {
        p += 1;
    }
    if p == st {
        return false;
    }
    if b.get(p) == Some(&b'/') {
        p += 1;
    }
    b[p..].starts_with(b"-->")
}

/// The block delimiter regex of `WP_Block_Parser::next_token()` anchored at `pos` (`<!--`):
/// returns `(closer, void, name, attrs json, length)`.
fn match_delimiter(doc: &str, pos: usize) -> Option<(bool, bool, String, Option<&str>, usize)> {
    let b = doc.as_bytes();
    let n = b.len();
    let mut i = pos + 4;
    let st = i;
    while i < n && is_ws(b[i]) {
        i += 1;
    }
    if i == st {
        return None;
    }
    let closer = b.get(i) == Some(&b'/');
    if closer {
        i += 1;
    }
    if !b[i..].starts_with(b"wp:") {
        return None;
    }
    i += 3;
    let id_start = i;
    if !b.get(i).is_some_and(u8::is_ascii_lowercase) {
        return None;
    }
    while i < n && is_name_char(b[i]) {
        i += 1;
    }
    let name = if b.get(i) == Some(&b'/') {
        i += 1;
        if !b.get(i).is_some_and(u8::is_ascii_lowercase) {
            return None;
        }
        while i < n && is_name_char(b[i]) {
            i += 1;
        }
        doc[id_start..i].to_string()
    } else {
        format!("core/{}", &doc[id_start..i])
    };
    let st = i;
    while i < n && is_ws(b[i]) {
        i += 1;
    }
    if i == st {
        return None;
    }
    let mut attrs = None;
    if b.get(i) == Some(&b'{') {
        let close = (i + 1..n).find(|&p| b[p] == b'}' && closes_attrs(b, p + 1))?;
        let mut j = close + 1;
        while j < n && is_ws(b[j]) {
            j += 1;
        }
        attrs = Some(&doc[i..j]);
        i = j;
    }
    let void = b.get(i) == Some(&b'/');
    if void {
        i += 1;
    }
    if !b[i..].starts_with(b"-->") {
        return None;
    }
    Some((closer, void, name, attrs, i + 3 - pos))
}

struct Parser<'a> {
    doc: &'a str,
    offset: usize,
    output: Vec<KsesBlock>,
    stack: Vec<Frame>,
    /// Delimiters opened beyond [`MAX_BLOCK_DEPTH`] and not closed yet (kept as text).
    overflow: usize,
}

/// The block nesting cap of `rf_blocks::MAX_BLOCK_DEPTH` (rf-formatting does not depend on
/// rf-blocks): deeper block delimiters are treated as text of the block at the cap, so kses
/// never recurses deeper than this (audit 03 S-02).
pub const MAX_BLOCK_DEPTH: usize = 512;

impl Parser<'_> {
    fn next_token(&self) -> Token {
        let doc = self.doc;
        let mut search = self.offset;
        while search <= doc.len() {
            let Some(rel) = doc[search..].find("<!--") else {
                return Token::None;
            };
            let pos = search + rel;
            if let Some((closer, void, name, attrs, len)) = match_delimiter(doc, pos) {
                let attrs = match attrs {
                    Some(a) => php_json_decode(a).unwrap_or(PhpVal::Null),
                    None => PhpVal::Arr(Vec::new()),
                };
                if void {
                    return Token::Void(name, attrs, pos, len);
                }
                if closer {
                    return Token::Closer(pos, len);
                }
                return Token::Opener(name, attrs, pos, len);
            }
            search = pos + 1;
        }
        Token::None
    }

    fn add_freeform(&mut self) {
        if self.offset < self.doc.len() {
            self.output
                .push(KsesBlock::freeform(&self.doc[self.offset..]));
        }
    }

    fn add_inner_block(
        &mut self,
        block: KsesBlock,
        token_start: usize,
        token_length: usize,
        last_offset: Option<usize>,
    ) {
        let doc = self.doc;
        let parent = self.stack.last_mut().expect("open parent block");
        parent.block.inner_blocks.push(block);
        let html = php_substr(
            doc,
            parent.prev_offset,
            token_start as i64 - parent.prev_offset as i64,
        );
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

    fn add_block_from_stack(&mut self, end_offset: Option<usize>) {
        let Some(mut top) = self.stack.pop() else {
            return;
        };
        let html = match end_offset {
            Some(e) => php_substr(self.doc, top.prev_offset, e as i64 - top.prev_offset as i64),
            None => self.doc.get(top.prev_offset..).unwrap_or(""),
        };
        if !php_empty_str(html) {
            top.block.inner_html.push_str(html);
            top.block.inner_content.push(Some(html.to_string()));
        }
        if let Some(l) = top.leading_html_start {
            self.output
                .push(KsesBlock::freeform(&self.doc[l..top.token_start]));
        }
        self.output.push(top.block);
    }

    fn proceed(&mut self) -> bool {
        let token = self.next_token();
        let depth = self.stack.len();
        let start = match &token {
            Token::None => None,
            Token::Void(_, _, s, _) | Token::Opener(_, _, s, _) | Token::Closer(s, _) => Some(*s),
        };
        let leading = match start {
            Some(s) if s > self.offset => Some(self.offset),
            _ => None,
        };
        // Nesting cap: delimiters beyond MAX_BLOCK_DEPTH (and their closers) stay text.
        match &token {
            Token::Opener(_, _, start, len) | Token::Void(_, _, start, len)
                if self.overflow > 0 || depth >= MAX_BLOCK_DEPTH =>
            {
                if matches!(token, Token::Opener(..)) {
                    self.overflow += 1;
                }
                self.offset = start + len;
                return true;
            }
            Token::Closer(start, len) if self.overflow > 0 => {
                self.overflow -= 1;
                self.offset = start + len;
                return true;
            }
            _ => {}
        }
        match token {
            Token::None => {
                if depth == 0 {
                    self.add_freeform();
                    return false;
                }
                while !self.stack.is_empty() {
                    self.add_block_from_stack(None);
                }
                false
            }
            Token::Void(name, attrs, start, len) => {
                let block = KsesBlock::new(Some(name), attrs);
                if depth == 0 {
                    if let Some(l) = leading {
                        self.output.push(KsesBlock::freeform(&self.doc[l..start]));
                    }
                    self.output.push(block);
                } else {
                    self.add_inner_block(block, start, len, None);
                }
                self.offset = start + len;
                true
            }
            Token::Opener(name, attrs, start, len) => {
                self.stack.push(Frame {
                    block: KsesBlock::new(Some(name), attrs),
                    token_start: start,
                    token_length: len,
                    prev_offset: start + len,
                    leading_html_start: leading,
                });
                self.offset = start + len;
                true
            }
            Token::Closer(start, len) => {
                if depth == 0 {
                    self.add_freeform();
                    return false;
                }
                if depth == 1 {
                    self.add_block_from_stack(Some(start));
                    self.offset = start + len;
                    return true;
                }
                let mut top = self.stack.pop().expect("depth > 1");
                let html = php_substr(
                    self.doc,
                    top.prev_offset,
                    start as i64 - top.prev_offset as i64,
                );
                top.block.inner_html.push_str(html);
                top.block.inner_content.push(Some(html.to_string()));
                self.add_inner_block(
                    top.block,
                    top.token_start,
                    top.token_length,
                    Some(start + len),
                );
                self.offset = start + len;
                true
            }
        }
    }
}

/// `substr( $s, $start, $length )` for the non-negative starts the parser uses.
fn php_substr(s: &str, start: usize, len: i64) -> &str {
    if start >= s.len() {
        return "";
    }
    let end = if len >= 0 {
        (start + len as usize).min(s.len())
    } else {
        (s.len() as i64 + len).max(start as i64) as usize
    };
    s.get(start..end).unwrap_or("")
}

fn php_empty_str(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// `parse_blocks( $content )` with `WP_Block_Parser` (attributes as PHP arrays).
pub fn parse_blocks_for_kses(content: &str) -> Vec<KsesBlock> {
    let mut p = Parser {
        doc: content,
        offset: 0,
        output: Vec::new(),
        stack: Vec::new(),
        overflow: 0,
    };
    while p.proceed() {}
    p.output
}

/// `serialize_block( $block )`.
pub fn serialize_block(block: &KsesBlock) -> String {
    let mut content = String::new();
    let mut index = 0;
    for chunk in &block.inner_content {
        match chunk {
            Some(s) => content.push_str(s),
            None => {
                if let Some(inner) = block.inner_blocks.get(index) {
                    content.push_str(&serialize_block(inner));
                }
                index += 1;
            }
        }
    }
    let Some(name) = &block.block_name else {
        return content;
    };
    // get_comment_delimited_block_content()
    let name = name.strip_prefix("core/").unwrap_or(name);
    let attrs = match &block.attrs {
        a @ PhpVal::Arr(_) if !a.is_empty() => format!("{} ", serialize_block_attributes(a)),
        _ => String::new(),
    };
    if php_empty_str(&content) {
        return format!("<!-- wp:{name} {attrs}/-->");
    }
    format!("<!-- wp:{name} {attrs}-->{content}<!-- /wp:{name} -->")
}

// ---------------------------------------------------------------------------------------
// filter_block_content() and friends
// ---------------------------------------------------------------------------------------

/// `_filter_block_content_callback()` applied by `preg_replace_callback( '%<!--(.*?)--->%' )`
/// (no `s` flag: the comment body may not contain a newline).
fn fix_triple_dash_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    let mut search = 0;
    while let Some(rel) = text[search..].find("<!--") {
        let start = search + rel;
        let body_start = start + 4;
        let rest = &text[body_start..];
        let found = rest.find("--->").filter(|&e| !rest[..e].contains('\n'));
        match found {
            Some(e) => {
                out.push_str(&text[pos..start]);
                out.push_str("<!--");
                out.push_str(rest[..e].trim_end_matches('-'));
                out.push_str("-->");
                pos = body_start + e + 4;
                search = pos;
            }
            None => search = start + 1,
        }
    }
    out.push_str(&text[pos..]);
    out
}

/// `filter_block_core_template_part_attributes( $attribute_value, $attribute_name, $allowed_html )`.
fn filter_block_core_template_part_attributes(
    ctx: &Ctx,
    value: PhpVal,
    name: &PhpKey,
    allowed_html: AllowedHtml,
) -> PhpVal {
    if value.is_empty() || *name != PhpKey::Str("tagName".into()) {
        return value;
    }
    let resolved;
    let allowed = match allowed_html {
        AllowedHtml::Context(c) => {
            resolved = wp_kses_allowed_html(ctx, c);
            &resolved
        }
        AllowedHtml::Html(v) => v,
    };
    // isset( $allowed_html[ $attribute_value ] )
    let key = match &value {
        PhpVal::Str(s) => Some(PhpKey::from_string(s.clone())),
        PhpVal::Int(i) => Some(PhpKey::Int(*i)),
        PhpVal::Bool(b) => Some(PhpKey::Int(*b as i64)),
        PhpVal::Float(f) => Some(PhpKey::Int(*f as i64)),
        _ => None,
    };
    let isset = match (key, allowed) {
        (Some(k), Value::Object(m)) => m.get(&k.to_key_string()).is_some_and(|v| !v.is_null()),
        (Some(PhpKey::Int(i)), Value::Array(a)) => {
            i >= 0 && a.get(i as usize).is_some_and(|v| !v.is_null())
        }
        _ => false,
    };
    if isset {
        value
    } else {
        PhpVal::Str(String::new())
    }
}

/// `filter_block_kses_value( $value, $allowed_html, $allowed_protocols, $block_context )`.
pub fn filter_block_kses_value(
    ctx: &Ctx,
    value: PhpVal,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
    block_name: Option<&str>,
) -> PhpVal {
    match value {
        PhpVal::Arr(items) => {
            let mut result = items.clone();
            for (key, inner) in items {
                let filtered_key = match &key {
                    PhpKey::Str(s) => PhpKey::Str(wp_kses(ctx, s, allowed_html, allowed_protocols)),
                    k => k.clone(),
                };
                let mut filtered_value = filter_block_kses_value(
                    ctx,
                    inner,
                    allowed_html,
                    allowed_protocols,
                    block_name,
                );
                if block_name == Some("core/template-part") {
                    filtered_value = filter_block_core_template_part_attributes(
                        ctx,
                        filtered_value,
                        &filtered_key,
                        allowed_html,
                    );
                }
                if filtered_key != key {
                    result.retain(|(k, _)| *k != key);
                }
                // $value[ $filtered_key ] = ...: a numeric string key becomes an integer.
                let store_key = match filtered_key {
                    PhpKey::Str(s) => PhpKey::from_string(s),
                    k => k,
                };
                PhpVal::arr_set(&mut result, store_key, filtered_value);
            }
            PhpVal::Arr(result)
        }
        PhpVal::Str(s) => PhpVal::Str(wp_kses(ctx, &s, allowed_html, allowed_protocols)),
        other => other,
    }
}

/// `filter_block_kses( $block, $allowed_html, $allowed_protocols )`.
pub fn filter_block_kses(
    ctx: &Ctx,
    mut block: KsesBlock,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> KsesBlock {
    let attrs = std::mem::replace(&mut block.attrs, PhpVal::Null);
    block.attrs = filter_block_kses_value(
        ctx,
        attrs,
        allowed_html,
        allowed_protocols,
        block.block_name.as_deref(),
    );
    block.inner_blocks = std::mem::take(&mut block.inner_blocks)
        .into_iter()
        .map(|b| filter_block_kses(ctx, b, allowed_html, allowed_protocols))
        .collect();
    block
}

/// `filter_block_content( $text, $allowed_html, $allowed_protocols )`.
pub fn filter_block_content(
    ctx: &Ctx,
    text: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    let fixed;
    let text = if text.contains("<!--") && text.contains("--->") {
        fixed = fix_triple_dash_comments(text);
        fixed.as_str()
    } else {
        text
    };
    parse_blocks_for_kses(text)
        .into_iter()
        .map(|b| serialize_block(&filter_block_kses(ctx, b, allowed_html, allowed_protocols)))
        .collect()
}

/// Hook id of [`wp_pre_kses_block_attributes`] on `pre_kses`.
pub const PRE_KSES_BLOCK_ATTRIBUTES_ID: &str = "wp_pre_kses_block_attributes";

/// The `pre_kses` filter callback wrapping [`wp_pre_kses_block_attributes`]
/// (`add_filter( 'pre_kses', 'wp_pre_kses_block_attributes', 10, 3 )`).
pub fn pre_kses_block_attributes_filter() -> FilterFn {
    Arc::new(|ctx: &Ctx, v: Value, args: &[Value]| {
        let allowed = args.first().cloned().unwrap_or(Value::Null);
        let protocols: Vec<String> = args
            .get(1)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(vstr).collect())
            .unwrap_or_default();
        let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
        let allowed_html = match &allowed {
            Value::String(c) => AllowedHtml::Context(c),
            other => AllowedHtml::Html(other),
        };
        Value::String(wp_pre_kses_block_attributes(
            ctx,
            &vstr(&v),
            allowed_html,
            &protocols,
        ))
    })
}

/// `wp_pre_kses_block_attributes( $content, $allowed_html, $allowed_protocols )`: removes
/// non-allowable HTML from parsed block attribute values when filtering in the post context.
///
/// Like WordPress, the filter removes itself from `pre_kses` while `filter_block_content()`
/// runs (to avoid recursion) and re-adds itself afterwards.
pub fn wp_pre_kses_block_attributes(
    ctx: &Ctx,
    content: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    remove_filter(ctx, "pre_kses", PRE_KSES_BLOCK_ATTRIBUTES_ID, Some(10));
    let out = filter_block_content(ctx, content, allowed_html, allowed_protocols);
    ctx.hooks.borrow_mut().add_filter_arc(
        "pre_kses",
        PRE_KSES_BLOCK_ATTRIBUTES_ID,
        10,
        pre_kses_block_attributes_filter(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(j: &str) -> String {
        let mut s = String::new();
        match php_json_decode(j) {
            Some(v) => {
                json_enc(&v, &mut s);
                s
            }
            None => "NULL".into(),
        }
    }

    #[test]
    fn json_round_trip_like_php() {
        // Expected values from PHP 8 `json_encode( json_decode( $j, true ), JSON_UNESCAPED_SLASHES|JSON_UNESCAPED_UNICODE )`.
        for (j, e) in [
            ("1.0", "1"),
            ("1e3", "1000"),
            ("1e25", "1.0e+25"),
            ("0.00001", "1.0e-5"),
            ("-0", "0"),
            ("-0.0", "-0"),
            ("123456789012345678901234", "1.2345678901234569e+23"),
            ("1.5e-7", "1.5e-7"),
            ("{\"0\":1,\"1\":2}", "[1,2]"),
            ("{\"1\":1,\"0\":2}", "{\"1\":1,\"0\":2}"),
            ("{\"a\":{}}", "{\"a\":[]}"),
            ("{}", "[]"),
            ("{\"\":1}", "{\"\":1}"),
            (
                "{\"01\":1,\"-1\":2,\"-0\":3}",
                "{\"01\":1,\"-1\":2,\"-0\":3}",
            ),
            ("\"\\u2028\\u001f\\/\u{7f}\"", "\"\\u2028\\u001f/\u{7f}\""),
            ("9223372036854775807", "9223372036854775807"),
            ("9223372036854775808", "9.223372036854776e+18"),
            ("-9223372036854775808", "-9223372036854775808"),
            ("{\"a\":1,\"a\":2,\"b\":3}", "{\"a\":2,\"b\":3}"),
            ("[1] x", "NULL"),
            ("{\"a\":\"\\ud800\"}", "NULL"),
            ("{\"a\":01}", "NULL"),
            ("{\"a\":TRUE}", "NULL"),
        ] {
            assert_eq!(rt(j), e, "{j}");
        }
    }

    #[test]
    fn triple_dash_comments() {
        assert_eq!(
            fix_triple_dash_comments("<!-- a ----> b <!--\n---> <!-- c --->"),
            "<!-- a --> b <!--\n---> <!-- c -->"
        );
    }
}
