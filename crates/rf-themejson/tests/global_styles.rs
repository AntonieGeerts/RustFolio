//! Byte-for-byte comparisons against output captured from the PHP reference
//! (`tests/fixtures/*`, produced with `/var/www/wprust/reference/wp-php`).

use rf_core::{Ctx, Value};
use rf_themejson::arr::to_php_json;
use rf_themejson::blocks::{register_block_style, style_props};
use rf_themejson::theme_env::{ThemeEnv, set_theme_env};
use rf_themejson::{GlobalContext, global_styles, theme_json};
use std::path::PathBuf;
use std::sync::Arc;

fn fixture(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn normalize_hosts(s: &str) -> String {
    s.replace("127.0.0.1:8082", "HOST")
        .replace("127.0.0.1:8081", "HOST")
        .replace("localhost:8081", "HOST")
}

fn app() -> Arc<rf_core::App> {
    static APP: std::sync::OnceLock<Arc<rf_core::App>> = std::sync::OnceLock::new();
    APP.get_or_init(|| {
        let mut b = rf_core::testing::test_builder("rf_test_themejson_gs");
        rf_themejson::register(&mut b);
        b.build()
    })
    .clone()
}

/// A fresh request context with `theme` active and the block styles its functions.php
/// registers.
fn ctx_for(theme: &str) -> Ctx {
    let app = app();
    let ctx = Ctx::cli(app);
    let env = ThemeEnv::from_dirs(&ctx, &ctx.cfg().themes_dir(), theme, theme);
    set_theme_env(&ctx, env);
    let styles: &[(&str, &str, &str)] = match theme {
        "twentytwentyfive" => &[("core/list", "checkmark-list", "Checkmark")],
        "twentytwentyfour" => &[
            ("core/details", "arrow-icon-details", "Arrow icon"),
            ("core/post-terms", "pill", "Pill"),
            ("core/list", "checkmark-list", "Checkmark"),
            ("core/navigation-link", "arrow-link", "With arrow"),
            ("core/heading", "asterisk", "With asterisk"),
        ],
        _ => &[],
    };
    for (block, name, label) in styles {
        register_block_style(&ctx, block, style_props(name, label));
    }
    ctx
}

const THEMES: &[&str] = &["twentytwentyfive", "twentytwentyfour", "twentytwentythree"];

fn first_diff(a: &str, b: &str) -> String {
    let pos = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let start = pos.saturating_sub(200);
    format!(
        "first difference at byte {pos} (len {} vs {})\n  rust: {}\n  php:  {}",
        a.len(),
        b.len(),
        &a[start.min(a.len())..(pos + 200).min(a.len())],
        &b[start.min(b.len())..(pos + 200).min(b.len())]
    )
}

#[test]
fn blocks_metadata_matches_php() {
    let ctx = ctx_for("twentytwentyfive");
    let meta = theme_json::get_blocks_metadata(&ctx);
    let ours = serde_json::to_string(&to_php_json(&meta)).unwrap();
    let theirs: Value =
        serde_json::from_str(&fixture("blocks-metadata-twentytwentyfive.json")).unwrap();
    let theirs = serde_json::to_string(&theirs).unwrap();
    assert!(ours == theirs, "{}", first_diff(&ours, &theirs));
}

#[test]
fn global_settings_match_php() {
    for theme in THEMES {
        let ctx = ctx_for(theme);
        let settings = global_styles::wp_get_global_settings(&ctx, &[], &GlobalContext::default());
        let ours = normalize_hosts(&serde_json::to_string(&to_php_json(&settings)).unwrap());
        let theirs: Value =
            serde_json::from_str(&fixture(&format!("settings-{theme}.json"))).unwrap();
        let theirs = normalize_hosts(&serde_json::to_string(&theirs).unwrap());
        assert!(ours == theirs, "{theme}: {}", first_diff(&ours, &theirs));
    }
}

#[test]
fn global_stylesheet_matches_php() {
    for theme in THEMES {
        let ctx = ctx_for(theme);
        let ours = normalize_hosts(&global_styles::wp_get_global_stylesheet(&ctx, &[]));
        let theirs = normalize_hosts(fixture(&format!("gs-{theme}.css")).trim_end_matches('\n'));
        assert!(theirs.len() > 10_000, "fixture too small");
        assert!(ours == theirs, "{theme}: {}", first_diff(&ours, &theirs));
        eprintln!("{theme}: {} bytes identical", ours.len());
    }
}

#[test]
fn global_stylesheet_without_block_nodes_matches_php() {
    for theme in THEMES {
        let ctx = ctx_for(theme);
        global_styles::add_filter_out_block_nodes(&ctx);
        let ours = normalize_hosts(&global_styles::wp_get_global_stylesheet(&ctx, &[]));
        let theirs =
            normalize_hosts(fixture(&format!("gs-noblocks-{theme}.css")).trim_end_matches('\n'));
        assert!(ours == theirs, "{theme}: {}", first_diff(&ours, &theirs));
    }
}

/// `wp_get_global_settings_rc()` shares one copy of the cached settings per request and
/// agrees with `wp_get_global_settings()`; invalidating the theme.json caches (or switching
/// the theme) is seen by the next call.
#[test]
fn global_settings_rc_is_shared_and_invalidated() {
    let ctx = ctx_for("twentytwentyfive");
    let dflt = GlobalContext::default();
    let a = global_styles::wp_get_global_settings_rc(&ctx, &dflt);
    let b = global_styles::wp_get_global_settings_rc(&ctx, &dflt);
    assert!(std::rc::Rc::ptr_eq(&a, &b), "one shared copy per request");
    assert_eq!(*a, global_styles::wp_get_global_settings(&ctx, &[], &dflt));
    assert_eq!(
        global_styles::wp_get_global_settings(&ctx, &["layout", "contentSize"], &dflt),
        a["layout"]["contentSize"]
    );
    // A missing path returns the whole tree (`_wp_array_get()` default), like before.
    assert_eq!(global_styles::wp_get_global_settings(&ctx, &["nope"], &dflt), *a);
    // `base` (theme origin) is memoized separately.
    let base = GlobalContext { origin: Some("base".into()), ..Default::default() };
    let t = global_styles::wp_get_global_settings_rc(&ctx, &base);
    assert!(!std::rc::Rc::ptr_eq(&a, &t));
    assert!(std::rc::Rc::ptr_eq(&t, &global_styles::wp_get_global_settings_rc(&ctx, &base)));

    global_styles::wp_clean_theme_json_cache(&ctx);
    let c = global_styles::wp_get_global_settings_rc(&ctx, &dflt);
    assert!(!std::rc::Rc::ptr_eq(&a, &c), "recomputed after wp_clean_theme_json_cache()");
    assert_eq!(*a, *c);

    // Another theme in the same request (switch_theme() cleans the caches).
    let env = ThemeEnv::from_dirs(&ctx, &ctx.cfg().themes_dir(), "twentytwentyfour", "twentytwentyfour");
    set_theme_env(&ctx, env);
    global_styles::wp_clean_theme_json_cache(&ctx);
    let d = global_styles::wp_get_global_settings_rc(&ctx, &dflt);
    assert_ne!(*d, *a);
    assert_eq!(*d, global_styles::wp_get_global_settings(&ctx, &[], &dflt));
}
