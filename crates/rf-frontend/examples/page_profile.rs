//! Per-request profile of front-end / REST pages through the full application, in process
//! (no HTTP): wall time, SQL statements per request and an output hash, so a change can be
//! checked to be output-neutral and measured with the same request mix.
//!
//! ```text
//! RUSTFOLIO_WEB_ROOT=<web root> RUSTFOLIO_CONFIG=<web root>/wp-config.php \
//!   cargo run --release -p rf-frontend --example page_profile -- [--host 127.0.0.1:8437] [-n 50] / /hello-world/
//! ```
//! Instruction counts: run the binary under
//! `valgrind --tool=callgrind --toggle-collect='*measured_requests*'` (`-n` requests of each
//! path are inside `measured_requests`, after 3 warm-up requests).
//! Read-only pages only (GET); nothing is written by the requests used in the docs.

use rf_core::{App, Request};
use std::sync::Arc;
use std::time::Instant;

fn request(host: &str, path: &str) -> Request {
    let mut r = Request::get(path);
    r.host = host.to_string();
    r.headers.insert("host".into(), host.to_string());
    r
}

#[inline(never)]
fn measured_requests(app: &Arc<App>, host: &str, path: &str, n: usize) -> (u64, usize) {
    let mut h = 0u64;
    let mut len = 0;
    for _ in 0..n {
        let resp = rustfolio::dispatch::dispatch(app.clone(), request(host, path));
        len = resp.body.len();
        h = fnv(&resp.body);
        std::hint::black_box(&resp);
    }
    (h, len)
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for x in b {
        h ^= *x as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut host = "127.0.0.1:8437".to_string();
    let mut n = 50usize;
    let mut dump: Option<String> = None;
    let mut paths = Vec::new();
    while !args.is_empty() {
        let a = args.remove(0);
        match a.as_str() {
            "--host" => host = args.remove(0),
            "-n" => n = args.remove(0).parse().expect("-n <count>"),
            "--dump" => dump = Some(args.remove(0)),
            _ => paths.push(a),
        }
    }
    if paths.is_empty() {
        paths.push("/".into());
    }
    let app = rustfolio::boot::boot().expect("boot");
    for path in &paths {
        for _ in 0..3 {
            let _ = rustfolio::dispatch::dispatch(app.clone(), request(&host, path));
        }
        let q0 = app.db().num_queries();
        let resp = rustfolio::dispatch::dispatch(app.clone(), request(&host, path));
        let queries = app.db().num_queries() - q0;
        if let Some(dir) = &dump {
            let name = path.replace(['/', '?', '&', '='], "_");
            let _ = std::fs::write(format!("{dir}/{name}.body"), &resp.body);
        }
        let t = Instant::now();
        let (h, len) = measured_requests(&app, &host, path, n);
        let per = t.elapsed().as_secs_f64() * 1e3 / n as f64;
        println!("{path:<40} status {} bytes {len:>7} hash {h:016x} queries {queries:>3} {per:>8.3} ms/req", resp.status);
    }
}
