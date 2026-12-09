//! Generated rewrite rules compared with real WordPress for several permalink structures
//! and category / tag bases (full arrays, same order).

mod common;

use common::*;
use rf_core::Value;

fn compare(db: &str, structure: &str, cat_base: &str, tag_base: &str) {
    if !available() {
        return;
    }
    let sql = vec![
        set_option("permalink_structure", structure),
        set_option("category_base", cat_base),
        set_option("tag_base", tag_base),
        set_option("rewrite_rules", ""),
    ];
    let app = app(db, &sql);
    let ctx = ctx(&app, "/");
    let rust = rf_rewrite::state::update_wp_rewrite(&ctx, |r| {
        r.matches = "matches".into();
        r.rewrite_rules(&ctx)
    });
    let php_rules = php_json(
        db,
        "global $wp_rewrite; $wp_rewrite->matches = 'matches'; $r = $wp_rewrite->rewrite_rules(); \
         echo \"\\n\", json_encode( (object) $r );",
    );
    let php_pairs: Vec<(String, String)> = match php_rules {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, v.as_str().unwrap_or("").to_string())).collect(),
        other => panic!("unexpected PHP output {other}"),
    };
    let rust_pairs: Vec<(String, String)> = rust.into_iter().collect();
    for (i, (a, b)) in php_pairs.iter().zip(rust_pairs.iter()).enumerate() {
        assert_eq!(a, b, "{structure}: rule #{i} differs");
    }
    assert_eq!(php_pairs.len(), rust_pairs.len(), "{structure}: rule count differs");
    if !structure.is_empty() {
        assert!(php_pairs.len() > 60, "{structure}: suspiciously few rules ({})", php_pairs.len());
    }
    eprintln!("{structure}: {} rules identical", php_pairs.len());

    // The .htaccess block.
    let rust_ht = rf_rewrite::state::update_wp_rewrite(&ctx, |r| r.mod_rewrite_rules(&ctx));
    let php_ht = php(db, "global $wp_rewrite; echo \"\\n#BEGIN\\n\", $wp_rewrite->mod_rewrite_rules();");
    let php_ht = php_ht.split("#BEGIN\n").nth(1).unwrap_or("").to_string();
    assert_eq!(php_ht, rust_ht, "{structure}: mod_rewrite_rules differ");

    // Extra permastructs and query vars.
    let rust_ps: Vec<String> = rf_rewrite::state::wp_rewrite(&ctx)
        .extra_permastructs
        .iter()
        .map(|(k, p)| format!("{k}={}|{}", p.struct_, p.ep_mask))
        .collect();
    let php_ps = php_json(
        db,
        "global $wp_rewrite; $o = array(); foreach ( $wp_rewrite->extra_permastructs as $k => $p ) { $o[] = $k . '=' . $p['struct'] . '|' . $p['ep_mask']; } echo \"\\n\", json_encode( $o );",
    );
    assert_eq!(serde_json::json!(rust_ps), php_ps, "{structure}: extra permastructs differ");
    let rust_qv = rf_rewrite::state::wp(&ctx).public_query_vars;
    let php_qv = php_json(db, "global $wp; echo \"\\n\", json_encode( $wp->public_query_vars );");
    assert_eq!(serde_json::json!(rust_qv), php_qv, "{structure}: public query vars differ");
}

#[test]
fn rules_plain() {
    compare("rf_test_rewrite_rules_plain", "", "", "");
}

#[test]
fn rules_postname() {
    compare("rf_test_rewrite_rules_postname", "/%postname%/", "", "");
}

#[test]
fn rules_date_postname() {
    compare("rf_test_rewrite_rules_date", "/%year%/%monthnum%/%day%/%postname%/", "", "");
}

#[test]
fn rules_index_pathinfo() {
    compare("rf_test_rewrite_rules_index", "/index.php/%postname%/", "", "");
}

#[test]
fn rules_archives_id() {
    compare("rf_test_rewrite_rules_archives", "/archives/%post_id%", "", "");
}

#[test]
fn rules_category_custom_bases() {
    compare("rf_test_rewrite_rules_catbase", "/%category%/%postname%/", "topics", "labels");
}

#[test]
fn rules_author_time() {
    compare("rf_test_rewrite_rules_author", "/%author%/%hour%/%minute%/%second%/%postname%.html", "/cats/", "tags-x");
}

#[test]
fn wp_rewrite_rules_cached_in_option() {
    if !available() {
        return;
    }
    let db = "rf_test_rewrite_rules_option";
    let app = app(db, &[set_option("permalink_structure", "/%postname%/"), set_option("rewrite_rules", "")]);
    let ctx = ctx(&app, "/");
    let rules = rf_rewrite::api::wp_rewrite_rules(&ctx);
    assert!(rules.contains_key("([^/]+)(?:/([0-9]+))?/?$"));
    // Stored once `wp_loaded` ran (deferred otherwise, like WP_Rewrite::flush_rules()).
    rf_core::hooks::do_action(&ctx, "wp_loaded", &[]);
    let stored = rf_core::options::get_option(&ctx, "rewrite_rules");
    assert_eq!(rf_rewrite::util::rules_from_value(&stored), rules, "rules stored by the deferred flush");
}

/// `.htaccess` / `web.config` text for a subdirectory install (home and siteurl differ),
/// with verbose page rules and an external rule.
#[test]
fn server_rules_subdirectory() {
    if !available() {
        return;
    }
    let db = "rf_test_rewrite_rules_server";
    let app = app(
        db,
        &[
            set_option("permalink_structure", "/%category%/%postname%/"),
            set_option("rewrite_rules", ""),
            set_option("home", "http://127.0.0.1:8081/blog"),
            set_option("siteurl", "http://127.0.0.1:8081/blog/wp"),
        ],
    );
    let ctx = ctx(&app, "/");
    rf_rewrite::api::add_rewrite_rule(&ctx, "^go/(.+?)/?$", "redirect.php?to=$1", "top");
    let rust = rf_rewrite::state::update_wp_rewrite(&ctx, |r| {
        format!(
            "{}#IIS\n{}#IIS2\n{}",
            r.mod_rewrite_rules(&ctx),
            r.iis7_url_rewrite_rules(&ctx, true),
            r.iis7_url_rewrite_rules(&ctx, false)
        )
    });
    let php = php(
        db,
        "global $wp_rewrite; add_rewrite_rule( '^go/(.+?)/?$', 'redirect.php?to=$1', 'top' ); \
         echo \"\\n#BEGIN\\n\", $wp_rewrite->mod_rewrite_rules(), \"#IIS\\n\", $wp_rewrite->iis7_url_rewrite_rules( true ), \"#IIS2\\n\", $wp_rewrite->iis7_url_rewrite_rules();",
    );
    let php = php.split("#BEGIN\n").nth(1).unwrap_or("").to_string();
    assert!(php.contains("RewriteRule ^^go/(.+)/?$ /blog/redirect.php?to=$1 [QSA,L]"), "{php}");
    assert_eq!(php, rust);
}

