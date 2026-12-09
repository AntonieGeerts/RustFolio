//! Developer probe: compare arbitrary requests given in RF_PROBE (one per line:
//! `[admin ][METHOD ]path[ JSON-body]`); options to set before boot in RF_PROBE_OPTIONS
//! (`name=value` lines).
mod common;
use common::*;

#[test]
fn probe() {
    let Ok(spec) = std::env::var("RF_PROBE") else { return };
    // Optional setup: `name=value` options (one per line) set before boot.
    let opts = std::env::var("RF_PROBE_OPTIONS").unwrap_or_default();
    let opts: Vec<(&str, &str)> = opts.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| l.split_once('=').expect("name=value")).collect();
    let Some(env) = env_with("rf_test_rrs_probe", &opts) else { return };
    let mut reqs = Vec::new();
    for line in spec.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut rest = line;
        let mut admin = false;
        if let Some(r) = rest.strip_prefix("admin ") {
            admin = true;
            rest = r;
        }
        let mut method = "GET";
        for m in ["POST ", "PUT ", "PATCH ", "DELETE ", "GET ", "OPTIONS "] {
            if let Some(r) = rest.strip_prefix(m) {
                method = m.trim();
                rest = r;
            }
        }
        let (path, body) = match rest.split_once(' ') {
            Some((p, b)) => (p, b),
            None => (rest, ""),
        };
        let mut r = Req::get(path).method(method);
        if !body.is_empty() {
            r = r.json(body);
        }
        if admin {
            r = r.admin();
        }
        reqs.push(r);
    }
    let mut out = String::new();
    for r in &reqs {
        let (p, x) = env.both(r);
        if std::env::var("RF_PROBE_SHOW").is_ok() {
            out.push_str(&format!("=== {} {}\n--- php {}\n{}\n--- rust {}\n{}\n", r.method, r.path, p.status, p.body.chars().take(3000).collect::<String>(), x.status, x.body.chars().take(3000).collect::<String>()));
        }
        match diff_res(r, &p, &x) {
            Some(d) => out.push_str(&format!("DIFF {d}\n\n")),
            None => out.push_str(&format!("SAME {} {}{}\n", r.method, r.path, if r.admin { " (admin)" } else { "" })),
        }
    }
    std::fs::write(std::env::temp_dir().join("rf-rest-site-probe.txt"), &out).unwrap();
    println!("{out}");
}

/// Developer dump: write PHP's responses for the paths in RF_DUMP (one per line, optional
/// `admin ` prefix) to `$TMPDIR/rf-rest-site-dump-<n>.json`.
#[test]
fn dump_php() {
    let Ok(spec) = std::env::var("RF_DUMP") else { return };
    let Some(env) = env("rf_test_rrs_dump") else { return };
    for (i, line) in spec.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
        let (admin, path) = match line.strip_prefix("admin ") {
            Some(p) => (true, p),
            None => (false, line),
        };
        let mut r = Req::get(path);
        if admin {
            r = r.admin();
        }
        let p = env.php_request(&r);
        std::fs::write(std::env::temp_dir().join(format!("rf-rest-site-dump-{i}.json")), &p.body).unwrap();
    }
}
