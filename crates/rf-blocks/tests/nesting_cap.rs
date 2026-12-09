//! Block nesting cap (roadmap P0-H1, audit 03 S-02): a post with thousands of nested blocks
//! must not overflow the stack while it is parsed, rendered, serialized or dropped.
//! Blocks deeper than `MAX_BLOCK_DEPTH` (512) stay text of the block at the cap.

use rf_blocks::*;
use rf_core::{AppBuilder, Ctx};
use std::sync::Arc;

fn nested(depth: usize, inner: &str) -> String {
    let mut s = String::with_capacity(depth * 40 + inner.len());
    for _ in 0..depth {
        s.push_str("<!-- wp:group --><div class=\"wp-block-group\">");
    }
    s.push_str(inner);
    for _ in 0..depth {
        s.push_str("</div><!-- /wp:group -->");
    }
    s
}

fn tree_depth(blocks: &[ParsedBlock]) -> usize {
    // Iterative: the test must not depend on the code under test being stack-safe.
    let mut max = 0;
    let mut stack: Vec<(&ParsedBlock, usize)> = blocks.iter().map(|b| (b, 1)).collect();
    while let Some((b, d)) = stack.pop() {
        max = max.max(d);
        stack.extend(b.inner_blocks.iter().map(|i| (i, d + 1)));
    }
    max
}

/// Runs `f` on a thread with a small (2 MiB) stack, like a default Rust thread: the code
/// under test has to grow its stack itself.
fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(2 << 20).spawn(f).unwrap().join().expect("no crash")
}

#[test]
fn parse_caps_nesting_and_round_trips() {
    on_small_stack(|| {
        let doc = nested(10_000, "<p>x</p>");
        let blocks = parse_blocks(&doc);
        assert_eq!(blocks.len(), 1);
        assert_eq!(tree_depth(&blocks), MAX_BLOCK_DEPTH);
        // The levels beyond the cap are text of the deepest block; nothing is lost.
        assert_eq!(serialize_blocks(&blocks), doc);
        let json = parse_blocks_json(&doc);
        assert!(json.contains("<p>x<\\/p>"));
        drop(blocks);

        // At or below the cap nothing changes.
        let doc = nested(MAX_BLOCK_DEPTH, "<p>y</p>");
        let blocks = parse_blocks(&doc);
        assert_eq!(tree_depth(&blocks), MAX_BLOCK_DEPTH);
        assert_eq!(serialize_blocks(&blocks), doc);
        let doc = nested(40, "<!-- wp:paragraph --><p>z</p><!-- /wp:paragraph -->");
        assert_eq!(tree_depth(&parse_blocks(&doc)), 41);
    });
}

#[test]
fn void_blocks_and_closers_beyond_the_cap_stay_text() {
    let deep = nested(MAX_BLOCK_DEPTH, "<!-- wp:spacer /--><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->");
    let doc = format!("{deep}<!-- wp:paragraph --><p>after</p><!-- /wp:paragraph -->");
    let blocks = parse_blocks(&doc);
    // The group tree, then the trailing paragraph as its own top-level block.
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[1].block_name.as_deref(), Some("core/paragraph"));
    assert_eq!(tree_depth(&blocks), MAX_BLOCK_DEPTH);
    let mut b = &blocks[0];
    while let Some(i) = b.inner_blocks.first() {
        b = i;
    }
    assert!(b.inner_html.contains("<!-- wp:spacer /--><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph -->"));
    assert_eq!(serialize_blocks(&blocks), doc);
}

fn render_app() -> Arc<rf_core::App> {
    let mut b = AppBuilder::new(rf_core::testing::test_config("none"), None);
    register(&mut b);
    // Every filter that receives parsed blocks / block instances, so the deep trees are
    // converted to values at each level.
    b.hooks.add_filter("pre_render_block", "test::pre", 10, |_, v, _| v);
    b.hooks.add_filter("render_block_data", "test::data", 10, |_, v, _| v);
    b.hooks.add_filter("render_block_context", "test::context", 10, |_, v, _| v);
    b.hooks.add_filter("render_block", "test::render", 10, |_, v, _| v);
    // A dynamic block whose render callback renders itself again: unbounded recursion
    // through `do_blocks()`, stopped by the render depth guard.
    let cb: RenderCallback = Arc::new(|ctx, _attributes, _content, _block| {
        format!("<i>{}</i>", do_blocks(ctx, "<!-- wp:test/recurse -->raw<!-- /wp:test/recurse -->"))
    });
    register_block_type(&mut b, "test/recurse", BlockTypeArgs::default().with_render_callback(cb));
    init(&mut b);
    b.build()
}

#[test]
fn rendering_a_10k_deep_post_does_not_crash() {
    let app = render_app();
    on_small_stack(move || {
        let ctx = Ctx::cli(app);
        let html = do_blocks(&ctx, &nested(10_000, "<p>x</p>"));
        assert!(html.contains("<p>x</p>"));
        assert!(html.starts_with("<div class=\"wp-block-group\"><div class=\"wp-block-group\">"));
        // Levels beyond the cap are output as they are stored (raw HTML, delimiters kept).
        assert!(html.contains("<!-- wp:group -->"));
        // Below the cap the output has no block delimiters left.
        let html = do_blocks(&ctx, &nested(MAX_BLOCK_DEPTH, "<p>y</p>"));
        assert_eq!(html, nested(MAX_BLOCK_DEPTH, "<p>y</p>").replace("<!-- wp:group -->", "").replace("<!-- /wp:group -->", ""));
    });
}

#[test]
fn nested_renders_stop_at_the_render_depth_guard() {
    let app = render_app();
    on_small_stack(move || {
        let ctx = Ctx::cli(app);
        let html = do_blocks(&ctx, "<!-- wp:test/recurse -->raw<!-- /wp:test/recurse -->");
        // MAX_RENDER_DEPTH rendered levels, then the raw innerHTML of the next one.
        assert_eq!(html.matches("<i>").count(), MAX_RENDER_DEPTH);
        assert!(html.contains("<i>raw</i>"));
        // The guard leaves no state behind: a normal render afterwards is complete.
        assert_eq!(do_blocks(&ctx, "<!-- wp:group --><div>a</div><!-- /wp:group -->"), "<div>a</div>");
    });
}

#[test]
fn serialize_built_trees_deeper_than_the_cap() {
    on_small_stack(|| {
        // Trees built in code are not bounded by the parser: serialization grows its stack.
        let mut b = ParsedBlock::named("core/group");
        b.inner_content = vec![Some("<p>x</p>".into())];
        b.inner_html = "<p>x</p>".into();
        for _ in 0..5_000 {
            let mut outer = ParsedBlock::named("core/group");
            outer.inner_blocks.push(b);
            outer.inner_content = vec![None];
            b = outer;
        }
        let s = serialize_block(&b);
        assert_eq!(s.matches("<!-- wp:group -->").count(), 5_001);
        // Dropped without recursing (would overflow a small stack for very deep trees).
        let mut stack = vec![b];
        while let Some(mut x) = stack.pop() {
            stack.append(&mut x.inner_blocks);
        }
    });
}
