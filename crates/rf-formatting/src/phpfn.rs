//! Ports of the PHP built-in string functions WordPress' formatting code relies on
//! (`strip_tags`, `htmlspecialchars`, `strtr`, `trim`, `addslashes` ...), with PHP's
//! byte semantics.

use crate::preg::to_string;
use std::collections::HashMap;

/// PHP `trim()` default character list.
pub const TRIM_DEFAULT: &[u8] = b" \t\n\r\0\x0B";

/// PHP `trim( $s )`.
pub fn trim(s: &str) -> &str {
    trim_chars(s, TRIM_DEFAULT)
}

/// PHP `trim( $s, $chars )` (byte list; no `..` ranges).
pub fn trim_chars<'a>(s: &'a str, chars: &[u8]) -> &'a str {
    rtrim_chars(ltrim_chars(s, chars), chars)
}

/// PHP `ltrim( $s, $chars )`.
pub fn ltrim_chars<'a>(s: &'a str, chars: &[u8]) -> &'a str {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && chars.contains(&b[i]) {
        i += 1;
    }
    // chars are ASCII so `i` is a char boundary
    &s[i..]
}

/// PHP `rtrim( $s, $chars )`.
pub fn rtrim_chars<'a>(s: &'a str, chars: &[u8]) -> &'a str {
    let b = s.as_bytes();
    let mut j = b.len();
    while j > 0 && chars.contains(&b[j - 1]) {
        j -= 1;
    }
    &s[..j]
}

/// C `isspace()` in the C locale.
pub fn is_c_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// PCRE `\s` (same set as C `isspace`).
pub fn is_pcre_space(c: u8) -> bool {
    is_c_space(c)
}

/// PCRE `\w` in non-UTF mode.
pub fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

type StrTrTable = HashMap<u8, Vec<(Vec<u8>, Vec<u8>)>>;

/// A precompiled `strtr( $s, array )` table: longest key wins at each position.
pub struct StrTr {
    by_first: StrTrTable,
}

impl StrTr {
    pub fn new<K: AsRef<[u8]>, V: AsRef<[u8]>>(pairs: impl IntoIterator<Item = (K, V)>) -> StrTr {
        let mut by_first: StrTrTable = HashMap::new();
        for (k, v) in pairs {
            let k = k.as_ref().to_vec();
            if k.is_empty() {
                continue;
            }
            let list = by_first.entry(k[0]).or_default();
            // later duplicates override earlier ones (PHP array semantics)
            if let Some(slot) = list.iter_mut().find(|(ek, _)| *ek == k) {
                slot.1 = v.as_ref().to_vec();
            } else {
                list.push((k, v.as_ref().to_vec()));
            }
        }
        for list in by_first.values_mut() {
            list.sort_by_key(|e| std::cmp::Reverse(e.0.len()));
        }
        StrTr { by_first }
    }

    /// Apply to bytes.
    pub fn apply_bytes(&self, s: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len());
        let mut i = 0;
        'outer: while i < s.len() {
            if let Some(list) = self.by_first.get(&s[i]) {
                for (k, v) in list {
                    if s[i..].starts_with(k) {
                        out.extend_from_slice(v);
                        i += k.len();
                        continue 'outer;
                    }
                }
            }
            out.push(s[i]);
            i += 1;
        }
        out
    }

    /// Apply to a string.
    pub fn apply(&self, s: &str) -> String {
        to_string(self.apply_bytes(s.as_bytes()))
    }
}

/// One-shot `strtr( $s, array( ... ) )`.
pub fn strtr(s: &str, pairs: &[(&str, &str)]) -> String {
    StrTr::new(pairs.iter().map(|(a, b)| (a.as_bytes(), b.as_bytes()))).apply(s)
}

/// `str_replace( array $search, array $replace, $s )` — each pair applied in turn.
pub fn str_replace_seq(s: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (from, to) in pairs {
        if !from.is_empty() && out.contains(from) {
            out = out.replace(from, to);
        }
    }
    out
}

/// `str_replace( array $search, $replace, $s )` with a single replacement.
pub fn str_replace_all(s: &str, search: &[&str], replace: &str) -> String {
    let mut out = s.to_string();
    for from in search {
        if !from.is_empty() && out.contains(from) {
            out = out.replace(from, replace);
        }
    }
    out
}

/// PHP `stripslashes()`.
pub fn stripslashes(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 1;
            if i < b.len() {
                if b[i] == b'0' {
                    out.push(0);
                } else {
                    out.push(b[i]);
                }
                i += 1;
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    to_string(out)
}

/// PHP `addslashes()`.
pub fn addslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            _ => out.push(c),
        }
    }
    out
}

/// PHP `stripcslashes()`.
pub fn stripcslashes(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 >= b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 1;
        let c = b[i];
        match c {
            b'n' => {
                out.push(b'\n');
                i += 1;
            }
            b't' => {
                out.push(b'\t');
                i += 1;
            }
            b'r' => {
                out.push(b'\r');
                i += 1;
            }
            b'a' => {
                out.push(0x07);
                i += 1;
            }
            b'v' => {
                out.push(0x0b);
                i += 1;
            }
            b'b' => {
                out.push(0x08);
                i += 1;
            }
            b'f' => {
                out.push(0x0c);
                i += 1;
            }
            b'x' => {
                i += 1;
                let mut v: u32 = 0;
                let mut n = 0;
                while n < 2 && i < b.len() && b[i].is_ascii_hexdigit() {
                    v = v * 16 + (b[i] as char).to_digit(16).unwrap_or(0);
                    i += 1;
                    n += 1;
                }
                if n == 0 {
                    out.push(b'x');
                } else {
                    out.push(v as u8);
                }
            }
            b'0'..=b'7' => {
                let mut v: u32 = 0;
                let mut n = 0;
                while n < 3 && i < b.len() && (b'0'..=b'7').contains(&b[i]) {
                    v = v * 8 + (b[i] - b'0') as u32;
                    i += 1;
                    n += 1;
                }
                out.push((v & 0xff) as u8);
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    to_string(out)
}

/// PHP `strip_tags( $s )` (no allowed tags) — a port of `php_strip_tags_ex()`.
pub fn strip_tags(s: &str) -> String {
    strip_tags_ex(s, None)
}

/// PHP `strip_tags( $s, $allowed_tags )` with the allowed tags as a string such as
/// `"<a><strong>"` (PHP's string form; see [`strip_tags_allowed_list`] for the array form).
pub fn strip_tags_allowed(s: &str, allowed_tags: &str) -> String {
    strip_tags_ex(s, Some(allowed_tags))
}

/// PHP `strip_tags( $s, [ 'a', 'strong' ] )` (array form: each name becomes `<name>`).
pub fn strip_tags_allowed_list<S: AsRef<str>>(s: &str, allowed_tags: &[S]) -> String {
    let allow: String = allowed_tags
        .iter()
        .map(|t| format!("<{}>", t.as_ref()))
        .collect();
    strip_tags_ex(s, Some(&allow))
}

/// `php_tag_find()`: normalizes the buffered tag (`<a href="x">` → `<a>`, `</p>` → `<p>`,
/// `<br/>` → `<br>`) and looks it up in the lower-cased allow string.
fn php_tag_find(tag: &[u8], set: &[u8]) -> bool {
    if tag.is_empty() {
        return false;
    }
    let at = |i: usize| -> u8 { tag.get(i).copied().unwrap_or(0).to_ascii_lowercase() };
    let mut norm: Vec<u8> = Vec::with_capacity(tag.len() + 1);
    let mut state = 0;
    let mut t = 0usize;
    let mut c = at(0);
    loop {
        match c {
            b'<' => norm.push(c),
            b'>' | 0 => break,
            _ => {
                if !is_c_space(c) {
                    if state == 0 {
                        state = 1;
                    }
                    let prev = if t > 0 { at(t - 1) } else { 0 };
                    if c != b'/' || (prev != b'<' && at(t + 1) != b'>') {
                        norm.push(c);
                    }
                } else if state == 1 {
                    break;
                }
            }
        }
        t += 1;
        c = at(t);
    }
    norm.push(b'>');
    set.windows(norm.len()).any(|w| w == norm.as_slice())
}

/// `php_strip_tags_ex( $s, $allow, allow_tag_spaces = false )`: the state machine behind
/// `strip_tags()`. With `allow`, the text of each tag is buffered and copied to the output
/// when [`php_tag_find`] finds it in the allow string.
pub fn strip_tags_ex(s: &str, allow: Option<&str>) -> String {
    let buf = s.as_bytes();
    let end = buf.len();
    let at = |i: usize| -> u8 { if i < end { buf[i] } else { 0 } };
    let allow_lc: Option<Vec<u8>> = allow.map(|a| a.as_bytes().to_ascii_lowercase());
    let mut tbuf: Vec<u8> = Vec::new();
    let mut out: Vec<u8> = Vec::with_capacity(end);
    let mut p = 0usize;
    let mut depth: i32 = 0;
    let mut in_q: u8 = 0;
    let mut state = 0u8;
    let mut lc: u8 = 0;
    let mut br: i32 = 0;
    let mut is_xml = false;

    while p < end {
        let c = buf[p];
        match state {
            0 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_c_space(at(p + 1)) {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                        if allow_lc.is_some() {
                            tbuf.push(b'<');
                        }
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            },
            1 => {
                // `reg_char_1`: buffer the character of the tag being read.
                let mut reg_char = false;
                match c {
                    0 => {}
                    b'<' => {
                        if in_q != 0 {
                        } else if is_c_space(at(p + 1)) {
                            reg_char = true;
                        } else {
                            depth += 1;
                        }
                    }
                    b'>' => {
                        if depth > 0 {
                            depth -= 1;
                        } else if in_q != 0 {
                        } else {
                            lc = b'>';
                            if is_xml && p >= 1 && buf[p - 1] == b'-' {
                                // stay in state 1
                            } else {
                                in_q = 0;
                                state = 0;
                                is_xml = false;
                                if let Some(set) = &allow_lc {
                                    tbuf.push(b'>');
                                    if php_tag_find(&tbuf, set) {
                                        out.extend_from_slice(&tbuf);
                                    }
                                    tbuf.clear();
                                }
                            }
                        }
                    }
                    b'"' | b'\'' => {
                        if p != 0 && (in_q == 0 || c == in_q) {
                            in_q = if in_q != 0 { 0 } else { c };
                        }
                        reg_char = true;
                    }
                    b'!' => {
                        if p >= 1 && buf[p - 1] == b'<' {
                            state = 3;
                            lc = c;
                        } else {
                            reg_char = true;
                        }
                    }
                    b'?' => {
                        if p >= 1 && buf[p - 1] == b'<' {
                            br = 0;
                            state = 2;
                        } else {
                            reg_char = true;
                        }
                    }
                    _ => reg_char = true,
                }
                if reg_char && allow_lc.is_some() {
                    tbuf.push(c);
                }
            }
            2 => match c {
                b'(' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b'(';
                        br += 1;
                    }
                }
                b')' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b')';
                        br -= 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else if br == 0 && p >= 1 && lc != b'"' && buf[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && buf[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                    }
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && (buf[p - 1] == b'm' || buf[p - 1] == b'M')
                        && (buf[p - 2] == b'x' || buf[p - 2] == b'X')
                        && buf[p - 3] == b'?'
                        && buf[p - 4] == b'<' =>
                {
                    state = 1;
                    is_xml = true;
                }
                _ => {}
            },
            3 => match c {
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && buf[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e'
                    if p > 6
                        && buf[p - 1].eq_ignore_ascii_case(&b'p')
                        && buf[p - 2].eq_ignore_ascii_case(&b'y')
                        && buf[p - 3].eq_ignore_ascii_case(&b't')
                        && buf[p - 4].eq_ignore_ascii_case(&b'c')
                        && buf[p - 5].eq_ignore_ascii_case(&b'o')
                        && buf[p - 6].eq_ignore_ascii_case(&b'd') =>
                {
                    state = 1;
                }
                _ => {}
            },
            _ => {
                // state 4: inside <!-- -->
                if c == b'>' && in_q == 0 && p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                    tbuf.clear();
                }
            }
        }
        p += 1;
    }
    let _ = (lc, br);
    to_string(out)
}

/// Quote-style flags for [`htmlspecialchars`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quotes {
    /// `ENT_NOQUOTES`
    None,
    /// `ENT_COMPAT` (double quotes only)
    Double,
    /// `ENT_QUOTES`
    Both,
}

/// Document type for [`htmlspecialchars`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocType {
    /// `ENT_HTML401` (default): `'` → `&#039;`
    Html401,
    /// `ENT_XML1`: `'` → `&#039;`, only XML named entities are recognized
    Xml1,
}

/// PHP `htmlspecialchars( $s, $flags, 'UTF-8', $double_encode )`.
pub fn htmlspecialchars(s: &str, quotes: Quotes, doctype: DocType, double_encode: bool) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        let c = b[i];
        let rep: Option<&str> = match c {
            b'&' => {
                if !double_encode && let Some(len) = valid_entity_len(&b[i..], doctype) {
                    i += len;
                    continue;
                }
                Some("&amp;")
            }
            b'<' => Some("&lt;"),
            b'>' => Some("&gt;"),
            b'"' if quotes != Quotes::None => Some("&quot;"),
            b'\'' if quotes == Quotes::Both => Some(if doctype == DocType::Xml1 {
                "&apos;"
            } else {
                "&#039;"
            }),
            _ => None,
        };
        if let Some(r) = rep {
            out.push_str(&s[start..i]);
            out.push_str(r);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[start..]);
    out
}

/// Length of a valid entity at the start of `b` (which starts with `&`) per PHP's
/// `double_encode = false` rules, or None.
fn valid_entity_len(b: &[u8], doctype: DocType) -> Option<usize> {
    if b.len() < 2 {
        return None;
    }
    if b[1] == b'#' {
        let mut j = 2;
        let hex = matches!(b.get(2), Some(b'x') | Some(b'X'));
        if hex {
            j = 3;
            if !b.get(j).is_some_and(|c| c.is_ascii_hexdigit()) {
                return None;
            }
        } else if !b.get(j).is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        let start = j;
        while j < b.len()
            && (if hex {
                b[j].is_ascii_hexdigit()
            } else {
                b[j].is_ascii_digit()
            })
        {
            j += 1;
        }
        let digits = std::str::from_utf8(&b[start..j]).ok()?;
        let trimmed = digits.trim_start_matches('0');
        let v = if trimmed.is_empty() {
            0
        } else if trimmed.len() > 8 {
            u64::MAX
        } else {
            u64::from_str_radix(trimmed, if hex { 16 } else { 10 }).unwrap_or(u64::MAX)
        };
        if v > 0x10FFFF {
            return None;
        }
        if b.get(j) != Some(&b';') {
            return None;
        }
        return Some(j + 1);
    }
    let mut j = 1;
    while j < b.len() && b[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 1 || b.get(j) != Some(&b';') {
        return None;
    }
    let name = std::str::from_utf8(&b[1..j]).ok()?;
    let ok = match doctype {
        DocType::Html401 => crate::entities::is_html401_entity(name),
        DocType::Xml1 => matches!(name, "lt" | "gt" | "amp" | "quot" | "apos"),
    };
    ok.then_some(j + 1)
}

/// PHP `ucfirst()` (ASCII only, like PHP).
pub fn ucfirst(s: &str) -> String {
    let mut b = s.as_bytes().to_vec();
    if let Some(f) = b.first_mut() {
        f.make_ascii_uppercase();
    }
    to_string(b)
}

/// PHP `round()` (half away from zero) to an integer.
pub fn php_round(x: f64) -> f64 {
    x.round()
}

/// PHP `mb_substr( $s, $start, $length )` with non-negative arguments.
pub fn mb_substr(s: &str, start: usize, length: usize) -> String {
    s.chars().skip(start).take(length).collect()
}

/// PHP `str_pad( $s, $len, $pad, STR_PAD_LEFT )`.
pub fn str_pad_left(s: &str, len: usize, pad: char) -> String {
    let n = s.len();
    if n >= len {
        return s.to_string();
    }
    let mut out: String = std::iter::repeat_n(pad, len - n).collect();
    out.push_str(s);
    out
}

/// PHP `basename( $path, $suffix )`.
pub fn basename(path: &str, suffix: &str) -> String {
    let p = path.trim_end_matches('/');
    let base = match p.rfind('/') {
        Some(i) => &p[i + 1..],
        None => p,
    };
    if !suffix.is_empty() && base.len() > suffix.len() && base.ends_with(suffix) {
        base[..base.len() - suffix.len()].to_string()
    } else {
        base.to_string()
    }
}

/// PHP `sprintf()` for a single argument (used by `wp_sprintf()` fragments).
///
/// Supports `%%`, argnum `%1$`, flags (`-`, `+`, ` `, `0`, `'c`), width, precision and the
/// conversions `b c d e E f F g G o s u x X`.
pub fn sprintf1(format: &str, arg: &str) -> String {
    let b = format.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[start..i]);
        i += 1;
        if i < b.len() && b[i] == b'%' {
            out.push('%');
            i += 1;
            start = i;
            continue;
        }
        // argnum
        let save = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if !(i < b.len() && b[i] == b'$' && i > save) {
            i = save;
        } else {
            i += 1;
        }
        let mut left = false;
        let mut plus = false;
        let mut pad = ' ';
        loop {
            match b.get(i) {
                Some(b'-') => {
                    left = true;
                    i += 1;
                }
                Some(b'+') => {
                    plus = true;
                    i += 1;
                }
                Some(b'0') => {
                    pad = '0';
                    i += 1;
                }
                Some(b' ') => {
                    pad = ' ';
                    i += 1;
                }
                Some(b'\'') if i + 1 < b.len() => {
                    pad = format[i + 1..].chars().next().unwrap_or(' ');
                    i += 1 + pad.len_utf8();
                }
                _ => break,
            }
        }
        let mut width = 0usize;
        while i < b.len() && b[i].is_ascii_digit() {
            width = width * 10 + (b[i] - b'0') as usize;
            i += 1;
        }
        let mut precision: Option<usize> = None;
        if i < b.len() && b[i] == b'.' {
            i += 1;
            let mut p = 0;
            while i < b.len() && b[i].is_ascii_digit() {
                p = p * 10 + (b[i] - b'0') as usize;
                i += 1;
            }
            precision = Some(p);
        }
        let Some(&conv) = b.get(i) else { break };
        i += 1;
        let ival = rf_core::php::intval(arg);
        let fval = rf_core::php::floatval(arg);
        let mut s = match conv {
            b's' => match precision {
                Some(p) => arg.chars().take(p).collect(),
                None => arg.to_string(),
            },
            b'd' => {
                if plus && ival >= 0 {
                    format!("+{ival}")
                } else {
                    ival.to_string()
                }
            }
            b'u' => (ival as u64).to_string(),
            b'x' => format!("{:x}", ival),
            b'X' => format!("{:X}", ival),
            b'o' => format!("{:o}", ival),
            b'b' => format!("{:b}", ival),
            b'c' => char::from_u32((ival as u32) & 0xff)
                .map(String::from)
                .unwrap_or_default(),
            b'e' | b'E' => {
                let p = precision.unwrap_or(6);
                let s = format!("{:.*e}", p, fval);
                // PHP: 1.0e+1 style exponent
                let s = match s.split_once('e') {
                    Some((m, e)) => {
                        let e: i32 = e.parse().unwrap_or(0);
                        format!("{m}e{}{}", if e < 0 { "-" } else { "+" }, e.abs())
                    }
                    None => s,
                };
                if conv == b'E' { s.to_uppercase() } else { s }
            }
            b'f' | b'F' => {
                let p = precision.unwrap_or(6);
                let s = format!("{:.*}", p, fval);
                if plus && fval >= 0.0 {
                    format!("+{s}")
                } else {
                    s
                }
            }
            b'g' | b'G' => rf_core::php::float_to_string(fval),
            _ => String::new(),
        };
        let len = s.chars().count();
        if len < width {
            let fill: String = std::iter::repeat_n(pad, width - len).collect();
            if left {
                if pad == '0' {
                    s.push_str(&" ".repeat(width - len));
                } else {
                    s.push_str(&fill);
                }
            } else if pad == '0'
                && (s.starts_with('-') || s.starts_with('+'))
                && matches!(conv, b'd' | b'e' | b'E' | b'f' | b'F')
            {
                let (sign, rest) = s.split_at(1);
                s = format!("{sign}{fill}{rest}");
            } else {
                s = format!("{fill}{s}");
            }
        }
        out.push_str(&s);
        start = i;
    }
    if start < format.len() {
        out.push_str(&format[start..]);
    }
    out
}

/// PHP `urldecode()` on bytes (`+` → space, valid `%XX` decoded, others kept).
pub fn urldecode_bytes(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < s.len()
                && s[i + 1].is_ascii_hexdigit()
                && s[i + 2].is_ascii_hexdigit() =>
            {
                let h = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
                out.push(h(s[i + 1]) * 16 + h(s[i + 2]));
                i += 3;
                continue;
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// A PHP array under construction (ordered keys, PHP integer-key normalization).
#[derive(Debug, Clone)]
enum PArr {
    Str(String),
    Arr(Vec<(String, PArr)>),
}

fn php_array_key(k: &str) -> String {
    // "05" stays a string key; "5" / "-5" are integer keys (same text).
    k.to_string()
}

fn next_index(items: &[(String, PArr)]) -> String {
    let mut max: Option<i64> = None;
    for (k, _) in items {
        let is_int = k == "0"
            || (!k.starts_with('0')
                && !k.starts_with("-0")
                && !k.is_empty()
                && k.strip_prefix('-')
                    .unwrap_or(k)
                    .bytes()
                    .all(|c| c.is_ascii_digit())
                && k != "-");
        if is_int && let Ok(v) = k.parse::<i64>() {
            max = Some(max.map_or(v, |m: i64| m.max(v)));
        }
    }
    match max {
        Some(m) => (m + 1).to_string(),
        None => "0".to_string(),
    }
}

fn parr_set(items: &mut Vec<(String, PArr)>, key: Option<&str>, val: PArr) {
    match key {
        None => {
            let k = next_index(items);
            items.push((k, val));
        }
        Some(k) => {
            let k = php_array_key(k);
            match items.iter_mut().find(|(ek, _)| *ek == k) {
                Some(e) => e.1 = val,
                None => items.push((k, val)),
            }
        }
    }
}

fn parr_descend<'a>(
    items: &'a mut Vec<(String, PArr)>,
    key: Option<&str>,
) -> &'a mut Vec<(String, PArr)> {
    let k = match key {
        None => {
            let k = next_index(items);
            items.push((k.clone(), PArr::Arr(Vec::new())));
            k
        }
        Some(k) => {
            let k = php_array_key(k);
            match items.iter().position(|(ek, _)| *ek == k) {
                Some(p) => {
                    if !matches!(items[p].1, PArr::Arr(_)) {
                        items[p].1 = PArr::Arr(Vec::new());
                    }
                }
                None => items.push((k.clone(), PArr::Arr(Vec::new()))),
            }
            k
        }
    };
    let p = items
        .iter()
        .position(|(ek, _)| *ek == k)
        .expect("just inserted");
    match &mut items[p].1 {
        PArr::Arr(a) => a,
        PArr::Str(_) => unreachable!("replaced by an array above"),
    }
}

fn parr_to_value(items: Vec<(String, PArr)>) -> serde_json::Value {
    let sequential = items
        .iter()
        .enumerate()
        .all(|(i, (k, _))| *k == i.to_string());
    let conv = |v: PArr| match v {
        PArr::Str(s) => serde_json::Value::String(s),
        PArr::Arr(a) => parr_to_value(a),
    };
    if sequential && !items.is_empty() {
        serde_json::Value::Array(items.into_iter().map(|(_, v)| conv(v)).collect())
    } else if items.is_empty() {
        serde_json::Value::Array(Vec::new())
    } else {
        serde_json::Value::Object(items.into_iter().map(|(k, v)| (k, conv(v))).collect())
    }
}

/// `php_register_variable_ex()`: registers `name = value` into `root` with PHP's
/// bracket-index and name-mangling rules.
fn register_variable(root: &mut Vec<(String, PArr)>, name: &[u8], value: String) {
    let mut var: Vec<u8> = name.iter().copied().skip_while(|&c| c == b' ').collect();
    let mut bracket: Option<usize> = None;
    for (i, c) in var.iter_mut().enumerate() {
        if *c == b' ' || *c == b'.' {
            *c = b'_';
        } else if *c == b'[' {
            bracket = Some(i);
            break;
        }
    }
    let base_len = bracket.unwrap_or(var.len());
    if base_len == 0 {
        return;
    }
    let lossy = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let Some(mut ip) = bracket else {
        parr_set(root, Some(&lossy(&var)), PArr::Str(value));
        return;
    };
    // Collect indices first, mirroring the C loop.
    let mut indices: Vec<Option<String>> = Vec::new();
    let first = lossy(&var[..base_len]);
    loop {
        ip += 1;
        let index_s = ip;
        let idx: Option<String>;
        if var.get(ip) == Some(&b']') {
            idx = None;
        } else {
            match var[ip.min(var.len())..].iter().position(|&c| c == b']') {
                None => {
                    if indices.is_empty() {
                        // Not an index: un-terminate the variable name.
                        let mut plain = var[..base_len].to_vec();
                        plain.push(b'_');
                        for &c in &var[index_s.min(var.len())..] {
                            plain.push(if c == b' ' || c == b'.' || c == b'[' {
                                b'_'
                            } else {
                                c
                            });
                        }
                        parr_set(root, Some(&lossy(&plain)), PArr::Str(value));
                        return;
                    }
                    break;
                }
                Some(p) => {
                    let end = ip + p;
                    idx = Some(lossy(&var[index_s..end]));
                    ip = end;
                }
            }
        }
        indices.push(idx);
        ip += 1;
        if var.get(ip) == Some(&b'[') {
            continue;
        }
        break;
    }
    // Descend: base, then all but the last index; assign at the last one.
    let mut cur = parr_descend(root, Some(&first));
    let last = indices.pop().expect("at least one index");
    for idx in &indices {
        cur = parr_descend(cur, idx.as_deref());
    }
    parr_set(cur, last.as_deref(), PArr::Str(value));
}

/// PHP `parse_str( $string, $result )`: `a=1&b[]=2&c[x][y]=3` → nested arrays (sequential
/// arrays become JSON lists), including PHP's name mangling (`a.b` / `a b` → `a_b`,
/// unterminated `[`).
pub fn parse_str(input: &str) -> serde_json::Value {
    let mut root: Vec<(String, PArr)> = Vec::new();
    for pair in input.as_bytes().split(|&c| c == b'&') {
        if pair.is_empty() {
            continue;
        }
        let (name, value) = match pair.iter().position(|&c| c == b'=') {
            Some(p) => (&pair[..p], &pair[p + 1..]),
            None => (pair, &b""[..]),
        };
        let name = urldecode_bytes(name);
        let value = String::from_utf8_lossy(&urldecode_bytes(value)).into_owned();
        register_variable(&mut root, &name, value);
    }
    parr_to_value(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_tags_cases() {
        assert_eq!(strip_tags("a<b>c</b>d"), "acd");
        assert_eq!(strip_tags("a < b"), "a < b");
        assert_eq!(strip_tags("x<!-- c -->y"), "xy");
        assert_eq!(strip_tags("1 <2"), "1 ");
        assert_eq!(strip_tags("<a title=\">\">t</a>"), "t");
        assert_eq!(strip_tags("<?php echo 1; ?>z"), "z");
        assert_eq!(strip_tags("a > b"), "a > b");
    }

    #[test]
    fn specialchars() {
        assert_eq!(
            htmlspecialchars("a&b<'\"", Quotes::Both, DocType::Html401, true),
            "a&amp;b&lt;&#039;&quot;"
        );
        assert_eq!(
            htmlspecialchars(
                "&amp; &hellip; &apos; &#0; &#x110000;",
                Quotes::Both,
                DocType::Html401,
                false
            ),
            "&amp; &hellip; &amp;apos; &#0; &amp;#x110000;"
        );
    }

    #[test]
    fn strtr_longest() {
        assert_eq!(
            strtr(
                "Hi all",
                &[("Hi", "Hello"), ("H", "X"), ("all", "everyone")]
            ),
            "Hello everyone"
        );
    }

    #[test]
    fn sprintf_basic() {
        assert_eq!(sprintf1("%s and more", "x"), "x and more");
        assert_eq!(sprintf1("%05d", "42"), "00042");
        assert_eq!(sprintf1("%.2f", "3.14159"), "3.14");
        assert_eq!(sprintf1("%'*10s", "abc"), "*******abc");
        assert_eq!(sprintf1("%-5s|", "ab"), "ab   |");
    }

    #[test]
    fn slashes() {
        assert_eq!(stripslashes("a\\'b\\\\c"), "a'b\\c");
        assert_eq!(addslashes("a'b\"c\\"), "a\\'b\\\"c\\\\");
        assert_eq!(stripcslashes("a\\x41\\101\\n"), "aAA\n");
    }
}
