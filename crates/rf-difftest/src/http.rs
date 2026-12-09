//! HTTP client side: one [`Site`] per server, with a cookie jar for the logged-in session.
//!
//! Requests are sent exactly as specified (no automatic redirects, no `Accept-Encoding`, a fixed
//! `User-Agent`), so both servers receive byte-identical requests apart from the `Host` header
//! and the cookies of their own session.

use crate::spec::{Auth, ReqSpec};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use ureq::config::AutoHeaderValue;

pub const USER_AGENT: &str = "rf-difftest/0.1";

/// A response as captured from one server.
#[derive(Debug, Clone, Default)]
pub struct Fetched {
    pub status: u16,
    /// Header names lower-cased, in received order (repeated headers kept).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub elapsed_ms: u64,
    /// Transport error (connection refused, timeout ...). `status` is 0 then.
    pub error: Option<String>,
    /// Unix time (seconds) when the request started / ended.
    pub started: i64,
    pub ended: i64,
}

impl Fetched {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn header_all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }
    pub fn content_type(&self) -> &str {
        self.header("content-type").unwrap_or("")
    }
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// A minimal cookie jar: name → (value, path). Domain is always the site host.
#[derive(Debug, Default)]
pub struct CookieJar {
    cookies: BTreeMap<String, (String, String)>,
}

impl CookieJar {
    /// Apply one `Set-Cookie` header value.
    pub fn store(&mut self, set_cookie: &str) {
        let mut parts = set_cookie.split(';');
        let Some(nv) = parts.next() else { return };
        let Some((name, value)) = nv.split_once('=') else {
            return;
        };
        let name = name.trim().to_string();
        let value = value.trim().to_string();
        let mut path = "/".to_string();
        let mut expired = value.is_empty() || value == "deleted" || value == " ";
        for a in parts {
            let a = a.trim();
            let (k, v) = a.split_once('=').unwrap_or((a, ""));
            match k.to_ascii_lowercase().as_str() {
                "path" => path = v.to_string(),
                "max-age" => {
                    if v.trim().parse::<i64>().map(|n| n <= 0).unwrap_or(false) {
                        expired = true;
                    }
                }
                "expires" => {
                    if let Some(t) = crate::normalize::parse_http_date(v)
                        && t < chrono::Utc::now().timestamp()
                    {
                        expired = true;
                    }
                }
                _ => {}
            }
        }
        let key = format!("{name}\u{0}{path}");
        if expired {
            self.cookies.remove(&key);
        } else {
            self.cookies.insert(key, (value, path));
        }
    }

    /// `Cookie:` header value for a request path (`None` if no cookie applies).
    pub fn header_for(&self, req_path: &str) -> Option<String> {
        let p = req_path.split('?').next().unwrap_or("/");
        let mut v: Vec<(usize, String)> = self
            .cookies
            .iter()
            .filter(|(_, (_, path))| path_matches(p, path))
            .map(|(k, (val, path))| {
                (
                    path.len(),
                    format!("{}={}", k.split('\u{0}').next().unwrap_or(""), val),
                )
            })
            .collect();
        // RFC 6265: longer paths first.
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        if v.is_empty() {
            None
        } else {
            Some(v.into_iter().map(|x| x.1).collect::<Vec<_>>().join("; "))
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.cookies
            .keys()
            .map(|k| k.split('\u{0}').next().unwrap_or("").to_string())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    /// All cookies as `(name, value, path)`.
    pub fn entries(&self) -> Vec<(String, String, String)> {
        self.cookies
            .iter()
            .map(|(k, (v, p))| {
                (
                    k.split('\u{0}').next().unwrap_or("").to_string(),
                    v.clone(),
                    p.clone(),
                )
            })
            .collect()
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    pub fn set(&mut self, name: &str, value: &str, path: &str) {
        self.cookies.insert(
            format!("{name}\u{0}{path}"),
            (value.to_string(), path.to_string()),
        );
    }
}

fn path_matches(req: &str, cookie_path: &str) -> bool {
    if cookie_path.is_empty() || cookie_path == "/" {
        return true;
    }
    req == cookie_path
        || (req.starts_with(cookie_path)
            && (cookie_path.ends_with('/') || req[cookie_path.len()..].starts_with('/')))
}

/// One server under test.
pub struct Site {
    /// Name used in reports (`php` / `rs`).
    pub name: String,
    /// Base URL without trailing slash, e.g. `http://127.0.0.1:8083`.
    pub base: String,
    agent: ureq::Agent,
    /// Logged-in session cookies.
    pub jar: Mutex<CookieJar>,
    /// REST nonce of the logged-in session (sent as `X-WP-Nonce` on REST requests).
    pub rest_nonce: Mutex<Option<String>>,
    /// Origin placeholders expanded in request paths/bodies (`{SITE}`, `{SITE_ENC}`, `{HOST}` …).
    tokens: Vec<(String, String)>,
}

/// Placeholder → value pairs for an origin (see [`origin_to_tokens`]).
pub fn origin_tokens(base: &str) -> Vec<(String, String)> {
    let base = base.trim_end_matches('/');
    let hostport = base.split_once("://").map(|x| x.1).unwrap_or(base);
    vec![
        ("{SITE_ENC}".into(), urlencode(base)),
        ("{SITE_JSON}".into(), base.replace('/', "\\/")),
        ("{SITE}".into(), base.to_string()),
        ("{HOST_ENC}".into(), urlencode(hostport)),
        ("{HOST}".into(), hostport.to_string()),
    ]
}

/// Replace a site's origin (plain, URL-encoded, JSON-escaped, bare host) by placeholders so
/// that a request discovered on one server can be replayed on the other.
pub fn origin_to_tokens(base: &str, s: &str) -> String {
    let mut out = s.to_string();
    for (tok, val) in origin_tokens(base) {
        out = out.replace(&val, &tok);
        if tok.ends_with("_ENC}") {
            out = out.replace(&val.to_ascii_lowercase(), &tok);
        }
    }
    out
}

impl Site {
    pub fn new(name: &str, base: &str, timeout: Duration) -> Site {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(USER_AGENT)
            .accept_encoding(AutoHeaderValue::None)
            .timeout_global(Some(timeout))
            .timeout_connect(Some(Duration::from_secs(3).min(timeout)))
            .allow_non_standard_methods(true)
            .build()
            .into();
        Site {
            name: name.to_string(),
            base: base.trim_end_matches('/').to_string(),
            agent,
            jar: Mutex::new(CookieJar::default()),
            rest_nonce: Mutex::new(None),
            tokens: origin_tokens(base),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    /// Expand origin placeholders for this site.
    pub fn expand(&self, s: &str) -> String {
        if !s.contains('{') {
            return s.to_string();
        }
        let mut out = s.to_string();
        for (tok, val) in &self.tokens {
            out = out.replace(tok.as_str(), val);
        }
        out
    }

    /// Send a spec with the given login state.
    pub fn fetch(&self, spec: &ReqSpec, auth: Auth) -> Fetched {
        let mut headers: Vec<(String, String)> = spec.headers.clone();
        if let Some(ct) = &spec.content_type {
            headers.push(("Content-Type".into(), ct.clone()));
        }
        if auth == Auth::Admin {
            if let Some(c) = self.jar.lock().unwrap().header_for(&spec.path) {
                headers.push(("Cookie".into(), c));
            }
            if spec.is_rest()
                && let Some(n) = self.rest_nonce.lock().unwrap().clone()
            {
                headers.push(("X-WP-Nonce".into(), n));
            }
        }
        let headers: Vec<(String, String)> = headers
            .into_iter()
            .map(|(k, v)| (k, self.expand(&v)))
            .collect();
        let body = spec.body.as_deref().map(|b| self.expand(b));
        let f = self.raw(
            &spec.method,
            &self.expand(&spec.path),
            &headers,
            body.as_deref().map(str::as_bytes),
        );
        if auth == Auth::Admin {
            let mut jar = self.jar.lock().unwrap();
            for v in f.header_all("set-cookie") {
                jar.store(v);
            }
        }
        f
    }

    /// Low-level request.
    pub fn raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Fetched {
        let started = chrono::Utc::now().timestamp();
        let t0 = Instant::now();
        let url = self.url(path);
        let mut b = ureq::http::Request::builder().method(method).uri(&url);
        for (k, v) in headers {
            b = b.header(k.as_str(), v.as_str());
        }
        let result = match body {
            Some(data) => match b.body(data.to_vec()) {
                Ok(req) => self.agent.run(req),
                Err(e) => return error_fetch(format!("bad request: {e}"), started, t0),
            },
            None => match b.body(()) {
                Ok(req) => self.agent.run(req),
                Err(e) => return error_fetch(format!("bad request: {e}"), started, t0),
            },
        };
        match result {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let headers: Vec<(String, String)> = resp
                    .headers()
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.as_str().to_ascii_lowercase(),
                            String::from_utf8_lossy(v.as_bytes()).into_owned(),
                        )
                    })
                    .collect();
                let body = if method == "HEAD" {
                    Vec::new()
                } else {
                    match resp
                        .body_mut()
                        .with_config()
                        .limit(256 * 1024 * 1024)
                        .read_to_vec()
                    {
                        Ok(b) => b,
                        Err(e) => {
                            let mut f = error_fetch(format!("body read error: {e}"), started, t0);
                            f.status = status;
                            f.headers = headers;
                            return f;
                        }
                    }
                };
                Fetched {
                    status,
                    headers,
                    body,
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                    error: None,
                    started,
                    ended: chrono::Utc::now().timestamp(),
                }
            }
            Err(e) => error_fetch(e.to_string(), started, t0),
        }
    }

    /// Whether the server answers at all (any HTTP status).
    pub fn reachable(&self) -> Result<u16, String> {
        let f = self.raw("GET", "/wp-includes/images/blank.gif", &[], None);
        match f.error {
            Some(e) => Err(e),
            None => Ok(f.status),
        }
    }

    /// Log in through wp-login.php like a browser. Returns the exchanged requests (for the
    /// report) and whether a `wordpress_logged_in_*` cookie was obtained.
    pub fn login(&self, user: &str, pass: &str) -> (Vec<(ReqSpec, Fetched)>, bool) {
        let mut steps = Vec::new();
        let get = ReqSpec::get("/wp-login.php").label("login: form");
        let f = self.raw("GET", &get.path, &[], None);
        steps.push((get, f));
        {
            let mut jar = self.jar.lock().unwrap();
            jar.set("wordpress_test_cookie", "WP%20Cookie%20check", "/");
        }
        let body = format!(
            "log={}&pwd={}&wp-submit=Log+In&redirect_to={}&testcookie=1",
            urlencode(user),
            urlencode(pass),
            urlencode(&format!("{}/wp-admin/", self.base))
        );
        let post = ReqSpec::post("/wp-login.php", body).label("login: submit");
        let cookie = self
            .jar
            .lock()
            .unwrap()
            .header_for("/wp-login.php")
            .unwrap_or_default();
        let f = self.raw(
            "POST",
            &post.path,
            &[
                (
                    "Content-Type".into(),
                    "application/x-www-form-urlencoded".into(),
                ),
                ("Cookie".into(), cookie),
            ],
            post.body.as_deref().map(str::as_bytes),
        );
        {
            let mut jar = self.jar.lock().unwrap();
            for v in f.header_all("set-cookie") {
                jar.store(v);
            }
        }
        steps.push((post, f));
        let ok = self
            .jar
            .lock()
            .unwrap()
            .names()
            .iter()
            .any(|n| n.starts_with("wordpress_logged_in_"));
        if ok {
            // REST cookie authentication needs a nonce.
            let spec = ReqSpec::get("/wp-admin/admin-ajax.php?action=rest-nonce")
                .admin()
                .label("login: rest nonce");
            let f = self.fetch(&spec, Auth::Admin);
            if f.status == 200 {
                let n = f.body_text().trim().to_string();
                if !n.is_empty() && n.len() <= 32 && n.chars().all(|c| c.is_ascii_alphanumeric()) {
                    *self.rest_nonce.lock().unwrap() = Some(n);
                }
            }
            steps.push((spec, f));
        }
        (steps, ok)
    }
}

fn error_fetch(e: String, started: i64, t0: Instant) -> Fetched {
    Fetched {
        status: 0,
        error: Some(e),
        elapsed_ms: t0.elapsed().as_millis() as u64,
        started,
        ended: chrono::Utc::now().timestamp(),
        ..Default::default()
    }
}

/// `application/x-www-form-urlencoded` encoding of one value.
pub fn urlencode(s: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(s, SET).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_jar_paths_and_expiry() {
        let mut j = CookieJar::default();
        j.store("wordpress_abc=v1; path=/wp-admin; HttpOnly");
        j.store("wordpress_logged_in_abc=v2; path=/; HttpOnly");
        j.store("wordpress_test_cookie=WP%20Cookie%20check; path=/");
        assert_eq!(
            j.header_for("/wp-admin/edit.php").unwrap(),
            "wordpress_abc=v1; wordpress_logged_in_abc=v2; wordpress_test_cookie=WP%20Cookie%20check"
        );
        assert_eq!(
            j.header_for("/about/").unwrap(),
            "wordpress_logged_in_abc=v2; wordpress_test_cookie=WP%20Cookie%20check"
        );
        assert!(!path_matches("/wp-adminx", "/wp-admin"));
        j.store(
            "wordpress_test_cookie=%20; expires=Thu, 01-Jan-1970 00:00:01 GMT; Max-Age=0; path=/",
        );
        assert_eq!(
            j.header_for("/about/").unwrap(),
            "wordpress_logged_in_abc=v2"
        );
    }

    #[test]
    fn origin_placeholders() {
        let t = origin_to_tokens(
            "http://127.0.0.1:8083",
            "/?url=http%3A%2F%2F127.0.0.1%3A8083%2Fa%2F&b=http://127.0.0.1:8083/x",
        );
        assert_eq!(t, "/?url={SITE_ENC}%2Fa%2F&b={SITE}/x");
        let s = Site::new("rs", "http://127.0.0.1:8091", Duration::from_secs(1));
        assert_eq!(
            s.expand(&t),
            "/?url=http%3A%2F%2F127.0.0.1%3A8091%2Fa%2F&b=http://127.0.0.1:8091/x"
        );
    }

    #[test]
    fn urlencodes() {
        assert_eq!(urlencode("a b&c/d"), "a%20b%26c%2Fd");
    }
}
