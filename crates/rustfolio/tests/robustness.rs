//! Crash corpus (roadmap P0-H1 / 03 S-01 S-02 S-05 S-18): hostile requests against the real
//! server binary. Every request must be answered (or its connection closed) within 2 s and
//! the process must stay alive and keep serving.
//!
//! Runs the `rustfolio` binary built for this test on a scratch copy of `wp_ref`
//! (`rf_test_core_robust*`). `RF_ROBUSTNESS_BIN=/path/to/rustfolio` runs the corpus against
//! another build (e.g. an older one, to see what it did). Skips without the dev MySQL.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(2);

struct Server {
    child: Child,
    port: u16,
    dir: std::path::PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(db: &str) -> Option<Server> {
    if !common::db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    drop(rf_core::testing::test_builder(db));
    let dir = std::env::temp_dir().join(format!("rf-robustness-{db}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = format!(
        "<?php\ndefine('DB_NAME','{db}');define('DB_USER','{u}');define('DB_PASSWORD','{p}');define('DB_HOST','{h}:{port}');\n\
         define('AUTH_KEY','rp-dev-auth_key');define('SECURE_AUTH_KEY','rp-dev-secure_auth_key');\n\
         define('LOGGED_IN_KEY','rp-dev-logged_in_key');define('NONCE_KEY','rp-dev-nonce_key');\n\
         define('AUTH_SALT','rp-dev-auth_salt');define('SECURE_AUTH_SALT','rp-dev-secure_auth_salt');\n\
         define('LOGGED_IN_SALT','rp-dev-logged_in_salt');define('NONCE_SALT','rp-dev-nonce_salt');\n\
         define('DISABLE_WP_CRON', true);define('WP_HTTP_BLOCK_EXTERNAL', true);define('RUSTFOLIO_BRANDING', false);\n\
         $table_prefix = 'wp_';\n",
        u = rf_core::testing::TEST_DB_USER,
        p = rf_core::testing::TEST_DB_PASS,
        h = rf_core::testing::TEST_DB_HOST,
        port = rf_core::testing::TEST_DB_PORT,
    );
    std::fs::write(dir.join("wp-config.php"), cfg).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok()?.port();
    let bin = std::env::var("RF_ROBUSTNESS_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_rustfolio").to_string());
    let child = Command::new(bin)
        .env("RUSTFOLIO_CONFIG", dir.join("wp-config.php"))
        .env("RUSTFOLIO_WEB_ROOT", rf_core::testing::web_root())
        .env("RUSTFOLIO_LISTEN", format!("127.0.0.1:{port}"))
        .env("RUSTFOLIO_HEADER_TIMEOUT", "2")
        .env("RUSTFOLIO_WORKERS", "4")
        .env("RUST_LOG", "error")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let s = Server { child, port, dir };
    for _ in 0..400 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("server did not start");
}

/// Send a raw request (writing from a separate thread, so a server that answers before
/// reading the whole body is not deadlocked) and return the status code (None: the
/// connection was closed without a response) and the time to the answer.
fn send(port: u16, raw: Vec<u8>) -> (Option<u16>, Duration) {
    let t = Instant::now();
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut w = s.try_clone().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = w.write_all(&raw);
    });
    let mut buf = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
    let elapsed = t.elapsed();
    let _ = s.shutdown(std::net::Shutdown::Both);
    let _ = writer.join();
    let head = String::from_utf8_lossy(&buf);
    let status = head.strip_prefix("HTTP/1.1 ").and_then(|r| r.get(..3)).and_then(|c| c.parse().ok());
    (status, elapsed)
}

fn get(path: &str, extra: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:8081\r\nConnection: close\r\n{extra}\r\n").into_bytes()
}

fn post(path: &str, ct: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:8081\r\nConnection: close\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    r.extend_from_slice(body);
    r
}

fn alive(s: &mut Server) {
    assert!(s.child.try_wait().unwrap().is_none(), "server process died");
    let (status, _) = send(s.port, get("/wp-login.php", ""));
    assert_eq!(status, Some(200), "server no longer answers");
}

#[test]
fn crash_corpus() {
    let Some(mut s) = start("rf_test_core_robust") else { return };
    alive(&mut s);
    let deep = format!("a{}=1", "[x]".repeat(10_000));
    let ajax = "/wp-admin/admin-ajax.php";
    let form = "application/x-www-form-urlencoded";
    let boundary = "rfboundary";
    let multipart = {
        let mut b = String::new();
        b.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"a{}\"\r\n\r\n1\r\n", "[x]".repeat(10_000)));
        for i in 0..5000 {
            b.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"f[]\"\r\n\r\n{i}\r\n"));
        }
        b.push_str(&format!("--{boundary}--\r\n"));
        b.into_bytes()
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("query string 10k deep", get(&format!("{ajax}?{deep}"), "")),
        ("query string 10k deep, front controller", get(&format!("/?{deep}"), "")),
        ("form body 10k deep", post(ajax, form, deep.as_bytes())),
        ("cookie 10k deep", get("/wp-login.php", &format!("Cookie: {deep}\r\n"))),
        ("100k a[]= appends (body)", post(ajax, form, "a[]=1&".repeat(100_000).as_bytes())),
        ("100k a[]= appends (query string)", get(&format!("{ajax}?{}", "a[]=1&".repeat(100_000)), "")),
        ("1M variables (body)", post(ajax, form, "a=1&".repeat(1_000_000).as_bytes())),
        ("multipart 10k deep + 5000 fields", post(ajax, &format!("multipart/form-data; boundary={boundary}"), &multipart)),
        ("JSON 10k deep (REST)", post("/wp-json/wp/v2/posts", "application/json", "[".repeat(10_000).as_bytes())),
        ("20 MB body", post("/wp-login.php", form, &vec![b'a'; 20 << 20])),
    ];
    for (name, raw) in cases {
        let (status, took) = send(s.port, raw);
        eprintln!("{name}: {status:?} in {took:?}");
        assert!(took < LIMIT, "{name}: took {took:?}");
        assert!(s.child.try_wait().unwrap().is_none(), "{name}: server process died");
    }
    alive(&mut s);
}

#[test]
fn slow_headers_are_cut_off() {
    let Some(mut s) = start("rf_test_core_robust_slow") else { return };
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    c.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n").unwrap();
    c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let t = Instant::now();
    let mut buf = [0u8; 1024];
    // The server closes (optionally after a 408) once the header timeout (2 s) expires.
    let _ = c.read(&mut buf);
    let took = t.elapsed();
    assert!(took >= Duration::from_millis(1500) && took < Duration::from_secs(5), "closed after {took:?}");
    alive(&mut s);
}
