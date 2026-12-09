//! Static files from the web root, served like Apache serves a WordPress tree:
//!
//! * conditional requests: `If-None-Match` (lists, `*`, weak comparison, per-encoding
//!   tags), `If-Modified-Since`;
//! * byte ranges: `Range` (single range) → `206`, unsatisfiable → `416`, `If-Range`;
//! * large files are streamed with constant memory;
//! * `.htaccess` access rules (`Deny from all` / `Require all denied` and their
//!   `<Files>` / `<FilesMatch>` exceptions, as plugins such as Akismet ship them);
//! * symlinks may not lead outside the web root (except deployment links, see
//!   [`AllowedRoots`]);
//! * outside parity mode ([`rf_core::Config::parity`]): backup/editor files are not served
//!   and responses carry `X-Content-Type-Options: nosniff`.
//!
//! Compression is decided by [`compression_predicate`]: media and already-compressed types
//! are never compressed on the fly.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response as AxResponse;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

/// Files up to this size are read into memory; larger ones are streamed.
const STREAM_THRESHOLD: u64 = 256 << 10;
/// Streaming chunk size.
const CHUNK: usize = 64 << 10;
/// Responses larger than this are never compressed on the fly.
const MAX_COMPRESS: u64 = 16 << 20;

/// Map a URL path to a static file under the web root, or `None` when it must be handled
/// dynamically (`.php` and other sensitive extensions, dotfiles, paths outside the public
/// trees, missing files). `deny_backups` also refuses backup/editor files (`*.bak`,
/// `*~`, `*.swp` …) — they then reach WordPress' 404 like `.sql`/`.log` files.
pub fn static_path(root: &Path, url_path: &str, deny_backups: bool) -> Option<PathBuf> {
    let decoded = percent_encoding::percent_decode_str(url_path).decode_utf8().ok()?;
    let rel = decoded.trim_start_matches('/');
    if rel.is_empty() || rel.ends_with('/') || rel.contains('\0') {
        return None;
    }
    let p = Path::new(rel);
    for c in p.components() {
        match c {
            Component::Normal(s) => {
                if s.to_string_lossy().starts_with('.') {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let name = p.file_name()?.to_string_lossy().to_ascii_lowercase();
    if sensitive_name(&name) || (deny_backups && backup_name(&name)) {
        return None;
    }
    // Only serve from the public trees WordPress exposes.
    let first = rel.split('/').next().unwrap_or("");
    let allowed_root_files = ["favicon.ico", "robots.txt", "license.txt", "readme.html"];
    if !(matches!(first, "wp-admin" | "wp-includes" | "wp-content") || allowed_root_files.contains(&rel)) {
        return None;
    }
    let full = root.join(p);
    full.is_file().then_some(full)
}

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

/// Never served as files: PHP sources and data files.
fn sensitive_name(name: &str) -> bool {
    matches!(extension(name), "php" | "phtml" | "php5" | "php7" | "phar" | "inc" | "sql" | "log" | "ini" | "sh")
        || name.starts_with('.')
}

/// Backup and editor leftovers (`wp-config.php.bak`, `style.css~`, `.swp` …).
fn backup_name(name: &str) -> bool {
    name.ends_with('~')
        || name.starts_with('#')
        || matches!(extension(name), "bak" | "backup" | "old" | "orig" | "save" | "swp" | "swo" | "tmp" | "dist" | "rej" | "sav")
}

/// The compression predicate: tower-http's default (no images except SVG, no gRPC/SSE, ≥ 32
/// bytes), and never media, fonts that are already compressed, archives or documents that
/// are compressed containers, nor bodies above 16 MiB.
pub fn compression_predicate() -> impl Predicate {
    DefaultPredicate::new()
        .and(NotForContentType::const_new("video/"))
        .and(NotForContentType::const_new("audio/"))
        .and(NotForContentType::const_new("font/woff"))
        .and(NotForContentType::const_new("application/font-woff"))
        .and(NotForContentType::const_new("application/octet-stream"))
        .and(NotForContentType::const_new("application/pdf"))
        .and(NotForContentType::const_new("application/zip"))
        .and(NotForContentType::const_new("application/gzip"))
        .and(NotForContentType::const_new("application/x-gzip"))
        .and(NotForContentType::const_new("application/zstd"))
        .and(NotForContentType::const_new("application/x-bzip2"))
        .and(NotForContentType::const_new("application/x-xz"))
        .and(NotForContentType::const_new("application/x-7z-compressed"))
        .and(NotForContentType::const_new("application/vnd.rar"))
        .and(NotForContentType::const_new("application/x-rar-compressed"))
        .and(NotForContentType::const_new("application/ogg"))
        .and(NotForContentType::const_new("application/epub+zip"))
        .and(NotForContentType::const_new("application/vnd.openxmlformats"))
        .and(NotForContentType::const_new("application/vnd.oasis.opendocument"))
        .and(
            |_: StatusCode, _: axum::http::Version, h: &HeaderMap, _: &axum::http::Extensions| {
                h.get(header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .is_none_or(|n| n <= MAX_COMPRESS)
            },
        )
}

/// After compression: a compressed representation gets its own strong ETag
/// (`"tag"` → `"tag-gzip"`, like Apache's `mod_deflate`), so caches never confuse it with
/// the identity representation. [`etag_matches`] accepts both forms.
pub fn etag_per_encoding(mut r: AxResponse) -> AxResponse {
    let enc = r.headers().get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()).map(str::to_string);
    if let Some(enc) = enc
        && let Some(tag) = r.headers().get(header::ETAG).and_then(|v| v.to_str().ok())
        && let Some(inner) = tag.strip_prefix('"').and_then(|t| t.strip_suffix('"'))
        && let Ok(v) = HeaderValue::from_str(&format!("\"{inner}-{enc}\""))
    {
        r.headers_mut().insert(header::ETAG, v);
    }
    r
}

/// Strip `W/`, the quotes and an encoding suffix added by [`etag_per_encoding`].
fn opaque_tag(t: &str) -> &str {
    let t = t.trim();
    let t = t.strip_prefix("W/").unwrap_or(t);
    let t = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(t);
    for suffix in ["-gzip", "-br", "-zstd", "-deflate"] {
        if let Some(s) = t.strip_suffix(suffix) {
            return s;
        }
    }
    t
}

/// `If-None-Match` against our ETag: `*`, comma-separated lists, weak comparison.
pub fn etag_matches(if_none_match: &str, etag: &str) -> bool {
    let ours = opaque_tag(etag);
    if_none_match.split(',').any(|t| {
        let t = t.trim();
        t == "*" || (!t.is_empty() && opaque_tag(t) == ours)
    })
}

/// A single satisfiable byte range, or why not.
#[derive(Debug, PartialEq, Eq)]
pub enum RangeSpec {
    /// Serve the whole file (no/invalid/multiple ranges).
    Full,
    /// `start..=end`.
    Part(u64, u64),
    /// `416 Range Not Satisfiable`.
    Unsatisfiable,
}

/// Parse a `Range` header for a file of `len` bytes (RFC 9110 §14.1.2, one range only:
/// several ranges are answered with the full file, which RFC 9110 allows).
pub fn parse_range(h: &str, len: u64) -> RangeSpec {
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return RangeSpec::Full };
    if spec.contains(',') {
        return RangeSpec::Full;
    }
    let Some((a, b)) = spec.trim().split_once('-') else { return RangeSpec::Full };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        // Suffix range: the last `b` bytes.
        let Ok(n) = b.parse::<u64>() else { return RangeSpec::Full };
        if n == 0 || len == 0 {
            return RangeSpec::Unsatisfiable;
        }
        return RangeSpec::Part(len.saturating_sub(n), len - 1);
    }
    let Ok(start) = a.parse::<u64>() else { return RangeSpec::Full };
    let end = if b.is_empty() {
        len.saturating_sub(1)
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e.min(len.saturating_sub(1)),
            _ => return RangeSpec::Full,
        }
    };
    if start >= len {
        return RangeSpec::Unsatisfiable;
    }
    RangeSpec::Part(start, end)
}

fn plain(status: StatusCode, msg: &'static str) -> AxResponse {
    let mut r = AxResponse::new(Body::from(msg));
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=UTF-8"));
    r
}

/// Serve `path` (from [`static_path`]). `rel` is the decoded path relative to the web root
/// (for the `.htaccess` walk); `hardened` adds `nosniff` (off in parity mode).
pub async fn serve(root: &Path, rel: &str, path: &Path, headers: &HeaderMap, head_only: bool, hardened: bool) -> AxResponse {
    match access(root, rel, path) {
        Access::Allow => {}
        Access::Forbidden => return plain(StatusCode::FORBIDDEN, "Forbidden"),
    }
    let meta = match tokio::fs::metadata(path).await {
        Ok(m) if m.is_file() => m,
        _ => return plain(StatusCode::NOT_FOUND, "Not Found"),
    };
    let len = meta.len();
    let modified = meta.modified().ok();
    let mtime_secs = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let etag = format!("\"{len:x}-{mtime_secs:x}\"");
    let last_modified = modified.map(httpdate::fmt_http_date);

    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut ct = mime.essence_str().to_string();
    if ct.starts_with("text/") || ct == "application/javascript" || ct == "application/json" || ct == "image/svg+xml" {
        ct.push_str("; charset=utf-8");
    }
    let common = |h: &mut HeaderMap| {
        if let Ok(v) = HeaderValue::from_str(&etag) {
            h.insert(header::ETAG, v);
        }
        if let Some(lm) = &last_modified
            && let Ok(v) = HeaderValue::from_str(lm)
        {
            h.insert(header::LAST_MODIFIED, v);
        }
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=604800"));
        if hardened {
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        }
    };

    // Conditional GET (RFC 9110 §13.2.2: If-None-Match first; If-Modified-Since only without it).
    let hv = |n: header::HeaderName| headers.get(n).and_then(|v| v.to_str().ok());
    let not_modified = match hv(header::IF_NONE_MATCH) {
        Some(inm) => etag_matches(inm, &etag),
        None => hv(header::IF_MODIFIED_SINCE)
            .and_then(|ims| httpdate::parse_http_date(ims).ok())
            .and_then(|ims| ims.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|ims| modified.is_some() && mtime_secs <= ims.as_secs()),
    };
    if not_modified {
        let mut r = AxResponse::new(Body::empty());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        common(r.headers_mut());
        return r;
    }

    // Range / If-Range (a strong validator must match exactly, or the full file is sent).
    let range = match hv(header::RANGE) {
        Some(rh) => {
            let if_range_ok = match hv(header::IF_RANGE) {
                None => true,
                Some(ir) if ir.trim_start().starts_with('"') => ir.trim() == etag,
                Some(ir) => last_modified.as_deref() == Some(ir.trim()),
            };
            if if_range_ok { parse_range(rh, len) } else { RangeSpec::Full }
        }
        None => RangeSpec::Full,
    };
    let (status, start, count) = match range {
        RangeSpec::Full => (StatusCode::OK, 0, len),
        RangeSpec::Part(s, e) => (StatusCode::PARTIAL_CONTENT, s, e - s + 1),
        RangeSpec::Unsatisfiable => {
            let mut r = AxResponse::new(Body::empty());
            *r.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                r.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            common(r.headers_mut());
            return r;
        }
    };

    let body = if head_only {
        Body::empty()
    } else if count <= STREAM_THRESHOLD {
        match read_slice(path, start, count).await {
            Ok(b) => Body::from(b),
            Err(_) => return plain(StatusCode::NOT_FOUND, "Not Found"),
        }
    } else {
        match open_stream(path, start, count).await {
            Ok(b) => b,
            Err(_) => return plain(StatusCode::NOT_FOUND, "Not Found"),
        }
    };
    let mut r = AxResponse::new(body);
    *r.status_mut() = status;
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&ct) {
        h.insert(header::CONTENT_TYPE, v);
    }
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(count));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if status == StatusCode::PARTIAL_CONTENT
        && let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{len}", start + count - 1))
    {
        h.insert(header::CONTENT_RANGE, v);
    }
    common(h);
    r
}

async fn read_slice(path: &Path, start: u64, count: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(path).await?;
    if start > 0 {
        f.seek(std::io::SeekFrom::Start(start)).await?;
    }
    let mut buf = Vec::with_capacity(count as usize);
    f.take(count).read_to_end(&mut buf).await?;
    Ok(buf)
}

async fn open_stream(path: &Path, start: u64, count: u64) -> std::io::Result<Body> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut f = tokio::fs::File::open(path).await?;
    if start > 0 {
        f.seek(std::io::SeekFrom::Start(start)).await?;
    }
    let stream = tokio_util::io::ReaderStream::with_capacity(f.take(count), CHUNK);
    Ok(Body::from_stream(stream))
}

// ---------------------------------------------------------------------------------------
// Access control: .htaccess emulation and symlink containment.

#[derive(Debug, PartialEq, Eq)]
pub enum Access {
    Allow,
    Forbidden,
}

/// Whether `file` (at `rel` below `root`) may be served.
pub fn access(root: &Path, rel: &str, file: &Path) -> Access {
    if !contained(root, file) || htaccess_denies(root, rel) {
        Access::Forbidden
    } else {
        Access::Allow
    }
}

/// Where symlinked files may lead: the canonical web root, plus the targets of deployment
/// symlinks that exist at the top of the public trees (`wp-admin`, `wp-includes`,
/// `wp-content`, `wp-content/*`, `wp-content/{themes,plugins,mu-plugins}/*`) — the layouts
/// that link a shared WordPress tree into several web roots. A symlink anywhere else (for
/// example under `uploads/`) that leads outside these roots is not followed.
struct AllowedRoots {
    roots: Vec<PathBuf>,
    at: Instant,
}

impl AllowedRoots {
    fn scan(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(c) = root.canonicalize() {
            out.push(c);
        }
        let mut consider = |p: PathBuf| {
            if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink())
                && let Ok(c) = p.canonicalize()
                && !out.iter().any(|o| c.starts_with(o))
            {
                out.push(c);
            }
        };
        for top in ["wp-admin", "wp-includes", "wp-content", "favicon.ico", "robots.txt", "license.txt", "readme.html"] {
            consider(root.join(top));
        }
        let content = root.join("wp-content");
        let children = |d: &Path| -> Vec<PathBuf> {
            std::fs::read_dir(d).map(|it| it.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default()
        };
        for c in children(&content) {
            consider(c);
        }
        for sub in ["themes", "plugins", "mu-plugins"] {
            for c in children(&content.join(sub)) {
                consider(c);
            }
        }
        out
    }
}

fn contained(root: &Path, file: &Path) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<AllowedRoots>>>> = OnceLock::new();
    let Ok(canonical) = file.canonicalize() else { return false };
    // The resolved target must not be something we never serve either.
    if canonical.file_name().is_some_and(|n| sensitive_name(&n.to_string_lossy().to_ascii_lowercase())) {
        return false;
    }
    let roots = {
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.get(root).filter(|a| a.at.elapsed() < Duration::from_secs(60)).cloned();
        match entry {
            Some(a) => a,
            None => {
                let a = Arc::new(AllowedRoots { roots: AllowedRoots::scan(root), at: Instant::now() });
                cache.insert(root.to_path_buf(), a.clone());
                a
            }
        }
    };
    roots.roots.iter().any(|r| canonical.starts_with(r))
}

/// One access rule of an `.htaccess` file.
#[derive(Debug, Clone)]
enum Rule {
    /// `Deny from all` / `Require all denied` (`false`), `Allow from all` / `Require all
    /// granted` (`true`), for every file or only those matching the `<Files…>` selector.
    Set { allow: bool, files: Option<FileSel> },
}

#[derive(Debug, Clone)]
enum FileSel {
    Name(String),
    Regex(regex::Regex),
}

impl FileSel {
    fn matches(&self, name: &str) -> bool {
        match self {
            FileSel::Name(n) => wildcard(n, name),
            FileSel::Regex(r) => r.is_match(name),
        }
    }
}

/// Apache `<Files "x*.txt">` wildcards (`*`, `?`).
fn wildcard(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(s)
}

/// Parse the access directives of an `.htaccess` file (`<IfModule>` blocks are entered;
/// Apache 2.2 and 2.4 spellings both count).
fn parse_htaccess(src: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut files: Option<FileSel> = None;
    for line in src.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let lower = l.to_ascii_lowercase();
        if lower.starts_with("<filesmatch") || lower.starts_with("<files ~") || lower.starts_with("<files") {
            let arg = l.trim_start_matches('<').trim_end_matches('>');
            let arg = arg.split_once(char::is_whitespace).map(|(_, a)| a).unwrap_or("");
            let (is_re, arg) = if lower.starts_with("<filesmatch") {
                (true, arg)
            } else if let Some(a) = arg.trim().strip_prefix('~') {
                (true, a)
            } else {
                (false, arg)
            };
            files = Some(if is_re {
                match regex::Regex::new(unquote(arg)) {
                    Ok(r) => FileSel::Regex(r),
                    // An unparsable pattern matches nothing (fail closed for grants).
                    Err(_) => FileSel::Name(String::from("\0")),
                }
            } else {
                FileSel::Name(unquote(arg).to_string())
            });
            continue;
        }
        if lower.starts_with("</files") {
            files = None;
            continue;
        }
        let words: Vec<&str> = lower.split_whitespace().collect();
        let allow = match words.as_slice() {
            ["deny", "from", "all"] | ["require", "all", "denied"] => false,
            ["allow", "from", "all"] | ["require", "all", "granted"] => true,
            _ => continue,
        };
        rules.push(Rule::Set { allow, files: files.clone() });
    }
    rules
}

/// Apache's `.htaccess` merge from the web root down to the file's directory: the last
/// matching rule wins, deeper files override shallower ones.
/// Parsed `.htaccess` rules per file, keyed by path and invalidated by mtime.
type HtaccessCache = Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<Vec<Rule>>)>>;

fn htaccess_denies(root: &Path, rel: &str) -> bool {
    static CACHE: OnceLock<HtaccessCache> = OnceLock::new();
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let mut dir = root.to_path_buf();
    let mut allowed = true;
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, part) in std::iter::once("").chain(parts[..parts.len().saturating_sub(1)].iter().copied()).enumerate() {
        if i > 0 {
            dir.push(part);
        }
        let file = dir.join(".htaccess");
        let mtime = match std::fs::metadata(&file) {
            Ok(m) => m.modified().ok(),
            Err(_) => continue,
        };
        let rules = {
            let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
            match cache.get(&file) {
                Some((t, r)) if *t == mtime => r.clone(),
                _ => {
                    let r = Arc::new(std::fs::read_to_string(&file).map(|s| parse_htaccess(&s)).unwrap_or_default());
                    cache.insert(file.clone(), (mtime, r.clone()));
                    r
                }
            }
        };
        for Rule::Set { allow, files } in rules.iter() {
            if files.as_ref().is_none_or(|f| f.matches(name)) {
                allowed = *allow;
            }
        }
    }
    !allowed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-static-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("wp-content/uploads")).unwrap();
        std::fs::create_dir_all(d.join("wp-content/plugins/akismet/_inc")).unwrap();
        d
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), RangeSpec::Part(0, 99));
        assert_eq!(parse_range("bytes=900-", 1000), RangeSpec::Part(900, 999));
        assert_eq!(parse_range("bytes=-100", 1000), RangeSpec::Part(900, 999));
        assert_eq!(parse_range("bytes=-5000", 1000), RangeSpec::Part(0, 999));
        assert_eq!(parse_range("bytes=990-2000", 1000), RangeSpec::Part(990, 999));
        assert_eq!(parse_range("bytes=1000-", 1000), RangeSpec::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), RangeSpec::Full);
        assert_eq!(parse_range("items=0-1", 1000), RangeSpec::Full);
        assert_eq!(parse_range("bytes=5-1", 1000), RangeSpec::Full);
    }

    #[test]
    fn etags() {
        assert!(etag_matches("\"a-1\"", "\"a-1\""));
        assert!(etag_matches("W/\"a-1\"", "\"a-1\""));
        assert!(etag_matches("\"x\", \"a-1\"", "\"a-1\""));
        assert!(etag_matches("*", "\"a-1\""));
        assert!(etag_matches("\"a-1-gzip\"", "\"a-1\""));
        assert!(!etag_matches("\"a-2\"", "\"a-1\""));
        let mut r = AxResponse::new(Body::empty());
        r.headers_mut().insert(header::ETAG, HeaderValue::from_static("\"a-1\""));
        r.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
        assert_eq!(etag_per_encoding(r).headers()[header::ETAG], "\"a-1-br\"");
    }

    #[test]
    fn path_rules() {
        let d = tmp("paths");
        for f in ["wp-content/uploads/a.jpg", "wp-content/uploads/a.jpg.bak", "wp-content/uploads/b.css~", "wp-content/uploads/x.php"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        assert!(static_path(&d, "/wp-content/uploads/a.jpg", true).is_some());
        assert!(static_path(&d, "/wp-content/uploads/a.jpg.bak", false).is_some());
        assert!(static_path(&d, "/wp-content/uploads/a.jpg.bak", true).is_none());
        assert!(static_path(&d, "/wp-content/uploads/b.css~", true).is_none());
        assert!(static_path(&d, "/wp-content/uploads/x.php", false).is_none());
        assert!(static_path(&d, "/wp-content/uploads/%2e%2e/x", false).is_none());
        assert!(static_path(&d, "/wp-content/../wp-config.php", false).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn htaccess_like_akismet() {
        let d = tmp("htaccess");
        std::fs::write(
            d.join("wp-content/plugins/akismet/.htaccess"),
            "<IfModule !mod_authz_core.c>\n\tOrder Deny,Allow\n\tDeny from all\n</IfModule>\n<IfModule mod_authz_core.c>\n\tRequire all denied\n</IfModule>\n\
             <FilesMatch \"^(form\\.js|akismet(-frontend|-admin)?\\.js)$\">\n\t<IfModule mod_authz_core.c>\n\t\tRequire all granted\n\t</IfModule>\n</FilesMatch>\n",
        )
        .unwrap();
        for f in ["readme.txt", "_inc/akismet.js", "_inc/other.js"] {
            std::fs::write(d.join("wp-content/plugins/akismet").join(f), "x").unwrap();
        }
        std::fs::write(d.join("wp-content/uploads/ok.txt"), "x").unwrap();
        let check = |rel: &str| access(&d, rel, &d.join(rel));
        assert_eq!(check("wp-content/plugins/akismet/readme.txt"), Access::Forbidden);
        assert_eq!(check("wp-content/plugins/akismet/_inc/akismet.js"), Access::Allow);
        assert_eq!(check("wp-content/plugins/akismet/_inc/other.js"), Access::Forbidden);
        assert_eq!(check("wp-content/uploads/ok.txt"), Access::Allow);
        // A deeper .htaccess overrides.
        std::fs::write(d.join("wp-content/uploads/.htaccess"), "<Files \"*.txt\">\nDeny from all\n</Files>\n").unwrap();
        assert_eq!(check("wp-content/uploads/ok.txt"), Access::Forbidden);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn symlinks_stay_inside() {
        let d = tmp("symlinks");
        let outside = std::env::temp_dir().join(format!("rf-static-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "secret").unwrap();
        std::fs::write(d.join("wp-config.php"), "<?php").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), d.join("wp-content/uploads/leak.txt")).unwrap();
        std::os::unix::fs::symlink(d.join("wp-config.php"), d.join("wp-content/uploads/config.txt")).unwrap();
        std::fs::write(d.join("wp-content/uploads/real.txt"), "x").unwrap();
        std::os::unix::fs::symlink(d.join("wp-content/uploads/real.txt"), d.join("wp-content/uploads/alias.txt")).unwrap();
        // A deployment link (wp-content/plugins/<plugin> → shared tree) is allowed.
        std::fs::create_dir_all(outside.join("shared-plugin")).unwrap();
        std::fs::write(outside.join("shared-plugin/app.js"), "x").unwrap();
        std::os::unix::fs::symlink(outside.join("shared-plugin"), d.join("wp-content/plugins/shared")).unwrap();
        let check = |rel: &str| access(&d, rel, &d.join(rel));
        assert_eq!(check("wp-content/uploads/leak.txt"), Access::Forbidden);
        assert_eq!(check("wp-content/uploads/config.txt"), Access::Forbidden);
        assert_eq!(check("wp-content/uploads/alias.txt"), Access::Allow);
        assert_eq!(check("wp-content/plugins/shared/app.js"), Access::Allow);
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[tokio::test]
    async fn conditional_and_range_responses() {
        let d = tmp("serve");
        let rel = "wp-content/uploads/data.bin";
        let file = d.join(rel);
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&file, &data).unwrap();
        let get = |pairs: &[(&'static str, String)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(*k, HeaderValue::from_str(v).unwrap());
            }
            h
        };
        let body = |r: AxResponse| async move { axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap() };

        let r = serve(&d, rel, &file, &get(&[]), false, true).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let etag = r.headers()[header::ETAG].to_str().unwrap().to_string();
        let lm = r.headers()[header::LAST_MODIFIED].to_str().unwrap().to_string();
        assert_eq!(body(r).await.len(), data.len());

        // Weak and list If-None-Match → 304; If-Modified-Since → 304.
        let r = serve(&d, rel, &file, &get(&[("if-none-match", format!("\"zz\", W/{etag}"))]), false, true).await;
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
        let r = serve(&d, rel, &file, &get(&[("if-modified-since", lm.clone())]), false, true).await;
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
        // A non-matching If-None-Match wins over a matching If-Modified-Since.
        let r = serve(&d, rel, &file, &get(&[("if-none-match", "\"zz\"".into()), ("if-modified-since", lm.clone())]), false, true).await;
        assert_eq!(r.status(), StatusCode::OK);

        // Ranges.
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=10-19".into())]), false, false).await;
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes 10-19/1000000");
        assert!(r.headers().get(header::X_CONTENT_TYPE_OPTIONS).is_none());
        assert_eq!(&body(r).await[..], &data[10..20]);
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=-300000".into())]), false, false).await;
        assert_eq!(r.headers()[header::CONTENT_LENGTH], "300000");
        assert_eq!(&body(r).await[..], &data[700_000..]);
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=2000000-".into())]), false, false).await;
        assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes */1000000");
        // If-Range: matching ETag → 206, stale validator → full 200.
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=0-0".into()), ("if-range", etag.clone())]), false, false).await;
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=0-0".into()), ("if-range", "\"old\"".into())]), false, false).await;
        assert_eq!(r.status(), StatusCode::OK);
        let r = serve(&d, rel, &file, &get(&[("range", "bytes=0-0".into()), ("if-range", lm)]), false, false).await;
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        // HEAD: headers only.
        let r = serve(&d, rel, &file, &get(&[]), true, false).await;
        assert_eq!(r.headers()[header::CONTENT_LENGTH], "1000000");
        assert!(body(r).await.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn media_is_not_compressed() {
        let p = compression_predicate();
        let resp = |ct: &'static str, len: u64| {
            let mut r = axum::http::Response::new(Body::from(vec![b'x'; 100]));
            r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
            r.headers_mut().insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            r
        };
        assert!(p.should_compress(&resp("text/css; charset=utf-8", 5000)));
        assert!(p.should_compress(&resp("application/javascript", 5000)));
        assert!(p.should_compress(&resp("image/svg+xml", 5000)));
        for ct in ["video/mp4", "audio/mpeg", "image/jpeg", "font/woff2", "application/zip", "application/pdf", "application/gzip"] {
            assert!(!p.should_compress(&resp(ct, 5000)), "{ct}");
        }
        assert!(!p.should_compress(&resp("application/javascript", 100 << 20)));
    }
}
