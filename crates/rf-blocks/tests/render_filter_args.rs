//! The block values passed to the render filters (`$parsed_block`, `$parent_block`,
//! `$instance`) are built once and shared between filters and inner blocks; this checks
//! they are still exactly the values of the blocks being rendered.

use rf_blocks::*;
use rf_core::{json, AppBuilder, Ctx, Value};
use std::sync::Mutex;

static SEEN: Mutex<Vec<(String, Value, Value)>> = Mutex::new(Vec::new());

fn record(tag: &str, args: &[Value]) {
    SEEN.lock().unwrap().push((tag.to_string(), args.first().cloned().unwrap_or(Value::Null), args.get(1).cloned().unwrap_or(Value::Null)));
}

#[test]
fn filters_see_the_current_block_values() {
    let mut b = AppBuilder::new(rf_core::testing::test_config("none"), None);
    register(&mut b);
    b.hooks.add_filter("pre_render_block", "t::pre", 10, |_, v, a| {
        record("pre", a);
        v
    });
    b.hooks.add_filter("render_block_data", "t::data", 10, |_, mut v, a| {
        record("data", a);
        if v["blockName"] == json!("core/paragraph") {
            v["extraKey"] = json!("added");
            // Empty attributes are a PHP list (`[]`).
            if !v["attrs"].is_object() {
                v["attrs"] = json!({});
            }
            v["attrs"]["fromData"] = json!(1);
        }
        v
    });
    b.hooks.add_filter("render_block_context", "t::context", 10, |_, v, a| {
        record("context", a);
        v
    });
    b.hooks.add_filter("render_block", "t::render", 10, |_, v, a| {
        record("render", a);
        v
    });
    init(&mut b);
    let ctx = Ctx::cli(b.build());
    let html = do_blocks(
        &ctx,
        "<!-- wp:group {\"tagName\":\"section\"} --><section><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --><!-- wp:paragraph {\"x\":2} --><p>b</p><!-- /wp:paragraph --></section><!-- /wp:group -->",
    );
    assert_eq!(html, "<section><p>a</p><p>b</p></section>");
    let seen = SEEN.lock().unwrap().clone();
    let by = |tag: &str| seen.iter().filter(|(t, _, _)| t == tag).cloned().collect::<Vec<_>>();

    // Render order: the paragraphs, then the group.
    let render = by("render");
    assert_eq!(render.len(), 3);
    for (_, parsed, instance) in &render {
        // `$instance->parsed_block` is `$parsed_block`.
        assert_eq!(&instance["parsed_block"], parsed);
    }
    let (_, p1, p1_instance) = &render[0];
    assert_eq!(p1["blockName"], json!("core/paragraph"));
    // The keys and attributes added by render_block_data reach render_block.
    assert_eq!(p1["extraKey"], json!("added"));
    assert_eq!(p1["attrs"]["fromData"], json!(1));
    assert_eq!(render[1].1["attrs"]["x"], json!(2));
    assert_eq!(p1_instance["attributes"]["fromData"], json!(1));
    let (_, group, group_instance) = &render[2];
    assert_eq!(group["blockName"], json!("core/group"));
    assert_eq!(group["innerBlocks"].as_array().unwrap().len(), 2);

    // The inner blocks' filters get the group instance as `$parent_block` (built once, the
    // same value for both paragraphs) and their own parsed block.
    let pre = by("pre");
    let inner_pre: Vec<_> = pre.iter().filter(|(_, p, _)| p["blockName"] == json!("core/paragraph")).collect();
    assert_eq!(inner_pre.len(), 2);
    for (_, parsed, parent) in &inner_pre {
        assert_eq!(parent, group_instance);
        assert!(parsed.get("extraKey").is_none(), "pre_render_block runs before render_block_data");
    }
    let context = by("context");
    let inner_ctx: Vec<_> = context.iter().filter(|(_, p, _)| p["blockName"] == json!("core/paragraph")).collect();
    assert_eq!(inner_ctx.len(), 2);
    for (_, parsed, parent) in &inner_ctx {
        assert_eq!(parent, group_instance);
        // render_block_context sees the block as changed by render_block_data.
        assert_eq!(parsed["extraKey"], json!("added"));
    }
    // Top-level block: `$parent_block` is null.
    let top = pre.iter().find(|(_, p, _)| p["blockName"] == json!("core/group")).unwrap();
    assert_eq!(top.2, Value::Null);
    let data = by("data");
    assert!(data.iter().all(|(_, p, _)| p.get("extraKey").is_none()));
}
