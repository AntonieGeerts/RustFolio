//! End-to-end run of the harness against two tiny in-process mock "WordPress" servers:
//! login through wp-login.php, REST nonce, crawling, normalization, report files, --rerun.

use rf_difftest::run::{self, Options};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(1);

struct Req {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    #[allow(dead_code)]
    body: String,
}

fn md5hex(s: &str) -> String {
    rf_difftest::normalize::hex_md5(s)
}

/// Fake nonce. Logged in it differs per server and per call (like a nonce bound to a session
/// token); logged out it is deterministic, like WordPress' nonces for user 0 (same salts, empty
/// session token), and the harness compares those exactly.
fn nonce(logged_in: bool) -> String {
    if !logged_in {
        return "0a1b2c3d4e".into();
    }
    format!(
        "{:010x}",
        0xabc0000000u64 + COUNTER.fetch_add(7919, Ordering::SeqCst)
    )
}

fn handle(base: &str, variant: bool, r: &Req) -> (u16, Vec<(String, String)>, String) {
    let cookie = r
        .headers
        .iter()
        .find(|(k, _)| k == "cookie")
        .map(|x| x.1.clone())
        .unwrap_or_default();
    let logged_in = cookie.contains(&format!("wordpress_logged_in_{}=", md5hex(base)));
    let now = chrono::Utc::now();
    let html = |body: &str| {
        format!(
            "<!DOCTYPE html>\n<html lang=\"en-US\"><head><title>T</title></head>\n<body>\n{body}\n</body></html>\n"
        )
    };
    let hdr = |ct: &str| vec![("Content-Type".to_string(), ct.to_string())];
    match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/wp-includes/images/blank.gif") => (200, hdr("image/gif"), "GIF89a".into()),
        ("GET", "/wp-login.php") => {
            let mut h = hdr("text/html; charset=UTF-8");
            h.push((
                "Set-Cookie".into(),
                "wordpress_test_cookie=WP%20Cookie%20check; path=/".into(),
            ));
            (
                200,
                h,
                html(&format!(
                    "<form method=\"post\" action=\"{base}/wp-login.php\"><input type=\"hidden\" name=\"_wpnonce\" value=\"{}\"></form>",
                    nonce(false)
                )),
            )
        }
        ("POST", "/wp-login.php") => {
            let mut h = hdr("text/html; charset=UTF-8");
            h.push((
                "Set-Cookie".into(),
                format!(
                    "wordpress_logged_in_{}=admin%7C{}%7C{}; path=/; HttpOnly",
                    md5hex(base),
                    now.timestamp() + 172800,
                    nonce(true)
                ),
            ));
            h.push(("Location".into(), format!("{base}/wp-admin/")));
            (302, h, String::new())
        }
        ("GET", "/wp-admin/admin-ajax.php?action=rest-nonce") => {
            if logged_in {
                (200, hdr("text/html"), nonce(true))
            } else {
                (400, hdr("text/html"), "0".into())
            }
        }
        ("GET", "/") => (
            200,
            hdr("text/html; charset=UTF-8"),
            html(&format!(
                "<a href=\"{base}/about/\">About</a> <a href=\"/feed/\">Feed</a> <a href=\"https://example.org/\">ext</a>\n<p>Generated at {} — nonce <span data-nonce=\"{}\"></span></p>\n<script>var wpApiSettings = {{\"root\":\"{}\\/wp-json\\/\",\"nonce\":\"{}\"}};</script>",
                now.format("%Y-%m-%d %H:%M:%S"),
                nonce(logged_in),
                base.replace('/', "\\/"),
                nonce(logged_in)
            )),
        ),
        ("GET", "/form/") => (
            200,
            hdr("text/html; charset=UTF-8"),
            html(&format!(
                "<form><input type=\"hidden\" name=\"_wpnonce\" value=\"{}\"></form>",
                if variant && !logged_in {
                    "0a1b2c3d4f".to_string()
                } else {
                    nonce(logged_in)
                }
            )),
        ),
        ("GET", "/about/") => (
            200,
            hdr("text/html; charset=UTF-8"),
            html(if variant {
                "<h1>About us</h1>"
            } else {
                "<h1>About</h1>"
            }),
        ),
        ("GET", "/feed/") => (
            200,
            hdr("application/rss+xml; charset=UTF-8"),
            format!(
                "<?xml version=\"1.0\"?><rss><channel><link>{base}/</link><lastBuildDate>{}</lastBuildDate></channel></rss>",
                now.format("%a, %d %b %Y %H:%M:%S +0000")
            ),
        ),
        ("GET", "/wp-json/wp/v2/users/me") => {
            let has_nonce = r.headers.iter().any(|(k, _)| k == "x-wp-nonce");
            if logged_in && has_nonce {
                let mut h = hdr("application/json; charset=UTF-8");
                h.push(("X-WP-Nonce".into(), nonce(true)));
                (
                    200,
                    h,
                    format!(
                        "{{\"id\":1,\"name\":\"admin\",\"link\":\"{}\\/author\\/admin\\/\",\"x\":{}}}",
                        base.replace('/', "\\/"),
                        if variant { 2 } else { 1 }
                    ),
                )
            } else {
                (401, hdr("application/json; charset=UTF-8"), "{\"code\":\"rest_not_logged_in\",\"message\":\"You are not currently logged in.\",\"data\":{\"status\":401}}".into())
            }
        }
        ("GET", "/wp-admin/") => {
            if logged_in {
                (
                    200,
                    hdr("text/html; charset=UTF-8"),
                    html(
                        "<h1>Dashboard</h1><a href=\"edit.php\">rel</a><a href=\"/wp-admin/edit.php?post_type=page\">Pages</a><a href=\"/wp-admin/post.php?post=1&amp;action=trash&amp;_wpnonce=1\">Trash</a>",
                    ),
                )
            } else {
                let mut h = hdr("text/html; charset=UTF-8");
                h.push((
                    "Location".into(),
                    format!(
                        "{base}/wp-login.php?redirect_to={}&reauth=1",
                        rf_difftest::http::urlencode(&format!("{base}/wp-admin/"))
                    ),
                ));
                (302, h, String::new())
            }
        }
        _ => (
            404,
            hdr("text/html; charset=UTF-8"),
            html("<h1>Not found</h1>"),
        ),
    }
}

fn serve(listener: TcpListener, variant: bool) {
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let base = base.clone();
            std::thread::spawn(move || {
                let _ = one(stream, &base, variant);
            });
        }
    });
}

fn one(mut stream: TcpStream, base: &str, variant: bool) -> std::io::Result<()> {
    let mut rd = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    rd.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    loop {
        let mut l = String::new();
        rd.read_line(&mut l)?;
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let len: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    rd.read_exact(&mut body)?;
    let req = Req {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    let (status, hdrs, body) = handle(base, variant, &req);
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nConnection: close\r\nContent-Length: {}\r\nDate: {}\r\n",
        body.len(),
        chrono::Utc::now().to_rfc2822()
    );
    for (k, v) in hdrs {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())?;
    if req.method != "HEAD" {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

fn start(variant: bool) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    serve(l, variant);
    base
}

#[test]
fn end_to_end_against_mock_servers() {
    let a = start(false);
    let b = start(true);
    let dir = tempfile::tempdir().unwrap();
    let urls = dir.path().join("urls.txt");
    std::fs::write(&urls, "# test\n/\n@admin /\n@both /wp-admin/\n@admin /wp-json/wp/v2/users/me\n/wp-json/wp/v2/users/me\n/nope/\n@both /form/\n").unwrap();
    let args: Vec<String> = [
        "--php",
        &a,
        "--rs",
        &b,
        "--login",
        "admin:secret",
        "--urls",
        urls.to_str().unwrap(),
        "--no-builtin",
        "--db",
        "none",
        "--crawl",
        "10",
        "--crawl-admin",
        "5",
        "--out",
        dir.path().to_str().unwrap(),
        "--quiet",
        "--save-bodies",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let o: Options = run::parse_args(&args).unwrap();
    let out = run::run(&o).unwrap();
    assert!(!out.all_identical);
    let rows = &out.rows;
    let find = |auth: &str, path: &str| {
        rows.iter()
            .find(|r| r.auth.as_str() == auth && r.path == path)
            .unwrap_or_else(|| {
                panic!(
                    "no row {auth} {path}: {:?}",
                    rows.iter()
                        .map(|r| (r.auth.as_str(), r.path.clone()))
                        .collect::<Vec<_>>()
                )
            })
    };
    // Login steps are compared too and normalize to equal.
    for r in rows
        .iter()
        .filter(|r| r.label.as_deref().is_some_and(|l| l.starts_with("login: ")))
    {
        assert!(r.ok, "{} {:?}", r.display(), r.cmp);
    }
    // Home: different hosts and "now" timestamps normalize away; logged in, the session-bound
    // nonces are masked (no shared session).
    assert!(find("anon", "/").ok, "{:?}", find("anon", "/").cmp);
    assert!(find("admin", "/").ok, "{:?}", find("admin", "/").cmp);
    // Anonymous nonces are compared exactly.
    let form = find("anon", "/form/");
    assert!(!form.ok);
    assert!(
        form.cmp
            .first_diff
            .as_deref()
            .unwrap()
            .contains("0a1b2c3d4f"),
        "{:?}",
        form.cmp.first_diff
    );
    assert!(find("admin", "/form/").ok);
    // Admin crawl: same-site wp-admin links of logged-in pages (never nonce links).
    let pages = find("admin", "/wp-admin/edit.php?post_type=page");
    assert_eq!(pages.label.as_deref(), Some("crawl-admin"));
    assert!(!rows.iter().any(|r| r.path.contains("action=trash")));
    // Crawled link with a real difference.
    let about = find("anon", "/about/");
    assert!(!about.ok);
    assert_eq!(about.label.as_deref(), Some("crawl"));
    assert!(
        about
            .cmp
            .first_diff
            .as_deref()
            .unwrap()
            .contains("php `About` vs rs `About us`"),
        "{:?}",
        about.cmp.first_diff
    );
    assert!(about.diff_file.is_some());
    // Feed crawled from the home page; lastBuildDate is "now".
    assert!(
        find("anon", "/feed/").ok,
        "{:?}",
        find("anon", "/feed/").cmp
    );
    // Logged out admin redirects to the login page (Location normalized), logged in works.
    assert!(
        find("anon", "/wp-admin/").ok,
        "{:?}",
        find("anon", "/wp-admin/").cmp
    );
    assert!(find("admin", "/wp-admin/").ok);
    // REST with cookie + X-WP-Nonce; JSON diff with a path.
    let me = find("admin", "/wp-json/wp/v2/users/me");
    assert_eq!(me.cmp.status_php, 200);
    assert_eq!(me.cmp.json_paths, vec!["$.x: 1 vs 2"]);
    assert!(find("anon", "/wp-json/wp/v2/users/me").ok);
    assert!(find("anon", "/nope/").ok);
    // External link not crawled.
    assert!(!rows.iter().any(|r| r.path.contains("example.org")));
    // Report files.
    let rep = out.report_dir.unwrap();
    let md = std::fs::read_to_string(rep.join("summary.md")).unwrap();
    assert!(md.contains("| **all** |"), "{md}");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(rep.join("summary.json")).unwrap()).unwrap();
    assert!(json["rows"].as_array().unwrap().len() >= 8);
    let diff = std::fs::read_to_string(rep.join(about.diff_file.as_ref().unwrap())).unwrap();
    assert!(
        diff.contains("-<h1>About</h1>") && diff.contains("+<h1>About us</h1>"),
        "{diff}"
    );
    assert!(std::fs::read_dir(rep.join("bodies")).unwrap().count() >= 2);

    // --rerun replays exactly the differing requests.
    std::thread::sleep(std::time::Duration::from_millis(1100)); // new timestamped report dir
    let mut args2 = vec![
        "--php".to_string(),
        a.clone(),
        "--rs".into(),
        b.clone(),
        "--login".into(),
        "admin:secret".into(),
        "--quiet".into(),
    ];
    args2.extend([
        "--out".into(),
        dir.path().to_str().unwrap().to_string(),
        "--rerun".into(),
        rep.to_str().unwrap().to_string(),
    ]);
    let o2 = run::parse_args(&args2).unwrap();
    let out2 = run::run(&o2).unwrap();
    let mut replayed: Vec<String> = out2
        .rows
        .iter()
        .filter(|r| {
            r.label
                .as_deref()
                .map(|l| !l.starts_with("login: "))
                .unwrap_or(true)
        })
        .map(|r| format!("{} {}", r.auth.as_str(), r.path))
        .collect();
    replayed.sort();
    assert_eq!(
        replayed,
        vec![
            "admin /wp-json/wp/v2/users/me",
            "anon /about/",
            "anon /form/"
        ]
    );
}

#[test]
fn unreachable_server_is_reported() {
    let a = start(false);
    // A port that is bound but never answers would hang; use a closed listener's port instead.
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let o = run::parse_args(&[
        "--php".into(),
        a,
        "--rs".into(),
        format!("http://127.0.0.1:{port}"),
        "--db".into(),
        "none".into(),
        "--quiet".into(),
        "--timeout".into(),
        "3".into(),
    ])
    .unwrap();
    let e = run::run(&o).err().unwrap();
    assert!(e.contains("not reachable"), "{e}");
}
