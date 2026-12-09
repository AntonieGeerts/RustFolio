//! Request-time registries, extra parsed-block keys and the typed `render_block` instance,
//! checked against outputs captured from WordPress 7.1.5 (`wp-php`, see each test).

use rf_blocks::*;
use rf_core::{json, AppBuilder, Ctx, Map, Value};
use std::sync::Arc;

fn booted() -> Arc<rf_core::App> {
    let mut b = AppBuilder::new(rf_core::testing::test_config("none"), None);
    register(&mut b);
    init(&mut b);
    register_block_type(&mut b, "rf/outer", BlockTypeArgs::default());
    register_block_type(&mut b, "rf/inner", BlockTypeArgs::default());
    b.build()
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// PHP:
/// ```php
/// register_block_type("rf/outer", array()); register_block_type("rf/inner", array());
/// add_filter("render_block_data", function($b, $src, $parent){ if ($parent) { $b["parentLayout"] = array("type"=>"flex"); } return $b; }, 10, 3);
/// add_filter("render_block", function($c, $b, $i){ return $c . "[" . implode(",", array_keys($b)) . "|"
///     . (isset($b["parentLayout"]) ? json_encode($b["parentLayout"]) : "-") . "|" . ($i->block_type ? $i->block_type->name : "none") . "]"; }, 10, 3);
/// echo do_blocks("<!-- wp:rf/outer --><div><!-- wp:rf/inner /--></div><!-- /wp:rf/outer -->");
/// ```
#[test]
fn render_block_filters_see_extra_keys_and_block_type() {
    let ctx = Ctx::cli(booted());
    rf_core::hooks::add_filter(&ctx, "render_block_data", "t", 10, |_, mut b, args| {
        if args.get(1).is_some_and(|p| !p.is_null())
            && let Value::Object(m) = &mut b
        {
            m.insert("parentLayout".into(), json!({"type": "flex"}));
        }
        b
    });
    rf_core::hooks::add_filter(&ctx, "render_block", "t", 10, |ctx, c, args| {
        let b = &args[0];
        let keys: Vec<&str> = b.as_object().unwrap().keys().map(String::as_str).collect();
        let pl = b.get("parentLayout").map(rf_core::util::wp_json_encode).unwrap_or_else(|| "-".into());
        let bt = rendering_block_type(ctx).map(|t| t.name.clone()).unwrap_or_else(|| "none".into());
        json!(format!("{}[{}|{}|{}]", rf_core::php::to_php_string(&c), keys.join(","), pl, bt))
    });
    let out = do_blocks(&ctx, "<!-- wp:rf/outer --><div><!-- wp:rf/inner /--></div><!-- /wp:rf/outer -->");
    assert_eq!(
        out,
        r#"<div>[blockName,attrs,innerBlocks,innerHTML,innerContent,parentLayout|{"type":"flex"}|rf/inner]</div>[blockName,attrs,innerBlocks,innerHTML,innerContent|-|rf/outer]"#
    );
    assert!(rendering_block(&ctx).is_none());
}

/// PHP: `register_block_pattern( 'rf/file', array( 'title' => 'F', 'filePath' => $f ) )`;
/// `get_registered()` twice → keys `["title","filePath","name","content"]` then
/// `["title","name","content"]`; `get_all_registered()` afterwards → no `filePath`.
#[test]
fn pattern_file_path_is_dropped_once_loaded() {
    let dir = std::env::temp_dir().join(format!("rf-blocks-pat-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("p.html");
    std::fs::write(&f, "<!-- wp:paragraph -->\n<p>Hi</p>\n<!-- /wp:paragraph -->").unwrap();
    let ctx = Ctx::cli(booted());
    assert!(register_block_pattern_at_request(&ctx, "rf/file", obj(json!({"title": "F", "filePath": f.to_string_lossy()}))));
    let a = get_registered_block_pattern(&ctx, "rf/file").unwrap();
    let b = get_registered_block_pattern(&ctx, "rf/file").unwrap();
    let keys = |m: &Map<String, Value>| m.keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&a), ["title", "filePath", "name", "content"]);
    assert_eq!(a["content"], json!("<!-- wp:paragraph -->\n<p>Hi</p>\n<!-- /wp:paragraph -->"));
    assert_eq!(keys(&b), ["title", "name", "content"]);
    let all = get_all_registered_block_patterns(&ctx, false);
    let x = all.iter().find(|p| p["name"] == json!("rf/file")).unwrap();
    assert_eq!(keys(x), ["title", "name", "content"]);
    // Core patterns from the boot registry are still visible.
    assert!(is_block_pattern_registered(&ctx, "core/query-standard-posts"));
    // The boot registry is not changed by request-time registrations.
    assert!(!ctx.reg::<BlockPatternsRegistry>().unwrap().is_registered("rf/file"));
    assert!(unregister_block_pattern_at_request(&ctx, "rf/file"));
    assert!(!unregister_block_pattern_at_request(&ctx, "rf/file"));
    assert!(get_registered_block_pattern(&ctx, "rf/file").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// PHP: registrations inside an action other than `init`:
/// `[[{"name":"rf-cat","label":"X"}],[{"title":"O","content":"<p>o<\/p>","name":"rf\/out"}]]`.
#[test]
fn registrations_outside_init_are_tracked() {
    let ctx = Ctx::cli(booted());
    rf_core::hooks::add_action(&ctx, "rf_x", "t", 10, |ctx, _| {
        register_block_pattern_category_at_request(ctx, "rf-cat", obj(json!({"label": "X"})));
        register_block_pattern_at_request(ctx, "rf/out", obj(json!({"title": "O", "content": "<p>o</p>"})));
    });
    rf_core::hooks::do_action(&ctx, "rf_x", &[]);
    let cats = get_all_registered_block_pattern_categories(&ctx, true);
    let pats = get_all_registered_block_patterns(&ctx, true);
    assert_eq!(
        rf_core::util::wp_json_encode(&json!([cats, pats])),
        r#"[[{"name":"rf-cat","label":"X"}],[{"title":"O","content":"<p>o<\/p>","name":"rf\/out"}]]"#
    );
    assert_eq!(get_registered_block_pattern_category(&ctx, "rf-cat").unwrap()["label"], json!("X"));
    // `core/pattern` blocks resolve request-time patterns.
    let blocks = resolve_pattern_blocks(&ctx, parse_blocks(r#"<!-- wp:pattern {"slug":"rf/out"} /-->"#));
    assert_eq!(serialize_blocks(&blocks), "<p>o</p>");
}

#[test]
fn bindings_sources_registered_at_request() {
    let ctx = Ctx::cli(booted());
    let n = get_all_registered_block_bindings_sources(&ctx).len();
    let src = register_block_bindings_source_at_request(
        &ctx,
        "rf/src",
        BlockBindingsSourceArgs { label: Some("Src".into()), get_value_callback: Some(Arc::new(|_, _, _, _| Some(json!("v")))), uses_context: None },
    );
    assert!(src.is_some());
    assert!(get_block_bindings_source(&ctx, "rf/src").is_some());
    assert_eq!(get_all_registered_block_bindings_sources(&ctx).len(), n + 1);
    // Duplicate registration fails like WordPress.
    assert!(register_block_bindings_source_at_request(&ctx, "rf/src", BlockBindingsSourceArgs::default()).is_none());
    assert!(unregister_block_bindings_source_at_request(&ctx, "core/pattern-overrides").is_some());
    assert!(get_block_bindings_source(&ctx, "core/pattern-overrides").is_none());
    // Another request still sees the boot registry.
    let ctx2 = Ctx::cli(ctx.app.clone());
    assert!(get_block_bindings_source(&ctx2, "core/pattern-overrides").is_some());
    assert!(get_block_bindings_source(&ctx2, "rf/src").is_none());
}

/// `get_dynamic_block_names()` in WordPress 7.1.5 (captured with wp-php).
#[test]
fn dynamic_block_names_match_php() {
    let ctx = Ctx::cli(booted());
    let php = r#"["core\/legacy-widget","core\/widget-group","core\/accordion","core\/accordion-item","core\/archives","core\/avatar","core\/block","core\/breadcrumbs","core\/button","core\/calendar","core\/categories","core\/comment-author-name","core\/comment-content","core\/comment-date","core\/comment-edit-link","core\/comment-reply-link","core\/comment-template","core\/comments","core\/comments-pagination","core\/comments-pagination-next","core\/comments-pagination-numbers","core\/comments-pagination-previous","core\/comments-title","core\/cover","core\/file","core\/footnotes","core\/gallery","core\/heading","core\/home-link","core\/icon","core\/image","core\/latest-comments","core\/latest-posts","core\/list","core\/loginout","core\/media-text","core\/navigation","core\/navigation-link","core\/navigation-overlay-close","core\/navigation-submenu","core\/page-list","core\/pattern","core\/playlist","core\/playlist-track","core\/post-author","core\/post-author-biography","core\/post-author-name","core\/post-comments-count","core\/post-comments-form","core\/post-comments-link","core\/post-content","core\/post-date","core\/post-excerpt","core\/post-featured-image","core\/post-navigation-link","core\/post-template","core\/post-terms","core\/post-time-to-read","core\/post-title","core\/query","core\/query-no-results","core\/query-pagination","core\/query-pagination-next","core\/query-pagination-numbers","core\/query-pagination-previous","core\/query-title","core\/query-total","core\/read-more","core\/rss","core\/search","core\/shortcode","core\/site-logo","core\/site-tagline","core\/site-title","core\/social-link","core\/tab-list","core\/tab-panel","core\/tabs","core\/tag-cloud","core\/template-part","core\/term-count","core\/term-description","core\/term-name","core\/term-template","core\/video","core\/post-comments"]"#;
    assert_eq!(rf_core::util::wp_json_encode(&json!(get_dynamic_block_names(&ctx))), php);
    // A static core block renders its saved markup.
    assert!(!get_block_type(&ctx, "core/paragraph").unwrap().is_dynamic());
    // A dynamic core block without its (wave-3) callback keeps its markup.
    assert_eq!(do_blocks(&ctx, "<!-- wp:heading --><h2>x</h2><!-- /wp:heading -->"), "<h2>x</h2>");
}

#[test]
fn variation_callbacks_attach_before_and_after_registration() {
    let mut b = AppBuilder::new(rf_core::testing::test_config("none"), None);
    register(&mut b);
    attach_variation_callback(&mut b, "core/post-terms", Arc::new(|_| vec![json!({"name": "category"})]));
    init(&mut b);
    attach_variation_callback(&mut b, "core/template-part", Arc::new(|_| vec![json!({"name": "header"})]));
    let ctx = Ctx::cli(b.build());
    assert_eq!(get_block_type(&ctx, "core/post-terms").unwrap().get_variations(&ctx), vec![json!({"name": "category"})]);
    assert_eq!(get_block_type(&ctx, "core/template-part").unwrap().get_variations(&ctx), vec![json!({"name": "header"})]);
}

#[test]
fn core_block_assets_are_marked() {
    let ctx = Ctx::cli(booted());
    let reg = ctx.reg::<BlockAssetRegistry>().unwrap();
    assert!(reg.styles.get("wp-block-paragraph").is_some_and(|a| a.is_core));
    assert!(reg.styles.values().all(|a| a.is_core));
    assert!(reg.without_core().styles.is_empty());
    assert!(reg.script_modules.values().all(|a| a.is_core));
}

/// PHP mutating a registered `WP_Block_Type` in place (e.g. `block_core_navigation_link_
/// register_post_type_variation` setting `$block_type->variations`) keeps its position in
/// `get_all_registered()`; unregistering and re-registering it moves it to the end.
#[test]
fn in_place_block_type_replacement_keeps_registry_order() {
    let ctx = Ctx::cli(booted());
    let names = |ctx: &Ctx| {
        get_all_block_types(ctx)
            .iter()
            .filter(|t| t.name.starts_with("rf/"))
            .map(|t| t.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&ctx), ["rf/outer", "rf/inner"]);
    let mut bt = (*get_block_type(&ctx, "rf/outer").unwrap()).clone();
    bt.title = "Changed".into();
    registry::replace_block_type_for_request(&ctx, Arc::new(bt));
    assert_eq!(names(&ctx), ["rf/outer", "rf/inner"]);
    assert_eq!(get_block_type(&ctx, "rf/outer").unwrap().title, "Changed");
    assert!(unregister_block_type_at_request(&ctx, "rf/outer").is_some());
    assert_eq!(names(&ctx), ["rf/inner"]);
    assert!(register_block_type_at_request(&ctx, "rf/outer", BlockTypeArgs::default()).is_some());
    assert_eq!(names(&ctx), ["rf/inner", "rf/outer"]);
}
