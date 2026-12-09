//! The REST index (`/`, `?context=help`, namespace indexes) is identical to PHP's: same
//! namespaces, same 133 routes, same endpoint args and (help context) schemas.

mod common;

use common::*;
use rf_core::Value;

fn route_diffs(env: &Env, path: &str, admin: bool) -> Vec<String> {
    let mut r = Req::get(path);
    if admin {
        r = r.admin();
    }
    let (p, x) = env.both(&r);
    let mut out = Vec::new();
    if p.status != x.status {
        out.push(format!("{path}: status php {} rust {}", p.status, x.status));
        return out;
    }
    let mut pv = p.json();
    let mut xv = x.json();
    let pr = pv.as_object_mut().and_then(|o| o.remove("routes")).unwrap_or(Value::Null);
    let xr = xv.as_object_mut().and_then(|o| o.remove("routes")).unwrap_or(Value::Null);
    let (a, b) = (serde_json::to_string_pretty(&pv).unwrap(), serde_json::to_string_pretty(&xv).unwrap());
    if a != b {
        out.push(format!("{path}: index without routes differs\n{}", first_line_diff(&a, &b)));
    }
    let (Some(pr), Some(xr)) = (pr.as_object(), xr.as_object()) else {
        return out;
    };
    let pk: Vec<&String> = pr.keys().collect();
    let xk: Vec<&String> = xr.keys().collect();
    let missing: Vec<&&String> = pk.iter().filter(|k| !xr.contains_key(**k)).collect();
    let extra: Vec<&&String> = xk.iter().filter(|k| !pr.contains_key(**k)).collect();
    if !missing.is_empty() {
        out.push(format!("{path}: {} routes missing in rust: {missing:?}", missing.len()));
    }
    if !extra.is_empty() {
        out.push(format!("{path}: extra routes in rust: {extra:?}"));
    }
    for (k, v) in pr {
        if let Some(xv) = xr.get(k) {
            let (a, b) = (serde_json::to_string_pretty(v).unwrap(), serde_json::to_string_pretty(xv).unwrap());
            if a != b {
                out.push(format!("{path}: route {k} differs\n{}", first_line_diff(&a, &b)));
            }
        }
    }
    if missing.is_empty() && extra.is_empty() && pk != xk {
        out.push(format!("{path}: route order differs\nphp: {pk:?}\nrust: {xk:?}"));
    }
    if out.is_empty() && normalize(&p.body) != normalize(&x.body) {
        out.push(format!("{path}: raw bytes differ\n{}", first_char_diff(&p.body, &x.body)));
    }
    out
}

#[test]
fn rest_index_identical() {
    let Some(env) = env("rf_test_rrs_index") else { return };
    let mut all = Vec::new();
    for (path, admin) in [
        ("/?rest_route=/", false),
        ("/?rest_route=/&context=help", false),
        ("/?rest_route=/&context=help", true),
        ("/?rest_route=/wp/v2", false),
        ("/?rest_route=/wp-site-health/v1", false),
        ("/?rest_route=/wp-block-editor/v1", true),
        ("/?rest_route=/wp-abilities/v1&context=help", true),
    ] {
        all.extend(route_diffs(&env, path, admin));
    }
    if !all.is_empty() {
        let n = all.len();
        let text = all.join("\n\n");
        let _ = std::fs::write(std::env::temp_dir().join("rf-rest-site-index-diff.txt"), &text);
        panic!("{n} differences:\n{}", text.chars().take(30000).collect::<String>());
    }
}
