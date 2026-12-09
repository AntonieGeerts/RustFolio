//! Differential tests: site-editor.php (old-URL redirects, the editor page for the site and
//! for a page, invalid post types, the 403 without `edit_theme_options`).
//!
//! What the test build cannot produce is normalized away on both sides: the preloaded
//! responses of routes owned by rf-rest-site (templates, template parts, themes, global
//! styles, pattern categories, and the navigation posts whose rendered content needs the
//! block library), the block variations computed by the block library's
//! `variation_callback`s, and rf-media's AVIF support flag in `_wpPluploadSettings`.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;
use serde_json::Value;

const PRELOAD: &str = "wp.apiFetch.use( wp.apiFetch.createPreloadingMiddleware( ";
const DEFINITIONS: &str = "wp.blocks.unstable__bootstrapServerSideBlockDefinitions(";

fn served_elsewhere(path: &str) -> bool {
    ["/wp/v2/templates", "/wp/v2/template-parts", "/wp/v2/themes", "/wp/v2/global-styles", "/wp/v2/block-patterns", "/wp/v2/navigation?"]
        .iter()
        .any(|p| path.starts_with(p))
}

fn norm_line(line: &str) -> String {
    if let Some(json) = line.strip_prefix(PRELOAD).and_then(|l| l.strip_suffix(" ) );")) {
        let mut v: Value = serde_json::from_str(json).expect("preload json");
        if let Some(o) = v.as_object_mut() {
            o.retain(|k, _| !served_elsewhere(k));
            if let Some(opts) = o.get_mut("OPTIONS").and_then(Value::as_object_mut) {
                opts.retain(|k, _| !served_elsewhere(k));
            }
            // The excerpt length of REST requests comes from the block library
            // (`core/post-excerpt` sets 100 words).
            for entry in o.values_mut() {
                if let Some(body) = entry.get_mut("body").and_then(Value::as_object_mut) {
                    body.shift_remove("excerpt");
                }
            }
        }
        return format!("{PRELOAD}{v} ) );");
    }
    if let Some(json) = line.strip_prefix(DEFINITIONS).and_then(|l| l.strip_suffix(");")) {
        let mut v: Value = serde_json::from_str(json).expect("definitions json");
        for b in ["core/navigation-link", "core/post-terms", "core/template-part"] {
            if let Some(o) = v.get_mut(b).and_then(Value::as_object_mut) {
                o.shift_remove("variations");
            }
        }
        return format!("{DEFINITIONS}{v});");
    }
    line.replace("\"avif_upload_error\":true,", "")
}

fn norm(s: &str) -> String {
    normalize(s).split('\n').map(norm_line).collect::<Vec<_>>().join("\n")
}

fn step(p: &Pair, cookies: &indexmap::IndexMap<String, String>, query: &str, what: &str) {
    let r = Req::get("wp-admin/site-editor.php", query, cookies);
    let rs = rust(&p.rs, &r);
    let Some(ph) = php(&p.php_db, &r) else { return };
    assert_eq!(rs.status, ph.status, "{what}: status");
    assert_eq!(rs.redirect, ph.redirect, "{what}: redirect");
    assert_same(what, &norm(&rs.body), &norm(&ph.body));
}

#[test]
fn site_editor() {
    let Some(p) = pair("rf_test_adminsite_siteeditor", 1) else { return };
    if !php_available() {
        return;
    }
    let c = p.cookies.clone();
    let cases: &[(&str, &str)] = &[
        ("se-root", "p=/"),
        ("se-no-query", ""),
        ("se-page", "p=/page/2"),
        ("se-post-id", "p=/page&postId=2"),
        ("se-invalid-post-type", "p=/&postType=nope"),
        ("se-redirect-page", "postType=page"),
        ("se-redirect-page-id", "postType=page&postId=2&canvas=edit"),
        ("se-redirect-template", "postType=wp_template&postId=twentytwentyfive%2F%2Fhome&canvas=edit"),
        ("se-redirect-template-list", "postType=wp_template"),
        ("se-redirect-part", "postType=wp_template_part"),
        ("se-redirect-part-id", "postType=wp_template_part&postId=twentytwentyfive%2F%2Fheader&canvas=edit"),
        ("se-redirect-navigation", "postType=wp_navigation"),
        ("se-redirect-navigation-id", "postType=wp_navigation&postId=4"),
        ("se-redirect-pattern", "postType=wp_block"),
        ("se-redirect-styles", "path=/wp_global_styles"),
        ("se-redirect-old-parts", "path=/wp_template_part/all"),
        ("se-redirect-old-patterns", "path=/patterns"),
        ("se-redirect-other", "foo=bar"),
    ];
    for (what, q) in cases {
        step(&p, &c, q, what);
    }
    let anon = indexmap::IndexMap::new();
    step(&p, &anon, "p=/", "se-anon");

    // An editor lacks `edit_theme_options`.
    let ids = seed_users(&p.rs, 3);
    assert_eq!(ids, seed_users(&p.ph, 3));
    let editor = ids[2];
    let hash = sql_col(&p.rs, &format!("SELECT user_pass FROM wp_users WHERE ID = {editor}"));
    let ctx = rf_core::Ctx::new(p.ph.clone(), rf_core::Request::get("/"));
    ctx.db().query("UPDATE wp_users SET user_pass = ? WHERE ID = ?", (hash[0].clone(), editor)).expect("copy hash");
    let ec = login_cookies(&p.rs, editor);
    copy_sessions(&p.rs, &p.ph, editor);
    step(&p, &ec, "p=/", "se-editor");
}
