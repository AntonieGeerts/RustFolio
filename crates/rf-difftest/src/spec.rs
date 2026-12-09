//! Request specifications and the URL-file format.
//!
//! One request per line; blank lines and `#` comments are ignored:
//!
//! ```text
//! [@anon|@admin|@both] [@serial] [@write] [GET|POST|HEAD|OPTIONS|PUT|PATCH|DELETE] <path-or-url> [body]
//! ```
//!
//! * `@anon` (default) fetches logged out, `@admin` only logged in (needs `--login`),
//!   `@both` once each way.
//! * `@serial` forces the request into the serial phase (requests with side effects whose
//!   order must be identical on both servers, e.g. `post-new.php` creating auto-drafts).
//! * `@write` marks a request that changes content (creates posts, comments …): it runs in the
//!   final phase, after every other request, in list order (implies `@serial`).
//! * The path is relative to the site root (`/about/`); absolute URLs are reduced to their
//!   path + query. Fragments are dropped.
//! * The body (rest of the line) is sent verbatim with `\n` escapes decoded; its content type
//!   is guessed: `<?xml`/`<methodCall` → `text/xml`, `{`/`[` → `application/json`, otherwise
//!   `application/x-www-form-urlencoded`.

use serde::Serialize;

/// Which login state(s) a request is fetched with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
pub enum AuthMode {
    Anon,
    Admin,
    Both,
}

/// The concrete login state of one fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
pub enum Auth {
    Anon,
    Admin,
}

impl Auth {
    pub fn as_str(self) -> &'static str {
        match self {
            Auth::Anon => "anon",
            Auth::Admin => "admin",
        }
    }
}

/// Coarse classification used for the summary breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, PartialOrd, Ord)]
pub enum Category {
    Front,
    Feed,
    Sitemap,
    Rest,
    Login,
    Admin,
    Ajax,
    XmlRpc,
    Static,
    Other,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Front => "front",
            Category::Feed => "feed",
            Category::Sitemap => "sitemap",
            Category::Rest => "rest",
            Category::Login => "login",
            Category::Admin => "admin",
            Category::Ajax => "ajax",
            Category::XmlRpc => "xmlrpc",
            Category::Static => "static",
            Category::Other => "other",
        }
    }
}

/// One request to send identically to both servers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct ReqSpec {
    pub method: String,
    /// Path + query, always starting with `/`.
    pub path: String,
    pub body: Option<String>,
    pub content_type: Option<String>,
    /// Extra request headers.
    pub headers: Vec<(String, String)>,
    pub auth: AuthMode,
    /// Run in the serial phase (state-changing requests).
    pub serial: bool,
    /// Content-changing request: runs in the final phase, after every other request.
    pub write: bool,
    /// Optional human label (shown in reports), e.g. the XML-RPC method name.
    pub label: Option<String>,
}

impl ReqSpec {
    pub fn get(path: impl Into<String>) -> ReqSpec {
        ReqSpec {
            method: "GET".into(),
            path: normalize_path(&path.into()),
            body: None,
            content_type: None,
            headers: Vec::new(),
            auth: AuthMode::Anon,
            serial: false,
            write: false,
            label: None,
        }
    }

    pub fn post(path: impl Into<String>, body: impl Into<String>) -> ReqSpec {
        let body = body.into();
        let ct = guess_content_type(&body);
        ReqSpec {
            method: "POST".into(),
            body: Some(body),
            content_type: Some(ct.into()),
            ..ReqSpec::get(path)
        }
    }

    pub fn method(mut self, m: &str) -> ReqSpec {
        self.method = m.to_ascii_uppercase();
        self
    }
    pub fn auth(mut self, a: AuthMode) -> ReqSpec {
        self.auth = a;
        self
    }
    pub fn both(self) -> ReqSpec {
        self.auth(AuthMode::Both)
    }
    pub fn admin(self) -> ReqSpec {
        self.auth(AuthMode::Admin)
    }
    pub fn serial(mut self) -> ReqSpec {
        self.serial = true;
        self
    }
    /// Mark as content-changing (final phase, implies serial).
    pub fn write(mut self) -> ReqSpec {
        self.serial = true;
        self.write = true;
        self
    }
    pub fn label(mut self, l: impl Into<String>) -> ReqSpec {
        self.label = Some(l.into());
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> ReqSpec {
        self.headers.push((k.to_string(), v.to_string()));
        self
    }

    /// Identity used for de-duplication (auth mode excluded: merged separately).
    pub fn key(&self) -> String {
        format!(
            "{} {} {}",
            self.method,
            self.path,
            self.body.as_deref().unwrap_or("")
        )
    }

    /// `METHOD path` plus the label, for display and `--filter`.
    pub fn display(&self) -> String {
        match &self.label {
            Some(l) => format!("{} {} [{}]", self.method, self.path, l),
            None => format!("{} {}", self.method, self.path),
        }
    }

    /// Login states this spec is fetched with, given whether a login is available.
    pub fn auths(&self, logged_in_available: bool) -> Vec<Auth> {
        match (self.auth, logged_in_available) {
            (AuthMode::Anon, _) => vec![Auth::Anon],
            (AuthMode::Admin, true) => vec![Auth::Admin],
            (AuthMode::Admin, false) => vec![],
            (AuthMode::Both, true) => vec![Auth::Anon, Auth::Admin],
            (AuthMode::Both, false) => vec![Auth::Anon],
        }
    }

    pub fn category(&self) -> Category {
        categorize(&self.path)
    }

    /// Whether the request is a REST API request (gets the `X-WP-Nonce` header when logged in).
    pub fn is_rest(&self) -> bool {
        self.path.starts_with("/wp-json") || self.path.contains("rest_route=")
    }
}

/// Classify a path.
pub fn categorize(path: &str) -> Category {
    let p = path.split('?').next().unwrap_or("");
    let q = path.split_once('?').map(|x| x.1).unwrap_or("");
    if p.starts_with("/wp-json") || q.contains("rest_route=") {
        Category::Rest
    } else if p.starts_with("/wp-admin/admin-ajax.php") {
        Category::Ajax
    } else if p.starts_with("/wp-admin") {
        Category::Admin
    } else if p.starts_with("/wp-login.php") {
        Category::Login
    } else if p.starts_with("/xmlrpc.php") {
        Category::XmlRpc
    } else if p.contains("sitemap") || q.contains("sitemap=") {
        Category::Sitemap
    } else if p.contains("/feed") || q.contains("feed=") {
        Category::Feed
    } else if p.starts_with("/wp-content/") || p.starts_with("/wp-includes/") {
        Category::Static
    } else if p.ends_with(".php") && p != "/index.php" {
        Category::Other
    } else {
        Category::Front
    }
}

/// Reduce a URL or path to `/path?query` (no scheme/host, no fragment).
pub fn normalize_path(s: &str) -> String {
    let mut s = s.trim();
    if let Some(i) = s.find('#') {
        s = &s[..i];
    }
    let rest = if let Some(i) = s.find("://") {
        let after = &s[i + 3..];
        match after.find('/') {
            Some(j) => &after[j..],
            None => match after.find('?') {
                Some(j) => &after[j..],
                None => "",
            },
        }
    } else {
        s
    };
    if rest.is_empty() {
        "/".to_string()
    } else if rest.starts_with('/') {
        rest.to_string()
    } else {
        format!("/{rest}")
    }
}

pub fn guess_content_type(body: &str) -> &'static str {
    let b = body.trim_start();
    if b.starts_with("<?xml") || b.starts_with("<methodCall") {
        "text/xml"
    } else if b.starts_with('{') || b.starts_with('[') {
        "application/json"
    } else {
        "application/x-www-form-urlencoded"
    }
}

/// Parse the URL-file format (see module docs). Errors carry the line number.
pub fn parse_url_file(text: &str) -> Result<Vec<ReqSpec>, String> {
    let mut out = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut auth = AuthMode::Anon;
        let mut serial = false;
        let mut write = false;
        let mut method = "GET".to_string();
        let mut rest = line;
        loop {
            let (tok, after) = split_token(rest);
            match tok {
                "@anon" => auth = AuthMode::Anon,
                "@admin" => auth = AuthMode::Admin,
                "@both" => auth = AuthMode::Both,
                "@serial" => serial = true,
                "@write" => {
                    serial = true;
                    write = true;
                }
                t if is_method(t) => {
                    method = t.to_string();
                    rest = after;
                    break;
                }
                _ => break,
            }
            rest = after;
        }
        let (path, body) = split_token(rest);
        if path.is_empty() {
            return Err(format!("line {}: missing path", n + 1));
        }
        let mut spec = ReqSpec::get(path);
        spec.method = method;
        spec.auth = auth;
        spec.serial = serial;
        spec.write = write;
        let body = body.trim();
        if !body.is_empty() {
            let b = body.replace("\\n", "\n");
            spec.content_type = Some(guess_content_type(&b).to_string());
            spec.body = Some(b);
        }
        out.push(spec);
    }
    Ok(out)
}

fn is_method(t: &str) -> bool {
    matches!(
        t,
        "GET" | "POST" | "HEAD" | "OPTIONS" | "PUT" | "PATCH" | "DELETE"
    )
}

fn split_token(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    }
}

/// Merge duplicate specs (same method/path/body): auth modes are unioned, `serial` is sticky,
/// the first label wins. Order of first occurrence is preserved.
pub fn dedupe(specs: Vec<ReqSpec>) -> Vec<ReqSpec> {
    let mut index: std::collections::HashMap<String, usize> = Default::default();
    let mut out: Vec<ReqSpec> = Vec::new();
    for s in specs {
        let k = s.key();
        if let Some(&i) = index.get(&k) {
            let e = &mut out[i];
            e.auth = match (e.auth, s.auth) {
                (a, b) if a == b => a,
                _ => AuthMode::Both,
            };
            e.serial |= s.serial;
            e.write |= s.write;
            if e.label.is_none() {
                e.label = s.label;
            }
            for h in s.headers {
                if !e.headers.contains(&h) {
                    e.headers.push(h);
                }
            }
        } else {
            index.insert(k, out.len());
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_url_file() {
        let t = "# c\n/\n@admin /wp-admin/\n@both @serial POST /xmlrpc.php <?xml version=\"1.0\"?>\\n<methodCall/>\nhttp://127.0.0.1:8083/about/#x\nHEAD /feed/\n@admin @write DELETE /wp-json/wp/v2/comments/1?force=true\n";
        let v = parse_url_file(t).unwrap();
        assert_eq!(v.len(), 6);
        assert!(v[5].write && v[5].serial && v[5].method == "DELETE");
        assert!(!v[2].write);
        assert_eq!(v[0].path, "/");
        assert_eq!(v[1].auth, AuthMode::Admin);
        assert_eq!(v[2].method, "POST");
        assert!(v[2].serial);
        assert_eq!(v[2].auth, AuthMode::Both);
        assert_eq!(
            v[2].body.as_deref(),
            Some("<?xml version=\"1.0\"?>\n<methodCall/>")
        );
        assert_eq!(v[2].content_type.as_deref(), Some("text/xml"));
        assert_eq!(v[3].path, "/about/");
        assert_eq!(v[4].method, "HEAD");
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(normalize_path("http://h:1"), "/");
        assert_eq!(normalize_path("http://h:1?x=1"), "/?x=1");
        assert_eq!(normalize_path("about/"), "/about/");
        assert_eq!(normalize_path("/a/#frag"), "/a/");
    }

    #[test]
    fn dedupes() {
        let v = dedupe(vec![
            ReqSpec::get("/a"),
            ReqSpec::get("/a").admin(),
            ReqSpec::get("/b"),
        ]);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].auth, AuthMode::Both);
    }

    #[test]
    fn categories() {
        assert_eq!(categorize("/wp-json/wp/v2/posts"), Category::Rest);
        assert_eq!(categorize("/?rest_route=/"), Category::Rest);
        assert_eq!(
            categorize("/wp-admin/admin-ajax.php?action=x"),
            Category::Ajax
        );
        assert_eq!(categorize("/wp-admin/edit.php"), Category::Admin);
        assert_eq!(categorize("/feed/atom/"), Category::Feed);
        assert_eq!(
            categorize("/wp-sitemap-posts-post-1.xml"),
            Category::Sitemap
        );
        assert_eq!(categorize("/about/"), Category::Front);
    }
}
