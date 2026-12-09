//! Block nesting cap in kses (roadmap P0-H1, audit 03 S-02): `wp_kses_post()` of a post with
//! thousands of nested blocks (through `wp_pre_kses_block_attributes()`, which parses and
//! re-serializes the blocks) must not overflow the stack. Levels beyond
//! `MAX_BLOCK_DEPTH` are filtered as text.

use rf_core::{AppBuilder, Config, Ctx, Request};
use rf_formatting::blockkses::{parse_blocks_for_kses, serialize_block, MAX_BLOCK_DEPTH};

fn nested(depth: usize, inner: &str) -> String {
    let mut s = String::new();
    for _ in 0..depth {
        s.push_str("<!-- wp:group {\"className\":\"g\"} --><div class=\"wp-block-group g\">");
    }
    s.push_str(inner);
    for _ in 0..depth {
        s.push_str("</div><!-- /wp:group -->");
    }
    s
}

fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(2 << 20).spawn(f).unwrap().join().expect("no crash")
}

#[test]
fn kses_parser_caps_nesting() {
    on_small_stack(|| {
        let doc = nested(10_000, "<p>x</p>");
        let blocks = parse_blocks_for_kses(&doc);
        assert_eq!(blocks.len(), 1);
        let mut depth = 1;
        let mut b = &blocks[0];
        while let Some(i) = b.inner_blocks.first() {
            b = i;
            depth += 1;
        }
        assert_eq!(depth, MAX_BLOCK_DEPTH);
        assert_eq!(blocks.iter().map(serialize_block).collect::<String>(), doc);
    });
}

#[test]
fn wp_kses_post_of_a_10k_deep_post_does_not_crash() {
    on_small_stack(|| {
        let mut b = AppBuilder::new(Config::parse_wp_config("$table_prefix = 'wp_';", rf_core::testing::web_root()), None);
        rf_formatting::register(&mut b);
        let ctx = Ctx::new(b.build(), Request::get("/"));
        let doc = nested(10_000, "<p onclick=\"evil()\">x</p><script>alert(1)</script>");
        let out = rf_formatting::kses::wp_kses_post(&ctx, &doc);
        assert!(out.contains("<p>x</p>"), "kses still filters the text beyond the cap");
        assert!(!out.contains("onclick") && !out.contains("<script"));
        assert_eq!(out.matches("<!-- wp:group {\"className\":\"g\"} -->").count(), 10_000);

        // Below the cap the block attributes are filtered as before.
        let doc = nested(3, "<p>y</p>").replace("{\"className\":\"g\"}", "{\"className\":\"g<script>\"}");
        let out = rf_formatting::kses::wp_kses_post(&ctx, &doc);
        assert!(!out.contains("<script>"));
    });
}
