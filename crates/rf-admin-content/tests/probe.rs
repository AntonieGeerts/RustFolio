//! Developer probe: `PROBE='wp-admin/edit.php?x=y' cargo test -p rf-admin-content --test probe -- --ignored --nocapture`
//! writes the Rust and PHP responses to `$PROBE_DIR` (default /tmp/rf-admin-content-probe).

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;
use common::*;

#[test]
#[ignore]
fn probe() {
    let Ok(spec) = std::env::var("PROBE") else { return };
    let db = std::env::var("PROBE_DB").unwrap_or_else(|_| "rf_test_adminc_probe".into());
    let dir = std::env::var("PROBE_DIR").unwrap_or_else(|_| "/tmp/rf-admin-content-probe".into());
    std::fs::create_dir_all(&dir).unwrap();
    let Some(app) = (if std::env::var("PROBE_CMP").is_ok() { app_cmp(&db) } else { app(&db) }) else { return };
    let user: u64 = std::env::var("PROBE_USER").ok().and_then(|u| u.parse().ok()).unwrap_or(1);
    let cookies = login_cookies(&app, user);
    for (i, one) in spec.split(' ').enumerate() {
        let (script, query) = one.split_once('?').unwrap_or((one, ""));
        let post = std::env::var("PROBE_POST").unwrap_or_default();
        let r = if post.is_empty() { Req::get(script, query, &cookies) } else { Req::post(script, query, &post, &cookies) };
        let ph = php(&db, &r);
        let rs = rust(&app, &r);
        let name = format!("{i}");
        std::fs::write(format!("{dir}/{name}.rust.html"), normalize(&rs.body)).unwrap();
        println!("rust: status {} redirect {:?} len {}", rs.status, rs.redirect, rs.body.len());
        if let Some(ph) = ph {
            std::fs::write(format!("{dir}/{name}.php.html"), normalize(&ph.body)).unwrap();
            println!("php:  status {} redirect {:?} len {}", ph.status, ph.redirect, ph.body.len());
        }
    }
}
