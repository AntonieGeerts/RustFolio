//! Parser for PHP *data* files — files of the form `<?php return array( ... );` such as
//! `wp-includes/blocks/blocks-json.php`, `wp-includes/assets/script-loader-packages.php`,
//! `wp-includes/js/dist/*.asset.php` and `*.l10n.php` translation files.
//!
//! Supports `array()`/`[]` literals, `key => value`, single/double-quoted strings,
//! integers, floats, `true`/`false`/`null`, comments, trailing commas, and `.` string
//! concatenation of literals. RustFolio never *executes* PHP; this only reads data.

use crate::Value;
use serde_json::{Map, Number};

#[derive(Debug, Clone, PartialEq)]
pub struct PhpParseError {
    pub pos: usize,
    pub msg: String,
}

impl std::fmt::Display for PhpParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PHP data parse error at byte {}: {}", self.pos, self.msg)
    }
}
impl std::error::Error for PhpParseError {}

/// Parse a full PHP data file (`<?php return <expr>;`).
pub fn parse_php_return(src: &str) -> Result<Value, PhpParseError> {
    let mut p = P { s: src.as_bytes(), i: 0 };
    p.ws();
    if p.starts("<?php") {
        p.i += 5;
    }
    p.ws();
    if p.starts_kw("declare") {
        // declare(strict_types=1);
        while p.i < p.s.len() && p.s[p.i] != b';' {
            p.i += 1;
        }
        p.i += 1;
        p.ws();
    }
    if p.starts_kw("return") {
        p.i += 6;
    }
    p.ws();
    p.expr()
}

/// Parse a single PHP literal expression.
pub fn parse_php_literal(src: &str) -> Result<Value, PhpParseError> {
    let mut p = P { s: src.as_bytes(), i: 0 };
    p.ws();
    p.expr()
}

/// Read and parse a PHP data file.
pub fn read_php_data_file(path: &std::path::Path) -> Result<Value, PhpParseError> {
    let src = std::fs::read_to_string(path).map_err(|e| PhpParseError { pos: 0, msg: format!("{}: {e}", path.display()) })?;
    parse_php_return(&src)
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> P<'a> {
    fn err<T>(&self, msg: &str) -> Result<T, PhpParseError> {
        Err(PhpParseError { pos: self.i, msg: msg.to_string() })
    }
    fn starts(&self, t: &str) -> bool {
        self.s[self.i..].starts_with(t.as_bytes())
    }
    fn starts_kw(&self, kw: &str) -> bool {
        let n = kw.len();
        self.s.len() >= self.i + n
            && self.s[self.i..self.i + n].eq_ignore_ascii_case(kw.as_bytes())
            && self.s.get(self.i + n).is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
    }
    fn ws(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.starts("//") || self.starts("#") && !self.starts("#[") {
                while self.i < self.s.len() && self.s[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if self.starts("/*") {
                match self.s[self.i + 2..].windows(2).position(|w| w == b"*/") {
                    Some(p) => self.i += p + 4,
                    None => self.i = self.s.len(),
                }
            } else {
                break;
            }
        }
    }
    fn expr(&mut self) -> Result<Value, PhpParseError> {
        let mut v = self.primary()?;
        loop {
            self.ws();
            if self.i < self.s.len() && self.s[self.i] == b'.' && !self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
                self.ws();
                let r = self.primary()?;
                let l = crate::php::to_php_string(&v);
                v = Value::String(l + &crate::php::to_php_string(&r));
            } else {
                break;
            }
        }
        Ok(v)
    }
    fn primary(&mut self) -> Result<Value, PhpParseError> {
        self.ws();
        if self.i >= self.s.len() {
            return self.err("unexpected end");
        }
        let c = self.s[self.i];
        if self.starts_kw("array") {
            self.i += 5;
            self.ws();
            if self.s.get(self.i) != Some(&b'(') {
                return self.err("expected ( after array");
            }
            self.i += 1;
            return self.array(b')');
        }
        if c == b'[' {
            self.i += 1;
            return self.array(b']');
        }
        if c == b'\'' {
            return self.single().map(Value::String);
        }
        if c == b'"' {
            return self.double().map(Value::String);
        }
        if c == b'-' || c == b'+' || c.is_ascii_digit() || c == b'.' {
            return self.number();
        }
        if self.starts_kw("true") {
            self.i += 4;
            return Ok(Value::Bool(true));
        }
        if self.starts_kw("false") {
            self.i += 5;
            return Ok(Value::Bool(false));
        }
        if self.starts_kw("null") {
            self.i += 4;
            return Ok(Value::Null);
        }
        if c == b'(' {
            self.i += 1;
            let v = self.expr()?;
            self.ws();
            if self.s.get(self.i) == Some(&b')') {
                self.i += 1;
            }
            return Ok(v);
        }
        self.err("unsupported PHP expression")
    }
    fn number(&mut self) -> Result<Value, PhpParseError> {
        let start = self.i;
        if matches!(self.s[self.i], b'-' | b'+') {
            self.i += 1;
        }
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || matches!(self.s[self.i], b'.' | b'_')) {
            if (self.s[self.i] == b'e' || self.s[self.i] == b'E') && matches!(self.s.get(self.i + 1), Some(b'-') | Some(b'+')) {
                self.i += 1;
            }
            self.i += 1;
        }
        let t = std::str::from_utf8(&self.s[start..self.i]).unwrap().replace('_', "");
        if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            return i64::from_str_radix(h, 16).map(Value::from).or_else(|_| self.err("bad hex"));
        }
        if let Ok(n) = t.parse::<i64>() {
            return Ok(Value::from(n));
        }
        match t.parse::<f64>() {
            Ok(f) => Ok(Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)),
            Err(_) => self.err("bad number"),
        }
    }
    fn single(&mut self) -> Result<String, PhpParseError> {
        self.i += 1;
        let mut out = Vec::new();
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c == b'\\' && matches!(self.s.get(self.i + 1), Some(b'\'') | Some(b'\\')) {
                out.push(self.s[self.i + 1]);
                self.i += 2;
                continue;
            }
            if c == b'\'' {
                self.i += 1;
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            out.push(c);
            self.i += 1;
        }
        self.err("unterminated string")
    }
    fn double(&mut self) -> Result<String, PhpParseError> {
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c == b'"' {
                self.i += 1;
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            if c == b'\\' {
                let n = self.s.get(self.i + 1).copied().unwrap_or(b'\\');
                self.i += 2;
                match n {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'v' => out.push(0x0b),
                    b'e' => out.push(0x1b),
                    b'f' => out.push(0x0c),
                    b'0'..=b'7' => {
                        let mut v = (n - b'0') as u32;
                        let mut k = 0;
                        while k < 2 && self.i < self.s.len() && (b'0'..=b'7').contains(&self.s[self.i]) {
                            v = v * 8 + (self.s[self.i] - b'0') as u32;
                            self.i += 1;
                            k += 1;
                        }
                        out.push(v as u8);
                    }
                    b'x' => {
                        let mut v = 0u32;
                        let mut k = 0;
                        while k < 2 && self.i < self.s.len() && self.s[self.i].is_ascii_hexdigit() {
                            v = v * 16 + (self.s[self.i] as char).to_digit(16).unwrap();
                            self.i += 1;
                            k += 1;
                        }
                        out.push(v as u8);
                    }
                    b'u' if self.s.get(self.i) == Some(&b'{') => {
                        let end = self.s[self.i..].iter().position(|c| *c == b'}').map(|p| self.i + p).unwrap_or(self.i);
                        let hex = std::str::from_utf8(&self.s[self.i + 1..end]).unwrap_or("");
                        if let Some(ch) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        self.i = end + 1;
                    }
                    b'\\' | b'"' | b'$' => out.push(n),
                    other => {
                        out.push(b'\\');
                        out.push(other);
                    }
                }
                continue;
            }
            if c == b'$' && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_' || *c == b'{') {
                return self.err("variable interpolation not supported");
            }
            out.push(c);
            self.i += 1;
        }
        self.err("unterminated string")
    }
    fn array(&mut self, close: u8) -> Result<Value, PhpParseError> {
        let mut entries: Vec<(Option<String>, Value)> = Vec::new();
        loop {
            self.ws();
            if self.i >= self.s.len() {
                return self.err("unterminated array");
            }
            if self.s[self.i] == close {
                self.i += 1;
                break;
            }
            let first = self.expr()?;
            self.ws();
            if self.starts("=>") {
                self.i += 2;
                let val = self.expr()?;
                let key = match &first {
                    Value::String(s) => s.clone(),
                    Value::Bool(b) => (*b as i64).to_string(),
                    Value::Null => String::new(),
                    Value::Number(n) => n.as_i64().map(|i| i.to_string()).unwrap_or_else(|| (n.as_f64().unwrap_or(0.0) as i64).to_string()),
                    _ => return self.err("bad array key"),
                };
                entries.push((Some(key), val));
            } else {
                entries.push((None, first));
            }
            self.ws();
            if self.i < self.s.len() && self.s[self.i] == b',' {
                self.i += 1;
            }
        }
        // assign implicit keys like PHP
        let mut next: i64 = 0;
        let mut keyed: Vec<(String, Value)> = Vec::with_capacity(entries.len());
        for (k, v) in entries {
            let key = match k {
                Some(k) => {
                    if let Ok(n) = k.parse::<i64>()
                        && n.to_string() == k && n >= next {
                            next = n + 1;
                        }
                    k
                }
                None => {
                    let k = next.to_string();
                    next += 1;
                    k
                }
            };
            if let Some(slot) = keyed.iter_mut().find(|(ek, _)| *ek == key) {
                slot.1 = v;
            } else {
                keyed.push((key, v));
            }
        }
        let is_list = keyed.iter().enumerate().all(|(i, (k, _))| *k == i.to_string());
        if is_list {
            Ok(Value::Array(keyed.into_iter().map(|(_, v)| v).collect()))
        } else {
            let mut m = Map::new();
            for (k, v) in keyed {
                m.insert(k, v);
            }
            Ok(Value::Object(m))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn parses_asset_file() {
        let v = parse_php_return("<?php return array('dependencies' => array('react', 'wp-i18n'), 'version' => 'abc', 'n' => -1.5, 'b' => true, 'x' => null, 5 => 'five', 'six', /* c */ 'k' => \"a\\tb\" . 'c', );").unwrap();
        assert_eq!(v, json!({"dependencies":["react","wp-i18n"],"version":"abc","n":-1.5,"b":true,"x":null,"5":"five","6":"six","k":"a\tbc"}));
        assert_eq!(parse_php_return("<?php return [];").unwrap(), json!([]));
    }
    #[test]
    fn parses_real_wp_files() {
        let root = crate::testing::web_root();
        let v = read_php_data_file(&root.join("wp-includes/blocks/blocks-json.php")).unwrap();
        assert_eq!(v["paragraph"]["name"], json!("core/paragraph"));
        let v = read_php_data_file(&root.join("wp-includes/assets/script-loader-packages.php")).unwrap();
        assert!(v["api-fetch.js"]["dependencies"].is_array());
    }
}
