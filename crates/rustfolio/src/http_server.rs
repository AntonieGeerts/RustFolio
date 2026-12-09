//! HTTP layer: converts hyper/axum requests into `rf_core::Request`, serves static files
//! from the web root ([`crate::static_files`]), and runs dynamic requests on the bounded
//! worker pool ([`crate::server::WorkerPool`]).
//!
//! Request limits (see [`crate::server`] for the settings): bodies above `max_body`
//! (upload routes: `max_upload_body`) → `413`, a body that does not arrive within
//! `body_timeout` → `408`, a full worker queue → `503` with `Retry-After`. `$_GET`,
//! `$_POST` and `$_COOKIE` follow PHP's `max_input_vars` / `max_input_nesting_level`
//! ([`rf_core::http::InputLimits`]); `$_FILES` PHP's `max_file_uploads` (20).
//! `X-Forwarded-For`, `-Proto` and `-Host` are honoured only from `RUSTFOLIO_TRUSTED_PROXIES`.

use crate::dispatch;
use crate::server::{ServerOptions, WorkerPool};
use crate::static_files;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response as AxResponse;
use indexmap::IndexMap;
use rf_core::http::{InputLimits, PhpVars, parse_cookies, parse_str_limited};
use rf_core::{App, Request, Response, UploadedFile, Value};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// PHP's `max_file_uploads` default.
const MAX_FILE_UPLOADS: usize = 20;

/// The served application: the booted [`App`], or the no-config App (no `wp-config.php`
/// yet) that is replaced by a fully booted one once setup-config.php wrote the file; plus
/// the server limits and the worker pool.
pub struct Served {
    app: std::sync::RwLock<Arc<App>>,
    reload: std::sync::Mutex<Option<rf_install::ReloadSignal>>,
    opts: ServerOptions,
    pool: WorkerPool,
}

impl Served {
    /// Serve `booted` with the default [`ServerOptions`].
    pub fn new(booted: crate::boot::Booted) -> Arc<Served> {
        Served::with_options(booted, ServerOptions::default()).expect("start worker threads")
    }

    /// Serve `booted` with `opts` (starts the worker threads).
    pub fn with_options(booted: crate::boot::Booted, opts: ServerOptions) -> std::io::Result<Arc<Served>> {
        let (app, reload) = match booted {
            crate::boot::Booted::Normal(app) => (app, None),
            crate::boot::Booted::NoConfig(app, sig) => (app, Some(sig)),
        };
        let pool = WorkerPool::new(opts.workers, opts.queue, opts.worker_stack)?;
        Ok(Arc::new(Served { app: std::sync::RwLock::new(app), reload: std::sync::Mutex::new(reload), opts, pool }))
    }

    pub fn options(&self) -> &ServerOptions {
        &self.opts
    }

    /// The current App and whether it is the no-config one; performs a pending reload.
    pub fn current(&self) -> (Arc<App>, bool) {
        let mut reload = self.reload.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sig) = reload.as_ref()
            && sig.take()
        {
            match crate::boot::boot() {
                Ok(app) => {
                    tracing::info!("wp-config.php found: RustFolio booted");
                    *self.app.write().unwrap_or_else(|e| e.into_inner()) = app;
                    *reload = None;
                }
                Err(e) => tracing::error!("reload after setup-config failed: {e}"),
            }
        }
        let no_config = reload.is_some();
        (self.app.read().unwrap_or_else(|e| e.into_inner()).clone(), no_config)
    }
}

pub async fn handle(
    State(served): State<Arc<Served>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: axum::extract::Request,
) -> AxResponse {
    let (app, no_config) = served.current();
    let (parts, body) = req.into_parts();
    let raw_path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or("").to_string();

    // Static files (never .php, never dotfiles, never wp-config).
    if matches!(parts.method, Method::GET | Method::HEAD) {
        let hardened = !app.cfg.parity();
        let root = &app.cfg.web_root;
        let rel = percent_encoding::percent_decode_str(&raw_path).decode_utf8_lossy().trim_start_matches('/').to_string();
        let file = crate::branding::static_override(&app.cfg, &rel).or_else(|| static_files::static_path(root, &raw_path, hardened));
        if let Some(file) = file {
            return static_files::serve(root, &rel, &file, &parts.headers, parts.method == Method::HEAD, hardened).await;
        }
    }

    // Body: limit by route, refuse early on Content-Length, bounded time.
    let limit = served.opts.body_limit(&raw_path, &query);
    let declared = parts.headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return too_large();
    }
    let bytes = match tokio::time::timeout(served.opts.body_timeout, to_bytes(body, limit)).await {
        Ok(Ok(b)) => b,
        Ok(Err(_)) => return too_large(),
        Err(_) => return plain(StatusCode::REQUEST_TIMEOUT, "Request Timeout"),
    };

    let peer = addr.ip();
    let mut r = Request {
        method: parts.method.as_str().to_ascii_uppercase(),
        path: raw_path,
        query_string: query,
        remote_addr: peer.to_string(),
        protocol: match parts.version {
            axum::http::Version::HTTP_09 => "HTTP/0.9",
            axum::http::Version::HTTP_10 => "HTTP/1.0",
            axum::http::Version::HTTP_2 => "HTTP/2.0",
            axum::http::Version::HTTP_3 => "HTTP/3.0",
            _ => "HTTP/1.1",
        }
        .to_string(),
        ..Default::default()
    };
    for (k, v) in parts.headers.iter() {
        let name = k.as_str().to_ascii_lowercase();
        let val = String::from_utf8_lossy(v.as_bytes()).into_owned();
        // Repeated headers are joined with ", " — except Cookie, which HTTP/2 clients split
        // into one header per cookie and which must be rejoined with "; " (RFC 9113 8.2.3).
        let sep = if name == "cookie" { "; " } else { ", " };
        r.headers
            .entry(name)
            .and_modify(|e: &mut String| {
                e.push_str(sep);
                e.push_str(&val);
            })
            .or_insert(val);
    }
    r.host = r.header("host").or_else(|| parts.uri.authority().map(|a| a.as_str())).unwrap_or("localhost").to_string();
    r.https = parts.uri.scheme_str() == Some("https");
    apply_forwarded(&mut r, peer, &served.opts);

    // multipart/form-data is parsed here (async stream); urlencoded bodies, the query string
    // and cookies are parsed on the worker thread.
    let ct = r.header("content-type").unwrap_or("").to_ascii_lowercase();
    let mut multipart_post = None;
    if r.method == "POST" && ct.starts_with("multipart/form-data") {
        match parse_multipart(&ct, bytes.clone()).await {
            Ok((post, files)) => {
                multipart_post = Some(post);
                r.files = files;
            }
            Err(e) => tracing::warn!("multipart parse error: {e}"),
        }
    }
    r.body = bytes.to_vec();

    let (tx, rx) = tokio::sync::oneshot::channel();
    let app2 = app.clone();
    let job = Box::new(move || {
        let resp = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            finish_request(&mut r, multipart_post, &ct);
            if no_config { dispatch::dispatch_no_config(app2, r) } else { dispatch::dispatch(app2, r) }
        }));
        let _ = tx.send(resp);
    });
    if served.pool.try_submit(job).is_err() {
        tracing::warn!("worker queue full ({} workers, queue {}): 503", served.pool.workers(), served.opts.queue);
        let mut resp = plain(StatusCode::SERVICE_UNAVAILABLE, "Service Unavailable");
        resp.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
        return resp;
    }
    match rx.await {
        Ok(Ok(resp)) => to_axum(resp),
        _ => {
            tracing::error!("request panicked");
            plain(StatusCode::INTERNAL_SERVER_ERROR, "There has been a critical error on this website.")
        }
    }
}

/// `$_GET`, `$_COOKIE` and (urlencoded) `$_POST`, with PHP's input limits.
fn finish_request(r: &mut Request, multipart_post: Option<Value>, ct: &str) {
    let limits = InputLimits::default();
    if let Some(c) = r.header("cookie") {
        r.cookies = parse_cookies(c);
    }
    r.get = parse_str_limited(&r.query_string, limits).finish();
    r.post = match multipart_post {
        Some(p) => p,
        None if r.method == "POST" && ct.starts_with("application/x-www-form-urlencoded") => {
            parse_str_limited(&String::from_utf8_lossy(&r.body), limits).finish()
        }
        None => Value::Object(Default::default()),
    };
}

/// Trusted reverse proxies: `X-Forwarded-For` (rightmost untrusted address, like Apache's
/// mod_remoteip), `X-Forwarded-Proto` and `X-Forwarded-Host`. From any other peer these
/// headers are ignored (but still visible as `HTTP_X_FORWARDED_*`, as in PHP).
pub fn apply_forwarded(r: &mut Request, peer: IpAddr, opts: &ServerOptions) {
    if !opts.is_trusted_proxy(peer) {
        return;
    }
    if let Some(xff) = r.header("x-forwarded-for").map(str::to_string) {
        let hops: Vec<IpAddr> = xff.split(',').filter_map(|h| h.trim().parse().ok()).collect();
        let client = hops.iter().rev().find(|ip| !opts.is_trusted_proxy(**ip)).or(hops.first());
        if let Some(ip) = client {
            r.remote_addr = ip.to_string();
        }
    }
    if let Some(proto) = r.header("x-forwarded-proto").and_then(|p| p.split(',').next()).map(|p| p.trim().to_ascii_lowercase()) {
        r.https = proto == "https";
    }
    if let Some(host) = r.header("x-forwarded-host").and_then(|h| h.split(',').next()).map(|h| h.trim().to_string())
        && !host.is_empty()
    {
        r.host = host;
    }
}

async fn parse_multipart(ct: &str, body: bytes::Bytes) -> Result<(Value, Vec<UploadedFile>), String> {
    let boundary = multer::parse_boundary(ct).map_err(|e| e.to_string())?;
    let stream = futures_util::stream::once(async move { Ok::<_, std::io::Error>(body) });
    let mut mp = multer::Multipart::new(stream, boundary);
    let mut post = PhpVars::new(InputLimits::default());
    let mut files = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| e.to_string())? {
        let name = field.name().unwrap_or("").to_string();
        if let Some(fname) = field.file_name().map(str::to_string) {
            if files.len() >= MAX_FILE_UPLOADS {
                continue;
            }
            let content_type = field.content_type().map(|m| m.to_string()).unwrap_or_default();
            let data = field.bytes().await.map_err(|e| e.to_string())?.to_vec();
            files.push(UploadedFile { field: name, name: fname, content_type, data });
        } else {
            let text = field.text().await.map_err(|e| e.to_string())?;
            if !post.add(&name, Value::String(text)) {
                break;
            }
        }
    }
    Ok((post.finish(), files))
}

fn plain(status: StatusCode, msg: &'static str) -> AxResponse {
    let mut r = AxResponse::new(Body::from(msg));
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=UTF-8"));
    r
}

fn too_large() -> AxResponse {
    let mut r = plain(StatusCode::PAYLOAD_TOO_LARGE, "Request Entity Too Large");
    r.headers_mut().insert(header::CONNECTION, HeaderValue::from_static("close"));
    r
}

fn to_axum(resp: Response) -> AxResponse {
    let mut r = AxResponse::new(Body::from(resp.body));
    *r.status_mut() = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::OK);
    let h = r.headers_mut();
    for (n, v) in resp.headers {
        if let (Ok(name), Ok(val)) = (header::HeaderName::from_bytes(n.as_bytes()), HeaderValue::from_str(&v)) {
            h.append(name, val);
        }
    }
    r
}

/// Map a URL path to a static file under the web root, or None if it must be handled
/// dynamically (see [`static_files::static_path`]; backup files are served here, as by
/// Apache).
pub fn static_path(root: &Path, url_path: &str) -> Option<PathBuf> {
    static_files::static_path(root, url_path, false)
}

/// Serve a static file (conditional requests, ranges, streaming) — see [`static_files::serve`].
pub async fn serve_static(root: &Path, url_path: &str, path: &Path, headers: &HeaderMap, head_only: bool) -> AxResponse {
    let rel = percent_encoding::percent_decode_str(url_path).decode_utf8_lossy().trim_start_matches('/').to_string();
    static_files::serve(root, &rel, path, headers, head_only, false).await
}

/// Unused helper kept for symmetry with PHP's `$_SERVER` (diagnostics).
#[allow(dead_code)]
pub fn server_vars(r: &Request) -> IndexMap<String, String> {
    let mut m = IndexMap::new();
    m.insert("REQUEST_METHOD".into(), r.method.clone());
    m.insert("REQUEST_URI".into(), r.request_uri());
    m.insert("QUERY_STRING".into(), r.query_string.clone());
    m.insert("REMOTE_ADDR".into(), r.remote_addr.clone());
    m.insert("HTTP_HOST".into(), r.host.clone());
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(headers: &[(&str, &str)]) -> Request {
        let mut r = Request::get("/");
        r.host = "example.org".into();
        r.remote_addr = "203.0.113.9".into();
        for (k, v) in headers {
            r.headers.insert(k.to_string(), v.to_string());
        }
        r
    }

    #[test]
    fn forwarded_headers_only_from_trusted_proxies() {
        let spoof = [("x-forwarded-proto", "https"), ("x-forwarded-for", "1.2.3.4"), ("x-forwarded-host", "evil.test")];
        let none = ServerOptions::default();
        let mut r = req(&spoof);
        apply_forwarded(&mut r, "203.0.113.9".parse().unwrap(), &none);
        assert!(!r.https);
        assert_eq!((r.remote_addr.as_str(), r.host.as_str()), ("203.0.113.9", "example.org"));
        // The headers themselves stay visible (PHP's $_SERVER['HTTP_X_FORWARDED_*']).
        assert_eq!(r.header("x-forwarded-proto"), Some("https"));

        let trusted = ServerOptions::from_lookup(&|k| (k == "RUSTFOLIO_TRUSTED_PROXIES").then(|| "10.0.0.0/8".into())).unwrap();
        let mut r = req(&[("x-forwarded-proto", "https"), ("x-forwarded-for", "1.2.3.4, 198.51.100.7, 10.0.0.2"), ("x-forwarded-host", "www.example.org")]);
        apply_forwarded(&mut r, "10.0.0.1".parse().unwrap(), &trusted);
        assert!(r.https);
        assert_eq!(r.remote_addr, "198.51.100.7");
        assert_eq!(r.host, "www.example.org");
        // Untrusted peer with a trusted list configured: ignored.
        let mut r = req(&spoof);
        apply_forwarded(&mut r, "192.0.2.1".parse().unwrap(), &trusted);
        assert!(!r.https && r.remote_addr == "203.0.113.9");
    }

    #[test]
    fn request_vars_follow_php_limits() {
        let mut r = req(&[("cookie", &"c=1; ".repeat(3000))]);
        r.method = "POST".into();
        r.query_string = format!("a{}=1&b=2", "[x]".repeat(10_000));
        r.body = "v=1&".repeat(1_000_000).into_bytes();
        let t = std::time::Instant::now();
        finish_request(&mut r, None, "application/x-www-form-urlencoded");
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(r.get, rf_core::json!({"b":"2"}));
        assert_eq!(r.post, rf_core::json!({"v":"1"}));
        assert_eq!(r.cookies.len(), 1);
    }
}
