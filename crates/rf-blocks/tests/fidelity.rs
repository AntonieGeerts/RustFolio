//! Fidelity tests against outputs captured from the reference PHP WordPress 7.1.5
//! (`/var/www/wprust/reference/wp-php`). Fixtures live in `tests/fixtures/`.

use rf_blocks::*;
use rf_core::{json, AppBuilder, Ctx, Map, Value};
use std::sync::Arc;

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixture")).expect("json")
}

fn cases() -> Vec<String> {
    fixture("parser_cases.json").as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

fn offline_builder() -> AppBuilder {
    AppBuilder::new(rf_core::testing::test_config("none"), None)
}

#[test]
fn parser_matches_php_parse_blocks() {
    let expected = fixture("parser_expected.json");
    for (i, case) in cases().iter().enumerate() {
        assert_eq!(parse_blocks_json(case), expected[i].as_str().unwrap(), "case {i}: {case:?}");
    }
}

#[test]
fn serialize_roundtrip_matches_php() {
    let expected = fixture("serialize_expected.json");
    for (i, case) in cases().iter().enumerate() {
        assert_eq!(serialize_blocks(&parse_blocks(case)), expected[i].as_str().unwrap(), "case {i}: {case:?}");
    }
}

#[test]
fn parsed_block_serde_shape() {
    for case in cases() {
        let blocks = parse_blocks(&case);
        let json = serde_json::to_string(&blocks).unwrap();
        let back: Vec<ParsedBlock> = serde_json::from_str(&json).unwrap();
        assert_eq!(serialize_blocks(&back), serialize_blocks(&blocks));
    }
}

fn booted() -> Arc<rf_core::App> {
    let mut b = offline_builder();
    register(&mut b);
    init(&mut b);
    b.build()
}

#[test]
fn core_block_types_match_php_registry() {
    let app = booted();
    let ctx = Ctx::cli(app);
    let expected = fixture("block_types_expected.json");
    let expected = expected.as_object().unwrap();
    let ours = get_all_block_types(&ctx);
    let our_names: Vec<&str> = ours.iter().map(|t| t.name.as_str()).collect();
    let exp_names: Vec<&str> = expected.keys().map(String::as_str).collect();
    assert_eq!(our_names, exp_names);
    for bt in &ours {
        let e = &expected[&bt.name];
        let n = &bt.name;
        assert_eq!(json!(bt.style_handles), e["style_handles"], "{n} style_handles");
        assert_eq!(json!(bt.editor_style_handles), e["editor_style_handles"], "{n} editor_style_handles");
        assert_eq!(json!(bt.script_handles), e["script_handles"], "{n} script_handles");
        assert_eq!(json!(bt.view_script_handles), e["view_script_handles"], "{n} view_script_handles");
        assert_eq!(json!(bt.view_script_module_ids), e["view_script_module_ids"], "{n} view_script_module_ids");
        assert_eq!(json!(bt.editor_script_handles), e["editor_script_handles"], "{n} editor_script_handles");
        assert_eq!(json!(bt.view_style_handles), e["view_style_handles"], "{n} view_style_handles");
        assert_eq!(json!(bt.api_version), e["api_version"], "{n} api_version");
        assert_eq!(json!(bt.category), e["category"], "{n} category");
        assert_eq!(json!(bt.parent), e["parent"], "{n} parent");
        assert_eq!(json!(bt.ancestor), e["ancestor"], "{n} ancestor");
        assert_eq!(json!(bt.title), e["title"], "{n} title");
        assert_eq!(json!(bt.raw_uses_context()), e["uses_context"], "{n} uses_context");
        assert_eq!(bt.provides_context.clone().map(Value::Object).unwrap_or(Value::Null), e["provides_context"], "{n} provides_context");
        assert_eq!(bt.skip_inner_blocks(), e["skip_inner_blocks"] == json!(true), "{n} skip_inner_blocks");
        // Without the individual supports (rf-supports), core is dynamic iff it has a
        // render callback attached; compare the static/dynamic split by name instead.
        let php_dynamic = e["dynamic"] == json!(true);
        assert_eq!(metadata::CORE_DYNAMIC_BLOCK_TYPES.contains(&n.as_str()) || n == "core/post-comments", php_dynamic, "{n} dynamic");
        assert_eq!(bt.is_dynamic(), php_dynamic, "{n} is_dynamic()");
        // Attributes (block.json + global + core supports' register_attribute) must
        // match PHP exactly, including order.
        assert_eq!(
            rf_blocks::php_json::php_json_encode_default(&Value::Object(bt.attributes.clone())),
            rf_blocks::php_json::php_json_encode_default(&e["attributes"]),
            "{n} attributes"
        );
        assert_eq!(bt.supports.clone().map(Value::Object).unwrap_or(Value::Null), e["supports"], "{n} supports");
    }
}

#[test]
fn pattern_categories_and_bindings_match_php() {
    let app = booted();
    let ctx = Ctx::cli(app);
    let cats = ctx.reg::<BlockPatternCategoriesRegistry>().unwrap().get_all_registered();
    let expected = [
        ("banner", "Banners", "Bold sections designed to showcase key content."),
        ("buttons", "Buttons", "Patterns that contain buttons and call to actions."),
        ("columns", "Columns", "Multi-column patterns with more complex layouts."),
        ("text", "Text", "Patterns containing mostly text."),
        ("query", "Posts", "Display your latest posts in lists, grids or other layouts."),
        ("featured", "Featured", "A set of high quality curated patterns."),
        ("call-to-action", "Call to action", "Sections whose purpose is to trigger a specific action."),
        ("team", "Team", "A variety of designs to display your team members."),
        ("testimonials", "Testimonials", "Share reviews and feedback about your brand/business."),
        ("services", "Services", "Briefly describe what your business does and how you can help."),
        ("contact", "Contact", "Display your contact information."),
        ("about", "About", "Introduce yourself."),
        ("portfolio", "Portfolio", "Showcase your latest work."),
        ("gallery", "Gallery", "Different layouts for displaying images."),
        ("media", "Media", "Different layouts containing video or audio."),
        ("videos", "Videos", "Different layouts containing videos."),
        ("audio", "Audio", "Different layouts containing audio."),
        ("posts", "Posts", "Display your latest posts in lists, grids or other layouts."),
        ("footer", "Footers", "A variety of footer designs displaying information and site navigation."),
        ("header", "Headers", "A variety of header designs displaying your site title and navigation."),
        ("navigation", "Navigation", "A variety of designs displaying site navigation."),
    ];
    assert_eq!(cats.len(), expected.len());
    for (c, (name, label, desc)) in cats.iter().zip(expected) {
        assert_eq!(Value::Object(c.clone()), json!({"name": name, "label": label, "description": desc}));
    }
    let sources = get_all_registered_block_bindings_sources(&ctx);
    let got: Vec<(String, String, Option<Vec<String>>)> = sources.iter().map(|s| (s.name.clone(), s.label.clone(), s.uses_context.clone())).collect();
    assert_eq!(got[0], ("core/pattern-overrides".into(), "Pattern Overrides".into(), Some(vec!["pattern/overrides".into()])));
    assert_eq!(got[3], ("core/term-data".into(), "Term Data".into(), Some(vec!["termId".into(), "taxonomy".into()])));
}

/// Registers the test block types used by the rendering fixture on both sides.
fn render_builder() -> AppBuilder {
    let mut b = offline_builder();
    register(&mut b);
    let attrs = |v: Value| v.as_object().cloned().unwrap();
    register_block_type(
        &mut b,
        "test/static",
        BlockTypeArgs::from_props(attrs(json!({"attributes": {"level": {"type": "integer", "default": 2}}, "style_handles": ["test-static-style"]}))),
    );
    let cb: RenderCallback = Arc::new(|_ctx, attributes, content, block| {
        format!(
            "<div data-level=\"{}\" data-ctx=\"{}\">{}</div>",
            rf_core::php::to_php_string(&attributes["level"]),
            rf_core::php::to_php_string(block.context.get("test/label").unwrap_or(&Value::Null)),
            content
        )
    });
    register_block_type(
        &mut b,
        "test/dynamic",
        BlockTypeArgs::from_props(attrs(json!({"attributes": {"level": {"type": "integer", "default": 1}}, "uses_context": ["test/label"]}))).with_render_callback(cb),
    );
    register_block_type(
        &mut b,
        "test/provider",
        BlockTypeArgs::from_props(attrs(json!({"attributes": {"label": {"type": "string", "default": "dflt"}}, "provides_context": {"test/label": "label"}}))),
    );
    let empty: RenderCallback = Arc::new(|_, _, _, _| String::new());
    register_block_type(&mut b, "test/empty", BlockTypeArgs::from_props(attrs(json!({"script_handles": ["test-empty-script"]}))).with_render_callback(empty));
    b.hooks.add_filter("render_block", "test::wrap", 10, |_ctx, v, args| {
        let name = args[0]["blockName"].as_str().unwrap_or("null").to_string();
        if name == "test/static" {
            return json!(format!("[{}]{}", name, v.as_str().unwrap_or("")));
        }
        v
    });
    b.hooks.add_filter("render_block_test/dynamic", "test::dyn", 10, |_ctx, v, _args| json!(format!("{}!", v.as_str().unwrap_or(""))));
    b.hooks.add_filter("render_block_data", "test::data", 10, |_ctx, mut v, _args| {
        if v["blockName"] == json!("test/static") {
            if let Some(m) = v.get_mut("attrs").and_then(Value::as_object_mut) {
                m.insert("filtered".into(), json!(true));
            } else {
                v["attrs"] = json!({"filtered": true});
            }
        }
        v
    });
    b
}

const RENDER_CONTENT: &str = "<!-- wp:test/provider {\"label\":\"L1\"} --><section><!-- wp:test/dynamic {\"level\":3} --><b>inner</b><!-- /wp:test/dynamic --><!-- wp:test/static --><p>s</p><!-- /wp:test/static --></section><!-- /wp:test/provider -->\n\n<!-- wp:test/provider --><div><!-- wp:test/dynamic {\"level\":\"bad\"} /--></div><!-- /wp:test/provider -->\n\n<!-- wp:test/empty /-->\n\n<p>freeform</p>";

/// Captured with:
/// ```php
/// register_block_type('test/static', ['attributes'=>['level'=>['type'=>'integer','default'=>2]], 'style_handles'=>['test-static-style']]);
/// register_block_type('test/dynamic', ['attributes'=>['level'=>['type'=>'integer','default'=>1]], 'uses_context'=>['test/label'],
///   'render_callback'=>function($a,$c,$b){ return '<div data-level="'.$a['level'].'" data-ctx="'.($b->context['test/label']??'').'">'.$c.'</div>'; }]);
/// register_block_type('test/provider', ['attributes'=>['label'=>['type'=>'string','default'=>'dflt']], 'provides_context'=>['test/label'=>'label']]);
/// register_block_type('test/empty', ['script_handles'=>['test-empty-script'], 'render_callback'=>fn()=>'']);
/// add_filter('render_block', function($c,$b){ return $b['blockName']==='test/static' ? '['.$b['blockName'].']'.$c : $c; }, 10, 2);
/// add_filter('render_block_test/dynamic', fn($c)=>$c.'!');
/// add_filter('render_block_data', function($b){ if($b['blockName']==='test/static'){ $b['attrs']['filtered']=true; } return $b; });
/// echo do_blocks($content);
/// ```
const RENDER_EXPECTED: &str = "<section><div data-level=\"3\" data-ctx=\"L1\"><b>inner</b></div>![test/static]<p>s</p></section>\n\n<div><div data-level=\"1\" data-ctx=\"dflt\"></div>!</div>\n\n\n\n<p>freeform</p>";

#[test]
fn do_blocks_matches_php() {
    let app = render_builder().build();
    let ctx = Ctx::cli(app);
    assert_eq!(do_blocks(&ctx, RENDER_CONTENT), RENDER_EXPECTED);
    let used = ctx.st::<BlockAssetsUsed>().borrow().clone();
    // test/empty rendered empty: its script is dequeued again. (PHP only queues
    // registered handles; here every recorded handle is kept for rf-assets to resolve.)
    assert_eq!(used.styles, vec!["test-static-style".to_string()]);
    assert!(used.scripts.is_empty());
}

#[test]
fn render_block_data_and_supports_state() {
    let mut b = render_builder();
    let cb: RenderCallback = Arc::new(|ctx, _attributes, _content, _block| {
        let wrapper = get_block_wrapper_attributes(ctx, &json!({"class": "extra"}).as_object().cloned().unwrap());
        let inside = ctx.st::<BlockSupportsState>().borrow().block_to_render.as_ref().and_then(|p| p.block_name.clone()).unwrap_or_default();
        format!("<div {wrapper} data-b=\"{inside}\"></div>")
    });
    register_block_type(&mut b, "test/wrapper", BlockTypeArgs::default().with_render_callback(cb));
    register_block_support(
        &mut b,
        "test-support",
        BlockSupportConfig {
            apply: Some(Arc::new(|_ctx, bt, _attrs| json!({"class": format!("wp-block-{}", bt.name.replace('/', "-")), "style": "color:red;"}).as_object().cloned().unwrap())),
            ..Default::default()
        },
    );
    let app = b.build();
    let ctx = Ctx::cli(app);
    assert_eq!(
        do_blocks(&ctx, "<!-- wp:test/wrapper /-->"),
        "<div style=\"color:red\" class=\"extra wp-block-test-wrapper\" data-b=\"test/wrapper\"></div>"
    );
    assert!(ctx.st::<BlockSupportsState>().borrow().block_to_render.is_none());
}

#[test]
fn excerpt_helpers() {
    let app = render_builder().build();
    let ctx = Ctx::cli(app);
    let content = "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:test/static --><p>s</p><!-- /wp:test/static --><!-- wp:group --><div><!-- wp:paragraph {\"metadata\":{\"blockVisibility\":false}} --><p>hidden</p><!-- /wp:paragraph --><!-- wp:heading --><h2>h</h2><!-- /wp:heading --></div><!-- /wp:group -->";
    // PHP gives `<p class="wp-block-paragraph">a</p><h2 class="wp-block-heading">h</h2>`;
    // the classes come from block supports `render_block` filters outside this crate.
    assert_eq!(excerpt_remove_blocks(&ctx, content), "<p>a</p><h2>h</h2>");
    assert_eq!(excerpt_remove_footnotes("a<sup data-fn=\"x\" class=\"fn\"><a href=\"#x\" id=\"x-link\">1</a></sup>b"), "ab");
}

#[test]
fn block_hooks_insert_and_ignore() {
    let mut b = offline_builder();
    register(&mut b);
    let props = json!({"block_hooks": {"core/paragraph": "after", "test/parent": "first_child"}}).as_object().cloned().unwrap();
    register_block_type(&mut b, "test/hooked", BlockTypeArgs::from_props(props));
    let app = b.build();
    let ctx = Ctx::cli(app);
    let content = "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:test/parent --><div><!-- wp:paragraph {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><p>b</p><!-- /wp:paragraph --></div><!-- /wp:test/parent -->";
    // Captured from wp-php with the same registration.
    assert_eq!(
        apply_block_hooks_to_content(&ctx, content, Some(&json!({})), HookedBlocksCallback::Insert),
        "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:test/hooked /--><!-- wp:test/parent --><div><!-- wp:test/hooked /--><!-- wp:paragraph {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><p>b</p><!-- /wp:paragraph --></div><!-- /wp:test/parent -->"
    );
    assert_eq!(
        apply_block_hooks_to_content(&ctx, content, Some(&json!({})), HookedBlocksCallback::SetIgnored),
        "<!-- wp:paragraph {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><p>a</p><!-- /wp:paragraph --><!-- wp:test/parent {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><div><!-- wp:paragraph {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><p>b</p><!-- /wp:paragraph --></div><!-- /wp:test/parent -->"
    );
    let c3 = "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:test/hooked /-->";
    assert_eq!(
        apply_block_hooks_to_content(&ctx, c3, Some(&json!({})), HookedBlocksCallback::InsertAndSetIgnored),
        "<!-- wp:paragraph {\"metadata\":{\"ignoredHookedBlocks\":[\"test/hooked\"]}} --><p>a</p><!-- /wp:paragraph --><!-- wp:test/hooked /--><!-- wp:test/hooked /-->"
    );
}

#[test]
fn the_content_wpautop_suppressed_for_blocks() {
    let mut b = offline_builder();
    register(&mut b);
    register_the_content_wpautop(&mut b.hooks, Arc::new(|_ctx, s| format!("<p>{}</p>", s.trim())));
    let app = b.build();
    let ctx = Ctx::cli(app);
    let blocks = rf_core::hooks::apply_filters_str(&ctx, "the_content", "<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->", &[]);
    assert_eq!(blocks, "<p>x</p>");
    let classic = rf_core::hooks::apply_filters_str(&ctx, "the_content", "classic", &[]);
    assert_eq!(classic, "<p>classic</p>");
}

#[test]
fn pattern_registry_get_registered() {
    let app = booted();
    let ctx = Ctx::cli(app);
    let reg = ctx.reg::<BlockPatternsRegistry>().unwrap();
    let all = reg.get_all_registered(&ctx);
    assert_eq!(all.len(), 11);
    let names: Vec<&str> = all.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"core/query-standard-posts"));
    let _ = Map::<String, Value>::new();
}

/// Captured from wp-php (with the `render_block*` filters of other components removed):
/// a custom source bound to `core/paragraph` content (rich-text) and to an `attribute`
/// sourced attribute, an unknown source, and `core/pattern-overrides`.
#[test]
fn block_bindings_render_like_php() {
    let mut b = offline_builder();
    register(&mut b);
    init(&mut b);
    let cb: BindingsValueCallback = Arc::new(|_ctx, args, _block, attr| {
        Some(json!(format!("{}|{}", args.get("v").and_then(Value::as_str).unwrap_or("Bound <em>x</em>"), attr)))
    });
    register_block_bindings_source(&mut b, "test/src", BlockBindingsSourceArgs { label: Some("T".into()), get_value_callback: Some(cb), uses_context: None });
    let props = json!({"attributes": {"url": {"type": "string", "source": "attribute", "selector": "img", "attribute": "src"}}}).as_object().cloned().unwrap();
    register_block_type(&mut b, "test/img", BlockTypeArgs::from_props(props));
    b.hooks.add_filter("block_bindings_supported_attributes_test/img", "test", 10, |_, _, _| json!(["url"]));
    let app = b.build();
    let ctx = Ctx::cli(app);
    let c = concat!(
        r#"<!-- wp:paragraph {"metadata":{"bindings":{"content":{"source":"test/src"}}}} --><p class="x">old <b>text</b></p><!-- /wp:paragraph -->"#,
        r#"<!-- wp:test/img {"metadata":{"bindings":{"url":{"source":"test/src","args":{"v":"https://e.com/a.jpg"}}}}} --><figure><img src="old.jpg" alt=""/></figure><!-- /wp:test/img -->"#,
        r#"<!-- wp:paragraph {"metadata":{"bindings":{"content":{"source":"nope"}}}} --><p>keep</p><!-- /wp:paragraph -->"#,
    );
    assert_eq!(
        do_blocks(&ctx, c),
        r#"<p class="x">Bound <em>x</em>|content</p><figure><img src="https://e.com/a.jpg|url" alt=""/></figure><p>keep</p>"#
    );
    let p = r#"<!-- wp:paragraph {"metadata":{"name":"intro","bindings":{"__default":{"source":"core/pattern-overrides"}}}} --><p>default</p><!-- /wp:paragraph -->"#;
    let available = json!({"pattern/overrides": {"intro": {"content": "Overridden"}}}).as_object().cloned().unwrap();
    let mut block = Block::new(&ctx, parse_blocks(p).remove(0), available);
    assert_eq!(block.render(&ctx), "<p>Overridden</p>");
}

/// Captured from wp-php with `test/hooked` hooked after `core/paragraph` and as the
/// last child of `core/post-content`, applied to post 1.
#[test]
fn block_hooks_from_post_object_like_php() {
    let mut b = offline_builder();
    register(&mut b);
    let props = json!({"block_hooks": {"core/paragraph": "after", "core/post-content": "last_child"}}).as_object().cloned().unwrap();
    register_block_type(&mut b, "test/hooked", BlockTypeArgs::from_props(props));
    b.registry::<BlockHookPoints>().get_stylesheet = Some(Arc::new(|_| "twentytwentyfive".to_string()));
    let app = b.build();
    let ctx = Ctx::cli(app);
    let post = json!({"ID": 1, "post_type": "post"});
    let mut at_root = Value::Null;
    assert_eq!(
        apply_block_hooks_to_content_from_post_object(
            &ctx,
            "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->",
            Some(&post),
            HookedBlocksCallback::InsertAndSetIgnored,
            Some(&mut at_root)
        ),
        r#"<!-- wp:paragraph {"metadata":{"ignoredHookedBlocks":["test/hooked"]}} --><p>a</p><!-- /wp:paragraph --><!-- wp:test/hooked /--><!-- wp:test/hooked /-->"#
    );
    assert_eq!(at_root, json!(["test/hooked"]));
    assert_eq!(
        apply_block_hooks_to_content_from_post_object(&ctx, "classic <b>text</b>", Some(&post), HookedBlocksCallback::Insert, None),
        "classic <b>text</b><!-- wp:test/hooked /-->"
    );
    assert_eq!(
        apply_block_hooks_to_content(&ctx, r#"<!-- wp:template-part {"slug":"header"} /-->"#, None, HookedBlocksCallback::Insert),
        r#"<!-- wp:template-part {"slug":"header","theme":"twentytwentyfive"} /-->"#
    );
    let saved = update_ignored_hooked_blocks_postmeta(&ctx, json!({"ID": 1, "post_type": "post", "post_content": "<!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->"}));
    assert_eq!(saved["meta_input"]["_wp_ignored_hooked_blocks"], json!("[\"test\\/hooked\"]"));
    assert_eq!(saved["post_content"], json!(r#"<!-- wp:paragraph {"metadata":{"ignoredHookedBlocks":["test/hooked"]}} --><p>a</p><!-- /wp:paragraph -->"#));
}

/// `get_stylesheet()` falls back to the `stylesheet` option (reference DB: twentytwentyfive).
#[test]
fn template_part_theme_from_db_option() {
    let mut b = rf_core::testing::test_builder("rf_test_rf_blocks_theme");
    register(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);
    assert_eq!(
        apply_block_hooks_to_content(&ctx, r#"<!-- wp:template-part {"slug":"header"} /-->"#, Some(&json!({})), HookedBlocksCallback::Insert),
        r#"<!-- wp:template-part {"slug":"header","theme":"twentytwentyfive"} /-->"#
    );
}

/// `get_block_wrapper_attributes()` with the core `align`, `custom-classname`,
/// `generated-classname`, `aria-label` and `anchor` supports (expected output from
/// wp-php with `WP_Block_Supports::$block_to_render` set).
#[test]
fn wrapper_attributes_core_supports_match_php() {
    let app = booted();
    let ctx = Ctx::cli(app);
    let cases = [
        ("core/group", json!({"align": "wide", "className": "foo bar", "anchor": "my-id", "ariaLabel": "Lbl"}),
            "class=\"extra foo alignwide bar wp-block-group\" id=\"my-id\" aria-label=\"Lbl\" data-x=\"1\"",
            "class=\"alignwide foo bar wp-block-group\" id=\"my-id\" aria-label=\"Lbl\""),
        ("core/archives", json!({"align": "left", "className": "x"}),
            "class=\"extra foo alignleft x wp-block-archives\" data-x=\"1\"", "class=\"alignleft x wp-block-archives\""),
        ("core/navigation", json!({"ariaLabel": "Menu \"main\"", "anchor": ""}),
            "class=\"extra foo wp-block-navigation\" aria-label=\"Menu &quot;main&quot;\" data-x=\"1\"",
            "class=\"wp-block-navigation\" aria-label=\"Menu &quot;main&quot;\""),
        ("core/heading", json!({"anchor": "h", "align": "bogus"}), "class=\"extra foo wp-block-heading\" id=\"h\" data-x=\"1\"", "class=\"wp-block-heading\" id=\"h\""),
        ("core/post-title", json!({}), "class=\"extra foo wp-block-post-title\" data-x=\"1\"", "class=\"wp-block-post-title\""),
        ("core/latest-posts", json!({"className": "a  b"}), "class=\"extra foo a b wp-block-latest-posts\" data-x=\"1\"", "class=\"a b wp-block-latest-posts\""),
        ("core/button", json!({"anchor": "z"}), "class=\"extra foo wp-block-button\" id=\"z\" data-x=\"1\"", "class=\"wp-block-button\" id=\"z\""),
    ];
    let extra = json!({"class": "extra foo", "data-x": "1"}).as_object().unwrap().clone();
    for (name, attrs, with_extra, without) in cases {
        ctx.st::<BlockSupportsState>().borrow_mut().block_to_render =
            Some(ParsedBlock { block_name: Some(name.into()), attrs, ..Default::default() });
        assert_eq!(get_block_wrapper_attributes(&ctx, &extra), with_extra, "{name}");
        assert_eq!(get_block_wrapper_attributes(&ctx, &Map::new()), without, "{name}");
    }
    ctx.st::<BlockSupportsState>().borrow_mut().block_to_render = None;
}

/// `wpautop` registered by another crate under the id `"wpautop"` (+ the hook point) is
/// wrapped by `init()`; a suppression flag that no `wpautop` consumed does not leak into
/// the next `the_content` run (`_restore_wpautop_hook` semantics).
#[test]
fn the_content_wpautop_via_hook_point() {
    let mut b = offline_builder();
    register(&mut b);
    let autop: rf_blocks::hookpoints::TextFn = Arc::new(|_ctx, s| format!("<p>{}</p>", s.trim()));
    b.registry::<BlockHookPoints>().wpautop = Some(autop.clone());
    b.hooks.add_filter("the_content", "wpautop", 10, move |ctx, v, _| Value::String(autop(ctx, v.as_str().unwrap_or(""))));
    // A late filter that renders blocks itself (after wpautop already ran).
    b.hooks.add_filter("the_content", "late_do_blocks", 11, |ctx, v, _| {
        let s = v.as_str().unwrap_or("").to_string();
        if s.contains("LATE") { Value::String(do_blocks(ctx, "<!-- wp:paragraph --><p>late</p><!-- /wp:paragraph -->") + &s) } else { v }
    });
    init(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);
    let the_content = |s: &str| rf_core::hooks::apply_filters_str(&ctx, "the_content", s, &[]);
    assert_eq!(the_content("<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->"), "<p>x</p>");
    assert_eq!(the_content("classic"), "<p>classic</p>");
    assert_eq!(the_content("LATE"), "<p>late</p><p>LATE</p>");
    assert_eq!(the_content("classic"), "<p>classic</p>");
}

/// `_restore_wpautop_hook()` re-adds `wpautop` at the END of priority 10: after the first
/// block content of a request, `wpautop` runs after the other priority-10 callbacks
/// (`shortcode_unautop`) — WordPress then leaves `<p>[gallery]</p>` wrapped in classic posts.
#[test]
fn the_content_wpautop_moves_after_first_block_content() {
    let mut b = offline_builder();
    register(&mut b);
    let autop: rf_blocks::hookpoints::TextFn = Arc::new(|_ctx, s| format!("<p>{}</p>", s.trim()));
    b.registry::<BlockHookPoints>().wpautop = Some(autop.clone());
    b.hooks.add_filter("the_content", "wpautop", 10, move |ctx, v, _| Value::String(autop(ctx, v.as_str().unwrap_or(""))));
    b.hooks.add_filter("the_content", "shortcode_unautop", 10, |_ctx, v, _| {
        Value::String(v.as_str().unwrap_or("").replace("<p>[sc]</p>", "[sc]"))
    });
    init(&mut b);
    let app = b.build();
    let ctx = Ctx::cli(app);
    let the_content = |s: &str| rf_core::hooks::apply_filters_str(&ctx, "the_content", s, &[]);
    assert_eq!(the_content("[sc]"), "[sc]");
    assert_eq!(the_content("<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->"), "<p>x</p>");
    assert_eq!(the_content("[sc]"), "<p>[sc]</p>");
    assert_eq!(the_content("<!-- wp:paragraph --><p>y</p><!-- /wp:paragraph -->"), "<p>y</p>");
    assert_eq!(the_content("classic"), "<p>classic</p>");
}

/// `WP_Block::render()` restores the global `$post` after a dynamic render callback.
#[test]
fn render_callback_restores_global_post() {
    #[derive(Default)]
    struct GlobalPost(Value);
    let mut b = offline_builder();
    register(&mut b);
    {
        let hp = b.registry::<BlockHookPoints>();
        hp.current_post = Some(Arc::new(|ctx: &Ctx| ctx.st::<GlobalPost>().borrow().0.clone()));
        hp.set_current_post = Some(Arc::new(|ctx: &Ctx, v: Value| ctx.st::<GlobalPost>().borrow_mut().0 = v));
    }
    let cb: RenderCallback = Arc::new(|ctx: &Ctx, _a: &Value, _c: &str, block: &Block| {
        ctx.st::<GlobalPost>().borrow_mut().0 = json!({"ID": 99, "post_type": "page"});
        format!("[{}]", block.context.get("postId").map(|v| v.to_string()).unwrap_or_default())
    });
    let props = json!({"uses_context": ["postId"]}).as_object().cloned().unwrap();
    register_block_type(&mut b, "test/dyn", BlockTypeArgs::from_props(props).with_render_callback(cb));
    let app = b.build();
    let ctx = Ctx::cli(app);
    ctx.st::<GlobalPost>().borrow_mut().0 = json!({"ID": 7, "post_type": "post"});
    assert_eq!(do_blocks(&ctx, "<!-- wp:test/dyn /--><!-- wp:test/dyn /-->"), "[7][7]");
    assert_eq!(ctx.st::<GlobalPost>().borrow().0["ID"], json!(7));
}

/// Bindings on core blocks (image url/alt/caption/id/title, heading, button incl. a
/// rejected `javascript:` URL, list-item with a nested list, empty values). Expected output
/// from wp-php with all `render_block*` filters and render callbacks removed, and a
/// `test/src` source returning `args.v` (or `Bound <em>x</em>|<attr>`). Fixture:
/// `bindings_cases.json` (cases needing `wp_kses_post()` normalization are left out:
/// the kses fallback is the identity).
#[test]
fn bindings_on_core_blocks_match_php() {
    let mut b = offline_builder();
    register(&mut b);
    init(&mut b);
    let cb: BindingsValueCallback = Arc::new(|_ctx, args, _block, attr| {
        Some(match args.get("v") {
            Some(v) => v.clone(),
            None => json!(format!("Bound <em>x</em>|{attr}")),
        })
    });
    register_block_bindings_source(&mut b, "test/src", BlockBindingsSourceArgs { label: Some("T".into()), get_value_callback: Some(cb), uses_context: None });
    let app = b.build();
    let ctx = Ctx::cli(app);
    for case in fixture("bindings_cases.json").as_array().unwrap() {
        let (content, expected) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
        assert_eq!(do_blocks(&ctx, content), expected, "{content}");
    }
}

/// A plugin block registered from a `block.json` on disk (`tests/fixtures/plugin-block`).
/// Expected values from wp-php `register_block_type_from_metadata()` on the same folder
/// plus `wp_styles()` / `wp_scripts()` / `wp_script_modules()` registrations.
#[test]
fn plugin_block_from_metadata_matches_php() {
    let mut b = offline_builder();
    register(&mut b);
    init(&mut b);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plugin-block");
    let bt = register_block_type_from_metadata(&mut b, &dir, BlockTypeArgs::default()).expect("registered");
    let dir = std::fs::canonicalize(&dir).unwrap();
    assert_eq!(bt.api_version, 3);
    assert_eq!(bt.title, "RF Test");
    assert_eq!(bt.textdomain, None);
    assert_eq!(json!(bt.keywords), json!(["one", "two"]));
    // Registered after `init` (like PHP after init:22): no support attributes.
    assert_eq!(
        Value::Object(bt.attributes.clone()),
        json!({"message": {"type": "string", "source": "html", "selector": "p", "default": "Hi"}, "count": {"type": "integer", "default": 3}, "lock": {"type": "object"}, "metadata": {"type": "object"}})
    );
    assert_eq!(json!(bt.block_hooks), json!({"core/post-content": "after", "core/group": "last_child"}));
    assert_eq!(json!(bt.editor_script_handles), json!(["rfb-test-editor-script", "wp-blocks"]));
    assert_eq!(json!(bt.script_handles), json!(["rfb-test-script"]));
    assert_eq!(json!(bt.view_script_handles), json!(["rfb-test-view-script"]));
    assert_eq!(json!(bt.view_script_module_ids), json!(["rfb-test-view-script-module"]));
    assert_eq!(json!(bt.editor_style_handles), json!(["rfb-test-editor-style"]));
    assert_eq!(json!(bt.style_handles), json!(["rfb-test-style", "wp-block-library"]));
    assert_eq!(json!(bt.view_style_handles), json!(["rfb-test-view-style"]));
    let assets = b.registry::<BlockAssetRegistry>().clone();
    let style = &assets.styles["rfb-test-style"];
    assert_eq!((style.src_path.clone(), style.deps.clone(), style.ver.clone(), style.path.clone()), (Some(dir.join("style.css")), vec![], None, Some(dir.join("style.css"))));
    assert_eq!(style.rtl_path, Some(dir.join("style-rtl.css")));
    assert!(assets.styles.contains_key("rfb-test-editor-style") && assets.styles.contains_key("rfb-test-view-style"));
    let s = &assets.scripts["rfb-test-editor-script"];
    assert_eq!((s.deps.clone(), s.ver.clone(), s.strategy.clone()), (vec!["wp-blocks".to_string(), "wp-i18n".to_string()], Some("abc123".to_string()), None));
    let s = &assets.scripts["rfb-test-script"];
    assert_eq!((s.deps.clone(), s.ver.clone()), (vec![], None));
    let s = &assets.scripts["rfb-test-view-script"];
    assert_eq!((s.deps.clone(), s.ver.clone(), s.strategy.clone()), (vec!["wp-element".to_string()], Some("v1".to_string()), Some("defer".to_string())));
    let m = &assets.script_modules["rfb-test-view-script-module"];
    assert_eq!(m.src_path, Some(dir.join("module.js")));
    assert_eq!(json!(m.deps), json!(["@wordpress/interactivity", {"id": "@wordpress/a11y", "import": "dynamic"}]));
    assert_eq!((m.ver.clone(), m.fetchpriority.clone(), m.in_footer), (Some("m1".to_string()), Some("low".to_string()), true));
}

/// 300 randomly generated documents (nested/void/unclosed/stray delimiters, odd names
/// and attribute JSON): `json_encode( parse_blocks() )` and `serialize_blocks(
/// parse_blocks() )` captured from wp-php. Fixture: `parser_fuzz.json`.
#[test]
fn parser_and_serializer_fuzz_corpus_match_php() {
    for (i, case) in fixture("parser_fuzz.json").as_array().unwrap().iter().enumerate() {
        let doc = case[0].as_str().unwrap();
        assert_eq!(parse_blocks_json(doc), case[1].as_str().unwrap(), "parse case {i}: {doc:?}");
        assert_eq!(serialize_blocks(&parse_blocks(doc)), case[2].as_str().unwrap(), "serialize case {i}: {doc:?}");
    }
}

/// `WP_Block_Type::prepare_attributes_for_render()` (`rest_validate_value_from_schema()`
/// plus defaults) for 27 schemas × 29 values; expected `json_encode()` of the prepared value
/// (or `MISSING` when dropped) from wp-php. Fixture: `prepare_attributes.json`.
#[test]
fn prepare_attributes_for_render_matches_php() {
    for (i, case) in fixture("prepare_attributes.json").as_array().unwrap().iter().enumerate() {
        let props = json!({"attributes": {"v": case[0]}}).as_object().cloned().unwrap();
        let bt = BlockType::new(None, "t/x", BlockTypeArgs::from_props(props));
        let prepared = bt.prepare_attributes_for_render(&json!({"v": case[1]}));
        let got = prepared.get("v").map(rf_blocks::php_json::php_json_encode_default).unwrap_or_else(|| "MISSING".into());
        assert_eq!(got, case[2].as_str().unwrap(), "case {i}: schema {} value {}", case[0], case[1]);
    }
}

/// `do_blocks()` on the templates/parts of the reference themes (and the static
/// twentytwentythree patterns), with every render callback and `render_block*` filter
/// removed on the PHP side: checks inner-content assembly, context plumbing and attribute
/// preparation on real markup. Fixture: `static_render.json` (43 documents).
#[test]
fn static_render_of_theme_templates_matches_php() {
    let app = booted();
    let ctx = Ctx::cli(app);
    for (i, case) in fixture("static_render.json").as_array().unwrap().iter().enumerate() {
        assert_eq!(do_blocks(&ctx, case[0].as_str().unwrap()), case[1].as_str().unwrap(), "document {i}");
    }
}
