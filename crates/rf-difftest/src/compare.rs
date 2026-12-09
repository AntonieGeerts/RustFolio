//! Comparison of two normalized responses: status, headers, body (HTML/XML token diff,
//! JSON structural diff with paths, text line diff).

use crate::http::Fetched;
use crate::normalize::{Normalizer, Window};
use crate::tokenize::{self, Kind, Token};
use serde::Serialize;
use serde_json::Value;
use similar::{Algorithm, DiffOp, TextDiff};
use std::time::{Duration, Instant};

/// Headers never compared (transport-level or server-specific).
pub const IGNORED_HEADERS: &[&str] = &[
    "date",
    "connection",
    "content-length",
    "transfer-encoding",
    "keep-alive",
    "x-powered-by",
    "server",
    "host",
    "content-encoding",
    "accept-ranges",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum BodyKind {
    Html,
    Xml,
    Json,
    Text,
    Binary,
    /// A ZIP archive (theme export, …): compared as its entry listing (name, CRC-32, size), so
    /// that the entries' modification times ("now") do not matter.
    Zip,
    Empty,
}

impl BodyKind {
    pub fn ext(self) -> &'static str {
        match self {
            BodyKind::Html => "html",
            BodyKind::Xml => "xml",
            BodyKind::Json => "json",
            BodyKind::Text => "txt",
            BodyKind::Binary => "bin",
            BodyKind::Zip => "zip.txt",
            BodyKind::Empty => "txt",
        }
    }
}

/// Classify a body by Content-Type, falling back to sniffing.
pub fn body_kind(content_type: &str, body: &[u8]) -> BodyKind {
    if body.is_empty() {
        return BodyKind::Empty;
    }
    if body.starts_with(b"PK\x03\x04") && zip_listing(body).is_some() {
        return BodyKind::Zip;
    }
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("json") || ct.contains("javascript") && body.first() == Some(&b'/') {
        return BodyKind::Json;
    }
    if ct.contains("html") {
        return BodyKind::Html;
    }
    if ct.contains("xml") || ct.contains("rss") || ct.contains("atom") || ct.contains("xsl") {
        return BodyKind::Xml;
    }
    if ct.starts_with("image/")
        || ct.starts_with("audio/")
        || ct.starts_with("video/")
        || ct.contains("octet-stream")
        || ct.contains("pdf")
        || ct.contains("zip")
        || ct.contains("font")
    {
        return BodyKind::Binary;
    }
    if std::str::from_utf8(body).is_err() {
        return BodyKind::Binary;
    }
    let t = String::from_utf8_lossy(&body[..body.len().min(256)])
        .trim_start()
        .to_string();
    if t.starts_with("<?xml") {
        BodyKind::Xml
    } else if t.starts_with('<') {
        BodyKind::Html
    } else if (t.starts_with('{') || t.starts_with('['))
        && serde_json::from_slice::<Value>(body).is_ok()
    {
        BodyKind::Json
    } else {
        BodyKind::Text
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HeaderDiff {
    pub name: String,
    pub php: Vec<String>,
    pub rs: Vec<String>,
}

/// Result of comparing one request on both servers.
#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    pub status_php: u16,
    pub status_rs: u16,
    pub status_match: bool,
    pub header_diffs: Vec<HeaderDiff>,
    pub body_kind: BodyKind,
    /// Normalized bodies are byte-identical.
    pub body_identical: bool,
    /// Similarity in percent (100 = identical after normalization).
    pub similarity: f64,
    /// Human description of the first difference (status, header or body).
    pub first_diff: Option<String>,
    /// JSON: list of differing paths (capped).
    pub json_paths: Vec<String>,
    /// The normalized bodies differ only in the order of their parts (JSON array elements,
    /// markup lines): typically rows that tie on the requested `orderby`, which MySQL returns
    /// in an unspecified order that differs between two copies of the same database.
    pub reorder_only: bool,
    pub error_php: Option<String>,
    pub error_rs: Option<String>,
    /// Normalized bodies (kept for diff files).
    #[serde(skip)]
    pub norm_php: String,
    #[serde(skip)]
    pub norm_rs: String,
}

impl Comparison {
    pub fn is_match(&self) -> bool {
        self.status_match
            && self.header_diffs.is_empty()
            && self.body_identical
            && self.error_php.is_none()
            && self.error_rs.is_none()
    }

    /// [`Comparison::is_match`], but a body that differs only in ordering also counts
    /// (`--allow-reorder`).
    pub fn is_match_allowing_reorder(&self) -> bool {
        self.status_match
            && self.header_diffs.is_empty()
            && (self.body_identical || self.reorder_only)
            && self.error_php.is_none()
            && self.error_rs.is_none()
    }
}

/// Compare two fetches of the same request.
pub fn compare(n: &Normalizer, php: &Fetched, rs: &Fetched) -> Comparison {
    compare_ext(n, php, rs, &[])
}

/// Headers additionally ignored for static files (file-system metadata of the copies differ).
pub const STATIC_IGNORED_HEADERS: &[&str] = &["etag", "last-modified", "cache-control", "expires"];

/// [`compare`] with extra header names to ignore (lower-case).
pub fn compare_ext(
    n: &Normalizer,
    php: &Fetched,
    rs: &Fetched,
    extra_ignore: &[&str],
) -> Comparison {
    let w = Window::new(
        php.started.min(rs.started),
        php.ended.max(rs.ended),
        n.opts.now_slack,
    );
    let status_match = php.status == rs.status;
    let header_diffs = compare_headers(n, php, rs, w, extra_ignore);
    let kind_php = body_kind(php.content_type(), &php.body);
    let kind_rs = body_kind(rs.content_type(), &rs.body);
    let kind = if kind_php == BodyKind::Empty {
        kind_rs
    } else {
        kind_php
    };
    let (norm_php, norm_rs) = if kind == BodyKind::Zip {
        let list = |b: &[u8]| {
            zip_listing(b)
                .unwrap_or_else(|| format!("<not a zip: {} bytes md5 {}>", b.len(), md5_bytes(b)))
        };
        (list(&php.body), list(&rs.body))
    } else if kind == BodyKind::Binary {
        (
            format!(
                "<binary {} bytes md5 {}>",
                php.body.len(),
                md5_bytes(&php.body)
            ),
            format!(
                "<binary {} bytes md5 {}>",
                rs.body.len(),
                md5_bytes(&rs.body)
            ),
        )
    } else {
        (
            n.body(0, &php.body_text(), w),
            n.body(1, &rs.body_text(), w),
        )
    };
    let identical = norm_php == norm_rs;
    let reorder_only =
        !identical && kind != BodyKind::Binary && same_up_to_order(kind, &norm_php, &norm_rs);
    let mut json_paths = Vec::new();
    let (similarity, body_diff) = if identical {
        (100.0, None)
    } else {
        match kind {
            BodyKind::Html | BodyKind::Xml => {
                markup_diff(&norm_php, &norm_rs, kind == BodyKind::Xml)
            }
            BodyKind::Json => match (parse_json(&norm_php), parse_json(&norm_rs)) {
                (Some(a), Some(b)) => {
                    let mut diffs = Vec::new();
                    let (eq, total) = json_diff("$", &a, &b, &mut diffs);
                    let first = diffs.first().cloned().unwrap_or_else(|| "JSON values equal; serialization differs (escaping/whitespace/number format)".into());
                    json_paths = diffs.into_iter().take(200).collect();
                    let sim = if total == 0 {
                        100.0
                    } else {
                        100.0 * eq as f64 / total as f64
                    };
                    (
                        if json_paths.is_empty() {
                            text_similarity(&norm_php, &norm_rs)
                        } else {
                            sim
                        },
                        Some(first),
                    )
                }
                _ => text_diff_first(&norm_php, &norm_rs),
            },
            _ => text_diff_first(&norm_php, &norm_rs),
        }
    };
    let first_diff = if let (Some(e), _) | (_, Some(e)) = (&php.error, &rs.error) {
        Some(format!("transport error: {e}"))
    } else if !status_match {
        Some(format!("status {} vs {}", php.status, rs.status))
    } else if let Some(h) = header_diffs.first() {
        if body_diff.is_some() {
            body_diff.clone()
        } else {
            Some(format!("header {}: {:?} vs {:?}", h.name, h.php, h.rs))
        }
    } else {
        body_diff.clone()
    };
    Comparison {
        status_php: php.status,
        status_rs: rs.status,
        status_match,
        header_diffs,
        body_kind: kind,
        body_identical: identical,
        similarity: (similarity * 100.0).round() / 100.0,
        first_diff,
        json_paths,
        reorder_only,
        error_php: php.error.clone(),
        error_rs: rs.error.clone(),
        norm_php,
        norm_rs,
    }
}

/// True when two (different) normalized bodies contain the same parts in a different order:
/// JSON values whose arrays are equal as multisets, otherwise the same multiset of lines
/// (markup is split at tag boundaries first).
pub fn same_up_to_order(kind: BodyKind, a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if kind == BodyKind::Json
        && let (Some(x), Some(y)) = (parse_json(a), parse_json(b))
    {
        return canonical_json(&x) == canonical_json(&y);
    }
    let (a, b) = match kind {
        BodyKind::Html | BodyKind::Xml => (split_markup(a), split_markup(b)),
        _ => (a.to_string(), b.to_string()),
    };
    let mut la: Vec<&str> = a.lines().map(str::trim).collect();
    let mut lb: Vec<&str> = b.lines().map(str::trim).collect();
    la.sort_unstable();
    lb.sort_unstable();
    la == lb
}

/// Serialization of a JSON value with every array sorted (object key order kept).
fn canonical_json(v: &Value) -> String {
    match v {
        Value::Array(items) => {
            let mut parts: Vec<String> = items.iter().map(canonical_json).collect();
            parts.sort_unstable();
            format!("[{}]", parts.join(","))
        }
        Value::Object(m) => {
            let parts: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}:{}", Value::String(k.clone()), canonical_json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        other => other.to_string(),
    }
}

/// Entry listing of a ZIP archive from its central directory: one line per entry,
/// `name crc32 uncompressed-size` (timestamps and compression details left out).
pub fn zip_listing(b: &[u8]) -> Option<String> {
    let u16_at = |i: usize| -> Option<usize> {
        b.get(i..i + 2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]) as usize)
    };
    let u32_at = |i: usize| -> Option<u32> {
        b.get(i..i + 4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    };
    // End of central directory: the last "PK\x05\x06" within the trailing 64 KiB + 22 bytes.
    let min = b.len().saturating_sub(65_557);
    let eocd = (min..b.len().saturating_sub(21))
        .rev()
        .find(|&i| b[i..].starts_with(b"PK\x05\x06"))?;
    let count = u16_at(eocd + 10)?;
    let mut p = u32_at(eocd + 16)? as usize;
    let mut out = String::new();
    for _ in 0..count {
        if !b.get(p..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let crc = u32_at(p + 16)?;
        let size = u32_at(p + 24)?;
        let (nl, el, cl) = (u16_at(p + 28)?, u16_at(p + 30)?, u16_at(p + 32)?);
        let name = String::from_utf8_lossy(b.get(p + 46..p + 46 + nl)?);
        out.push_str(&format!("{name} crc32={crc:08x} size={size}\n"));
        p += 46 + nl + el + cl;
    }
    Some(out)
}

fn md5_bytes(b: &[u8]) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(b);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn compare_headers(
    n: &Normalizer,
    php: &Fetched,
    rs: &Fetched,
    w: Window,
    extra_ignore: &[&str],
) -> Vec<HeaderDiff> {
    let mut names: Vec<String> = Vec::new();
    for (k, _) in php.headers.iter().chain(rs.headers.iter()) {
        if !IGNORED_HEADERS.contains(&k.as_str())
            && !extra_ignore.contains(&k.as_str())
            && !n.opts.ignore_headers.iter().any(|h| h == k)
            && !names.contains(k)
        {
            names.push(k.clone());
        }
    }
    let mut out = Vec::new();
    for name in names {
        let a: Vec<String> = header_values(n, 0, php, &name, w);
        let b: Vec<String> = header_values(n, 1, rs, &name, w);
        let eq = if name == "set-cookie" {
            // Cookie order is not significant.
            let mut x = a.clone();
            let mut y = b.clone();
            x.sort();
            y.sort();
            x == y
        } else if name == "content-type" {
            a.iter()
                .map(|s| s.to_ascii_lowercase().replace(' ', ""))
                .collect::<Vec<_>>()
                == b.iter()
                    .map(|s| s.to_ascii_lowercase().replace(' ', ""))
                    .collect::<Vec<_>>()
        } else {
            a == b
        };
        if !eq {
            out.push(HeaderDiff {
                name,
                php: a,
                rs: b,
            });
        }
    }
    out
}

/// Normalized values of one header. `Vary: Accept-Encoding` is added by compressing web
/// servers (not by WordPress) and is dropped.
fn header_values(n: &Normalizer, side: usize, f: &Fetched, name: &str, w: Window) -> Vec<String> {
    let mut v: Vec<String> = f
        .header_all(name)
        .iter()
        .map(|v| n.header(side, name, v, w))
        .collect();
    if name == "vary" {
        v = v
            .into_iter()
            .map(|x| {
                x.split(',')
                    .map(str::trim)
                    .filter(|t| !t.eq_ignore_ascii_case("accept-encoding") && !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|x| !x.is_empty())
            .collect();
    }
    v
}

fn parse_json(s: &str) -> Option<Value> {
    let t = s.trim_start_matches('\u{feff}').trim();
    serde_json::from_str(t).ok().or_else(|| {
        // JSONP: cb(...)
        let open = t.find('(')?;
        let close = t.rfind(')')?;
        serde_json::from_str(&t[open + 1..close]).ok()
    })
}

/// Structural JSON diff. Returns (#equal leaves, #total leaves) and pushes descriptions.
pub fn json_diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) -> (usize, usize) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut eq = 0;
            let mut total = 0;
            for (k, va) in x {
                let p = format!("{path}.{}", json_key(k));
                match y.get(k) {
                    Some(vb) => {
                        let (e, t) = json_diff(&p, va, vb, out);
                        eq += e;
                        total += t;
                    }
                    None => {
                        out.push(format!("{p}: only in php ({})", short_json(va)));
                        total += leaves(va);
                    }
                }
            }
            for (k, vb) in y {
                if !x.contains_key(k) {
                    out.push(format!(
                        "{path}.{}: only in rs ({})",
                        json_key(k),
                        short_json(vb)
                    ));
                    total += leaves(vb);
                }
            }
            let xk: Vec<&String> = x.keys().filter(|k| y.contains_key(*k)).collect();
            let yk: Vec<&String> = y.keys().filter(|k| x.contains_key(*k)).collect();
            if xk != yk {
                out.push(format!(
                    "{path}: key order differs (php: {} / rs: {})",
                    key_list(&xk),
                    key_list(&yk)
                ));
            }
            (eq, total.max(1))
        }
        (Value::Array(x), Value::Array(y)) => {
            let mut eq = 0;
            let mut total = 0;
            for i in 0..x.len().max(y.len()) {
                let p = format!("{path}[{i}]");
                match (x.get(i), y.get(i)) {
                    (Some(va), Some(vb)) => {
                        let (e, t) = json_diff(&p, va, vb, out);
                        eq += e;
                        total += t;
                    }
                    (Some(va), None) => {
                        out.push(format!("{p}: only in php ({})", short_json(va)));
                        total += leaves(va);
                    }
                    (None, Some(vb)) => {
                        out.push(format!("{p}: only in rs ({})", short_json(vb)));
                        total += leaves(vb);
                    }
                    (None, None) => {}
                }
            }
            if x.is_empty() && y.is_empty() {
                return (1, 1);
            }
            (eq, total.max(1))
        }
        _ => {
            if a == b {
                (1, 1)
            } else {
                out.push(format!("{path}: {} vs {}", short_json(a), short_json(b)));
                (0, 1)
            }
        }
    }
}

fn json_key(k: &str) -> String {
    if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        k.to_string()
    } else {
        format!("[{}]", serde_json::to_string(k).unwrap_or_default())
    }
}

fn key_list(k: &[&String]) -> String {
    let s: Vec<&str> = k.iter().take(8).map(|s| s.as_str()).collect();
    let more = if k.len() > 8 { ",…" } else { "" };
    format!("{}{more}", s.join(","))
}

fn leaves(v: &Value) -> usize {
    match v {
        Value::Object(m) => m.values().map(leaves).sum::<usize>().max(1),
        Value::Array(a) => a.iter().map(leaves).sum::<usize>().max(1),
        _ => 1,
    }
}

pub fn short_json(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    truncate(&s, 80)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max).collect();
        format!("{t}…")
    }
}

/// Token-level diff of HTML/XML. Returns (similarity %, first diff description).
pub fn markup_diff(a: &str, b: &str, xml: bool) -> (f64, Option<String>) {
    let ta = tokenize::tokenize(a, xml);
    let tb = tokenize::tokenize(b, xml);
    let ra: Vec<&str> = ta.iter().map(|t| t.repr.as_str()).collect();
    let rb: Vec<&str> = tb.iter().map(|t| t.repr.as_str()).collect();
    let deadline = Instant::now() + Duration::from_secs(5);
    let ops = similar::capture_diff_slices_deadline(Algorithm::Myers, &ra, &rb, Some(deadline));
    let total = ra.len().max(rb.len()).max(1);
    let equal: usize = ops
        .iter()
        .map(|op| {
            if let DiffOp::Equal { len, .. } = op {
                *len
            } else {
                0
            }
        })
        .sum();
    let sim = 100.0 * equal as f64 / total as f64;
    let first = ops.iter().find(|op| !matches!(op, DiffOp::Equal { .. }));
    let desc = match first {
        None => {
            Some("token-equal; differs only in whitespace/quoting/attribute formatting".to_string())
        }
        Some(op) => {
            let (old_i, old_len, new_i, new_len) = match *op {
                DiffOp::Delete {
                    old_index,
                    old_len,
                    new_index,
                } => (old_index, old_len, new_index, 0),
                DiffOp::Insert {
                    old_index,
                    new_index,
                    new_len,
                } => (old_index, 0, new_index, new_len),
                DiffOp::Replace {
                    old_index,
                    old_len,
                    new_index,
                    new_len,
                } => (old_index, old_len, new_index, new_len),
                DiffOp::Equal { .. } => unreachable!(),
            };
            Some(describe_token_diff(
                a, &ta, old_i, old_len, b, &tb, new_i, new_len,
            ))
        }
    };
    (if sim >= 100.0 { 99.99 } else { sim }, desc)
}

#[allow(clippy::too_many_arguments)]
fn describe_token_diff(
    a: &str,
    ta: &[Token],
    oi: usize,
    ol: usize,
    b: &str,
    tb: &[Token],
    ni: usize,
    nl: usize,
) -> String {
    let ctx: Vec<&str> = ta[oi.saturating_sub(3)..oi]
        .iter()
        .map(|t| t.repr.as_str())
        .collect();
    let show = |toks: &[Token], i: usize, len: usize| -> String {
        if len == 0 {
            return "∅".to_string();
        }
        let v: Vec<String> = toks[i..(i + len).min(i + 3)]
            .iter()
            .map(|t| truncate(&t.repr, 160))
            .collect();
        let more = if len > 3 {
            format!(" (+{} more)", len - 3)
        } else {
            String::new()
        };
        format!("{}{more}", v.join(" "))
    };
    let line_a = ta
        .get(oi)
        .map(|t| tokenize::line_of(a, t.offset))
        .unwrap_or_else(|| tokenize::line_of(a, a.len()));
    let line_b = tb
        .get(ni)
        .map(|t| tokenize::line_of(b, t.offset))
        .unwrap_or_else(|| tokenize::line_of(b, b.len()));
    let kind = ta
        .get(oi)
        .or(tb.get(ni))
        .map(|t| t.kind)
        .unwrap_or(Kind::Text);
    format!(
        "{} at php L{line_a} / rs L{line_b} after `{}`: php `{}` vs rs `{}`",
        match kind {
            Kind::StartTag | Kind::EndTag => "tag",
            Kind::Text => "text",
            Kind::Comment => "comment",
            _ => "token",
        },
        truncate(&ctx.join(" "), 160),
        show(ta, oi, ol),
        show(tb, ni, nl)
    )
}

fn text_similarity(a: &str, b: &str) -> f64 {
    let d = TextDiff::configure()
        .timeout(Duration::from_secs(5))
        .diff_lines(a, b);
    (d.ratio() as f64 * 100.0).min(99.99)
}

fn text_diff_first(a: &str, b: &str) -> (f64, Option<String>) {
    let d = TextDiff::configure()
        .timeout(Duration::from_secs(5))
        .diff_lines(a, b);
    let sim = (d.ratio() as f64 * 100.0).min(99.99);
    for op in d.ops() {
        if !matches!(op, DiffOp::Equal { .. }) {
            let (oi, ni) = (op.old_range().start, op.new_range().start);
            let la = a.lines().nth(oi).unwrap_or("∅");
            let lb = b.lines().nth(ni).unwrap_or("∅");
            if la == lb {
                break;
            }
            return (
                sim,
                Some(format!(
                    "line php {} / rs {}: php `{}` vs rs `{}`",
                    oi + 1,
                    ni + 1,
                    truncate(la, 160),
                    truncate(lb, 160)
                )),
            );
        }
    }
    (
        sim,
        Some("differs only in trailing whitespace/newlines".into()),
    )
}

/// Split markup at tag boundaries so that line diffs of minified HTML stay readable.
pub fn split_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 16);
    let mut prev = '\0';
    for c in s.chars() {
        if c == '<' && prev == '>' {
            out.push('\n');
        }
        out.push(c);
        prev = c;
    }
    out
}

/// Unified diff (php → rs) of the normalized bodies, prepared for readability per kind.
pub fn unified_diff(c: &Comparison, label: &str) -> String {
    let (a, b) = match c.body_kind {
        BodyKind::Html | BodyKind::Xml => (split_markup(&c.norm_php), split_markup(&c.norm_rs)),
        BodyKind::Json => match (parse_json(&c.norm_php), parse_json(&c.norm_rs)) {
            (Some(x), Some(y)) if x != y => (
                serde_json::to_string_pretty(&x).unwrap_or_default(),
                serde_json::to_string_pretty(&y).unwrap_or_default(),
            ),
            _ => (
                c.norm_php.replace(",\"", ",\n\""),
                c.norm_rs.replace(",\"", ",\n\""),
            ),
        },
        _ => (c.norm_php.clone(), c.norm_rs.clone()),
    };
    let d = TextDiff::configure()
        .timeout(Duration::from_secs(10))
        .diff_lines(&a, &b);
    let mut s = String::new();
    s.push_str(&format!(
        "# {label}\n# status: php {} / rs {}\n",
        c.status_php, c.status_rs
    ));
    for h in &c.header_diffs {
        s.push_str(&format!(
            "# header {}: php {:?} / rs {:?}\n",
            h.name, h.php, h.rs
        ));
    }
    if let Some(f) = &c.first_diff {
        s.push_str(&format!("# first diff: {f}\n"));
    }
    for p in c.json_paths.iter().take(50) {
        s.push_str(&format!("# json: {p}\n"));
    }
    s.push_str(
        &d.unified_diff()
            .context_radius(3)
            .header("php", "rs")
            .to_string(),
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalize::NormOptions;

    fn f(status: u16, ct: &str, body: &str) -> Fetched {
        let now = chrono::Utc::now().timestamp();
        Fetched {
            status,
            headers: vec![
                ("content-type".into(), ct.into()),
                ("date".into(), "x".into()),
            ],
            body: body.as_bytes().to_vec(),
            started: now,
            ended: now,
            ..Default::default()
        }
    }
    fn norm() -> Normalizer {
        Normalizer::new(
            &["http://127.0.0.1:8083".into()],
            &["http://127.0.0.1:8084".into()],
            NormOptions::default(),
        )
    }

    #[test]
    fn identical_after_normalization() {
        let c = compare(
            &norm(),
            &f(
                200,
                "text/html; charset=UTF-8",
                "<a href=\"http://127.0.0.1:8083/\">x</a>",
            ),
            &f(
                200,
                "text/html; charset=UTF-8",
                "<a href=\"http://127.0.0.1:8084/\">x</a>",
            ),
        );
        assert!(c.is_match(), "{c:?}");
        assert_eq!(c.similarity, 100.0);
    }

    #[test]
    fn html_first_diff() {
        let c = compare(
            &norm(),
            &f(200, "text/html", "<div><p>a</p><p>b</p></div>"),
            &f(200, "text/html", "<div><p>a</p><p>c</p></div>"),
        );
        assert!(!c.is_match());
        let d = c.first_diff.unwrap();
        assert!(d.contains("php `b` vs rs `c`"), "{d}");
        assert!(c.similarity > 80.0 && c.similarity < 100.0);
    }

    #[test]
    fn json_paths() {
        let c = compare(
            &norm(),
            &f(
                200,
                "application/json",
                r#"{"a":1,"b":[1,2],"c":{"d":"x"},"e":1}"#,
            ),
            &f(
                200,
                "application/json",
                r#"{"a":1,"b":[1,3],"c":{"d":"x","z":0}}"#,
            ),
        );
        assert_eq!(
            c.json_paths,
            vec![
                "$.b[1]: 2 vs 3",
                "$.c.z: only in rs (0)",
                "$.e: only in php (1)"
            ]
        );
        let c = compare(
            &norm(),
            &f(200, "application/json", r#"{"a":1,"b":2}"#),
            &f(200, "application/json", r#"{"b":2,"a":1}"#),
        );
        assert_eq!(
            c.json_paths,
            vec!["$: key order differs (php: a,b / rs: b,a)"]
        );
        let c = compare(
            &norm(),
            &f(200, "application/json", r#"{"a":"\/"}"#),
            &f(200, "application/json", r#"{"a":"/"}"#),
        );
        assert!(!c.body_identical);
        assert!(!c.reorder_only);
        assert!(c.first_diff.unwrap().contains("serialization differs"));
    }

    #[test]
    fn reorder_only() {
        let c = compare(
            &norm(),
            &f(
                200,
                "application/json",
                r#"[{"id":1,"t":"a"},{"id":2,"t":"a"}]"#,
            ),
            &f(
                200,
                "application/json",
                r#"[{"id":2,"t":"a"},{"id":1,"t":"a"}]"#,
            ),
        );
        assert!(!c.is_match() && c.reorder_only && c.is_match_allowing_reorder());
        let c = compare(
            &norm(),
            &f(200, "application/json", r#"[{"id":1},{"id":2}]"#),
            &f(200, "application/json", r#"[{"id":2},{"id":3}]"#),
        );
        assert!(!c.reorder_only && !c.is_match_allowing_reorder());
        let c = compare(
            &norm(),
            &f(200, "text/html", "<ul><li>a</li><li>b</li></ul>"),
            &f(200, "text/html", "<ul><li>b</li><li>a</li></ul>"),
        );
        assert!(c.reorder_only);
        let c = compare(
            &norm(),
            &f(200, "text/html", "<ul><li>a</li></ul>"),
            &f(200, "text/html", "<ul><li>b</li></ul>"),
        );
        assert!(!c.reorder_only);
    }

    #[test]
    fn status_and_headers() {
        let mut a = f(301, "text/html", "");
        a.headers
            .push(("location".into(), "http://127.0.0.1:8083/x/".into()));
        let mut b = f(302, "text/html", "");
        b.headers
            .push(("location".into(), "http://127.0.0.1:8084/x/".into()));
        b.headers.push(("x-extra".into(), "1".into()));
        b.headers.push(("vary".into(), "Accept-Encoding".into()));
        let c = compare(&norm(), &a, &b);
        assert!(!c.status_match);
        assert_eq!(c.header_diffs.len(), 1);
        assert_eq!(c.header_diffs[0].name, "x-extra");
        assert_eq!(c.first_diff.unwrap(), "status 301 vs 302");
    }

    #[test]
    fn kinds() {
        assert_eq!(
            body_kind("application/rss+xml; charset=UTF-8", b"<?xml"),
            BodyKind::Xml
        );
        assert_eq!(body_kind("", b"{\"a\":1}"), BodyKind::Json);
        assert_eq!(body_kind("image/png", b"\x89PNG"), BodyKind::Binary);
        assert_eq!(
            body_kind("application/zip", b"PK\x03\x04junk"),
            BodyKind::Binary
        );
        assert_eq!(body_kind("text/plain", b""), BodyKind::Empty);
    }

    /// A stored (uncompressed) single-entry ZIP with the given DOS time.
    fn zip(time: u16, data: &[u8]) -> Vec<u8> {
        let name = b"a.txt";
        // CRC-32 (IEEE) of `data`.
        let mut crc = 0xffff_ffffu32;
        for &x in data {
            crc ^= x as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        let crc = !crc;
        let mut z = Vec::new();
        let hdr = |z: &mut Vec<u8>, sig: &[u8], central: bool| {
            z.extend_from_slice(sig);
            if central {
                z.extend_from_slice(&20u16.to_le_bytes());
            }
            z.extend_from_slice(&20u16.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(&time.to_le_bytes());
            z.extend_from_slice(&0x5a00u16.to_le_bytes());
            z.extend_from_slice(&crc.to_le_bytes());
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            if central {
                z.extend_from_slice(&[0u8; 10]);
                z.extend_from_slice(&0u32.to_le_bytes());
            }
            z.extend_from_slice(name);
        };
        hdr(&mut z, b"PK\x03\x04", false);
        z.extend_from_slice(data);
        let cd = z.len();
        hdr(&mut z, b"PK\x01\x02", true);
        let cd_len = z.len() - cd;
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&[0u8; 4]);
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&1u16.to_le_bytes());
        z.extend_from_slice(&(cd_len as u32).to_le_bytes());
        z.extend_from_slice(&(cd as u32).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z
    }

    #[test]
    fn zip_archives_compare_by_listing() {
        let mk = |body: Vec<u8>| Fetched {
            status: 200,
            headers: vec![("content-type".into(), "application/zip".into())],
            body,
            ..Default::default()
        };
        assert_eq!(
            zip_listing(&zip(1, b"hello")).unwrap(),
            "a.txt crc32=3610a686 size=5\n"
        );
        let c = compare(&norm(), &mk(zip(1, b"hello")), &mk(zip(2, b"hello")));
        assert_eq!(c.body_kind, BodyKind::Zip);
        assert!(c.is_match(), "{c:?}");
        let c = compare(&norm(), &mk(zip(1, b"hello")), &mk(zip(1, b"hellO")));
        assert!(!c.is_match());
        assert!(c.first_diff.unwrap().contains("crc32"));
    }

    #[test]
    fn unified() {
        let c = compare(
            &norm(),
            &f(200, "text/html", "<p>a</p><p>b</p>"),
            &f(200, "text/html", "<p>a</p><p>c</p>"),
        );
        let d = unified_diff(&c, "GET /");
        assert!(d.contains("-<p>b</p>") && d.contains("+<p>c</p>"), "{d}");
    }
}
