//! Wave-2 behaviour of rf-assets, checked against the reference PHP WordPress 7.1.5.
//!
//! Expected strings were captured with `/var/www/wprust/reference/wp-php` (the PHP snippet
//! is quoted above each one).

use indexmap::IndexMap;
use rf_assets::{env, loader, resource_hints, scripts, style_engine, styles};
use rf_core::http::Request;
use rf_core::{App, Ctx, Value, json};
use std::sync::Arc;

fn offline() -> Arc<App> {
    let mut b = rf_core::testing::offline_builder();
    rf_assets::register(&mut b);
    b.build()
}

fn ctx_on(app: &Arc<App>, path: &str) -> Ctx {
    let mut req = Request::get(path);
    req.host = "127.0.0.1".into();
    Ctx::new(app.clone(), req)
}

/// PHP: `remove_all_actions("wp_footer"); remove_all_actions("wp_head");
/// wp_enqueue_block_support_styles(".a{color:red}"); wp_enqueue_block_support_styles(".a{color:red}");
/// wp_enqueue_block_support_styles(".b{x:y}", 5); ob_start(); do_action(wp_is_block_theme() ? "wp_head" : "wp_footer");`
#[test]
fn block_support_styles_are_not_deduplicated() {
    let app = rf_core::testing::offline_app();
    let ctx = ctx_on(&app, "/");
    loader::wp_enqueue_block_support_styles(&ctx, ".a{color:red}", 10);
    loader::wp_enqueue_block_support_styles(&ctx, ".a{color:red}", 10);
    loader::wp_enqueue_block_support_styles(&ctx, ".b{x:y}", 5);
    let out = ctx.capture(|| rf_core::hooks::do_action(&ctx, "wp_footer", &[]));
    assert_eq!(out, "<style>.b{x:y}</style>\n<style>.a{color:red}</style>\n<style>.a{color:red}</style>\n");
}

/// PHP (`$_SERVER["SERVER_NAME"]` = `127.0.0.1`):
/// ```php
/// add_filter("wp_resource_hints", function($u,$t){
///   if($t==="preconnect"){ $u[]="https://fonts.gstatic.com/x"; $u[]=array("href"=>"https://fonts.gstatic.com","crossorigin");
///                          $u[]="ftp://bad.example"; $u[]="https://fonts.gstatic.com/x"; }
///   if($t==="prefetch"){ $u[]=array("href"=>"https://a.example/p?x=1&y=2","as"=>"document","pr"=>0.5,"bogus"=>"z"); $u[]=array("nohref"=>1); }
///   if($t==="dns-prefetch"){ $u[]="//cdn.example.com/lib.js"; $u[]="https://ext.example.org/b"; }
///   return $u; },10,2);
/// wp_enqueue_style("rfext","https://ext.example.org/a.css"); wp_enqueue_script("rfext2","http://localhost/x.js");
/// wp_enqueue_script("rfext3","https://js.example.net/x.js"); wp_resource_hints();
/// ```
#[test]
fn resource_hints_match_php() {
    let app = offline();
    let ctx = ctx_on(&app, "/");
    rf_core::hooks::add_filter(&ctx, "wp_resource_hints", "rf-test", 10, |_, urls, args| {
        let Value::Array(mut u) = urls else { return urls };
        match args.first().and_then(|v| v.as_str()) {
            Some("preconnect") => {
                u.push(json!("https://fonts.gstatic.com/x"));
                u.push(json!({"href": "https://fonts.gstatic.com", "0": "crossorigin"}));
                u.push(json!("ftp://bad.example"));
                u.push(json!("https://fonts.gstatic.com/x"));
            }
            Some("prefetch") => {
                u.push(json!({"href": "https://a.example/p?x=1&y=2", "as": "document", "pr": 0.5, "bogus": "z"}));
                u.push(json!({"nohref": 1}));
            }
            Some("dns-prefetch") => {
                u.push(json!("//cdn.example.com/lib.js"));
                u.push(json!("https://ext.example.org/b"));
            }
            _ => {}
        }
        Value::Array(u)
    });
    styles::wp_enqueue_style(&ctx, "rfext", "https://ext.example.org/a.css", &[], Value::Bool(false), "all");
    let args = scripts::ScriptArgs::default();
    scripts::wp_enqueue_script(&ctx, "rfext2", "http://localhost/x.js", &[], Value::Bool(false), args.clone());
    scripts::wp_enqueue_script(&ctx, "rfext3", "https://js.example.net/x.js", &[], Value::Bool(false), args);
    let out = ctx.capture(|| resource_hints::wp_resource_hints(&ctx));
    assert_eq!(
        out,
        "<link rel='dns-prefetch' href='//localhost' />\n<link rel='dns-prefetch' href='//js.example.net' />\n<link rel='dns-prefetch' href='//ext.example.org' />\n<link rel='dns-prefetch' href='//cdn.example.com' />\n<link rel='preconnect' href='https://fonts.gstatic.com' />\n<link href='https://a.example/p?x=1&#038;y=2' as='document' pr='0.5' rel='prefetch' />\n"
    );
    // Hooked like default-filters.php.
    let ids = ctx.hooks.borrow().callback_ids("wp_head");
    assert!(ids.contains(&("wp_resource_hints".to_string(), 2)), "{ids:?}");
    assert!(ctx.hooks.borrow().callback_ids("login_head").contains(&("wp_resource_hints".to_string(), 8)));
    assert!(ctx.hooks.borrow().callback_ids("admin_print_styles").contains(&("wp_resource_hints".to_string(), 1)));
}

/// PHP: `WP_Style_Engine::store_css_rule("rf-x", ".a", array("color"=>"red"));
/// WP_Style_Engine::store_css_rule("rf-x", ".b", array("margin"=>"0","color"=>"blue"), "@media (min-width:1px)");
/// WP_Style_Engine::store_css_rule("rf-x", ".a", array("padding"=>"1px"));
/// [wp_style_engine_get_stylesheet_from_context("rf-x", array("prettify"=>false)), array_keys(WP_Style_Engine_CSS_Rules_Store::get_stores())]`
#[test]
fn one_style_engine_store_shared_with_rf_themejson() {
    let app = rf_core::testing::offline_app();
    let ctx = ctx_on(&app, "/");
    // Half through rf-assets' API, half through rf-themejson's: one store.
    style_engine::store_css_rule(&ctx, "rf-x", ".a", &style_engine::CssDeclarations::new(&[("color", "red")]), "");
    let mut decls = IndexMap::new();
    decls.insert("margin".to_string(), json!("0"));
    decls.insert("color".to_string(), json!("blue"));
    rf_themejson::style_engine::store_css_rule(&ctx, "rf-x", ".b", &decls, "@media (min-width:1px)");
    style_engine::store_css_rule(&ctx, "rf-x", ".a", &style_engine::CssDeclarations::new(&[("padding", "1px")]), "");
    let expected = ".a{color:red;padding:1px;}@media (min-width:1px){.b{margin:0;color:blue;}}";
    let opts = style_engine::StyleEngineOptions { prettify: Some(false), ..Default::default() };
    assert_eq!(style_engine::wp_style_engine_get_stylesheet_from_context(&ctx, "rf-x", &opts), expected);
    let tj_opts = rf_themejson::style_engine::StylesheetOptions { prettify: Some(false), ..Default::default() };
    assert_eq!(rf_themejson::style_engine::wp_style_engine_get_stylesheet_from_context(&ctx, "rf-x", &tj_opts), expected);
    assert_eq!(style_engine::get_store_names(&ctx), vec!["rf-x".to_string()]);
    assert_eq!(style_engine::get_store_rules(&ctx, "rf-x").len(), 2);
    style_engine::remove_all_stores(&ctx);
    assert!(rf_themejson::style_engine::get_store_names(&ctx).is_empty());
}

/// The deprecated `style_engine_stores` mirror is ignored (no double counting).
#[test]
fn style_engine_stores_provider_is_ignored() {
    let mut b = rf_core::testing::offline_builder();
    env::providers_mut(&mut b).style_engine_stores = Some(Arc::new(|_| {
        vec![("rf-y".into(), vec![env::ExternalCssRule { selector: ".z".into(), rules_group: String::new(), declarations: vec![("color".into(), "red".into(), false)] }])]
    }));
    let app = b.build();
    let ctx = ctx_on(&app, "/");
    assert!(style_engine::get_store_names(&ctx).is_empty());
}

/// Block styles come from rf-blocks' request registry when no provider is installed, so a
/// style registered during the request is seen (PHP: one `WP_Block_Styles_Registry`).
#[test]
fn block_styles_default_to_rf_blocks_request_registry() {
    let app = rf_core::testing::offline_app();
    let ctx = ctx_on(&app, "/");
    assert!(env::block_styles(&ctx).is_empty());
    rf_blocks::register_block_style_at_request(
        &ctx,
        &["core/list"],
        &json!({"name": "checkmark-list", "label": "Checkmark", "inline_style": "ul.is-style-checkmark-list{}"}),
    );
    let styles = env::block_styles(&ctx);
    assert_eq!(styles.len(), 1);
    assert_eq!(styles[0].0, "core/list");
    assert_eq!(styles[0].1[0].name, "checkmark-list");
    assert_eq!(styles[0].1[0].inline_style.as_deref(), Some("ul.is-style-checkmark-list{}"));
}

#[test]
fn block_editor_screen_setter_and_provider() {
    let mut b = rf_core::testing::offline_builder();
    env::providers_mut(&mut b).block_editor_screen = Some(Arc::new(|_| true));
    let app = b.build();
    let ctx = ctx_on(&app, "/wp-admin/post.php");
    assert!(loader::wp_should_load_block_editor_scripts_and_styles(&ctx));
    env::set_block_editor_screen(&ctx, false);
    assert!(!loader::wp_should_load_block_editor_scripts_and_styles(&ctx));
}

fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(&"127.0.0.1:3307".parse().unwrap(), std::time::Duration::from_millis(300)).is_ok()
}

type Registered = Vec<(String, Value, Vec<(String, Value)>)>;

fn registered_styles(ctx: &Ctx) -> Registered {
    styles::with_styles(ctx, Vec::new(), |s| {
        s.deps
            .registered
            .iter()
            .map(|(h, d)| (h.clone(), d.src.clone(), d.extra.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
            .collect()
    })
}

/// `register_core_block_style_handles()` built from the App-level template gives the same
/// `$wp_styles` as the uncached path that filters every block's metadata (WordPress'
/// code path), and a real `block_type_metadata` filter is still honoured.
#[test]
fn core_block_style_handles_template_matches_filtered_path() {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_assets_wave2");
    rf_assets::register(&mut b);
    b.hooks.add_filter("should_load_separate_core_block_assets", "__return_true", 10, |_, _, _| json!(true));
    let app = b.build();
    let first = {
        let ctx = ctx_on(&app, "/");
        rf_core::hooks::do_action(&ctx, "init", &[]);
        registered_styles(&ctx)
    };
    assert!(first.iter().any(|(h, _, _)| h == "wp-block-paragraph"));
    let second = {
        let ctx = ctx_on(&app, "/");
        rf_core::hooks::do_action(&ctx, "init", &[]);
        registered_styles(&ctx)
    };
    assert_eq!(first, second);
    // An identity filter forces the WordPress path (every schema filtered): same result.
    let filtered = {
        let ctx = ctx_on(&app, "/");
        rf_core::hooks::add_filter(&ctx, "block_type_metadata", "rf-identity", 10, |_, v, _| v);
        rf_core::hooks::do_action(&ctx, "init", &[]);
        registered_styles(&ctx)
    };
    assert_eq!(first, filtered);
    // A filter that renames a style handle.
    let renamed = {
        let ctx = ctx_on(&app, "/");
        rf_core::hooks::add_filter(&ctx, "block_type_metadata", "rf-rename", 10, |_, mut v, _| {
            if v.get("name").and_then(|n| n.as_str()) == Some("core/paragraph") {
                v["style"] = json!("rf-para-style");
            }
            v
        });
        rf_core::hooks::do_action(&ctx, "init", &[]);
        registered_styles(&ctx)
    };
    let para = renamed.iter().find(|(h, _, _)| h == "rf-para-style").expect("renamed handle registered");
    assert!(para.1.as_str().is_some_and(|s| s.ends_with("blocks/paragraph/style.min.css")), "{:?}", para.1);
}
