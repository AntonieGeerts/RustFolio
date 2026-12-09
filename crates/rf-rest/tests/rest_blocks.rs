//! Block types and block renderer controllers vs PHP.
mod common;
use common::*;
use rf_core::json;

#[test]
fn block_types_match_php() {
    let db = "rf_test_rest_blocks";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/paragraph"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/nope"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/archives").query(json!({"context": "edit"})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/image"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/button"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-types/core/navigation"),
            &[],
        );
    }
}

#[test]
fn block_types_collection_matches_php() {
    let db = "rf_test_rest_blocks_all";
    // The active theme's functions.php (rf-theme, wave 2) registers extra block styles:
    // mirror them from PHP.
    let Some(app) = boot(db, |b| {
        let out = php(
            db,
            0,
            "echo wp_json_encode(WP_Block_Styles_Registry::get_instance()->get_all_registered());",
        );
        let all: rf_core::Value = serde_json::from_str(&out).unwrap_or(json!({}));
        if let Some(m) = all.as_object() {
            for (block, styles) in m {
                for style in styles.as_object().into_iter().flat_map(|s| s.values()) {
                    if let Some(props) = style.as_object() {
                        rf_blocks::styles::register_block_style(
                            b,
                            &[block.as_str()],
                            props.clone(),
                        );
                    }
                }
            }
        }
    }) else {
        return;
    };
    check(
        &app,
        db,
        1,
        &Req::get("/wp/v2/block-types/core").query(json!({"_fields": "name,is_dynamic,styles"})),
        &[],
    );
    // `variations` is left out: the variation callbacks of navigation-link, post-terms,
    // template-part... belong to the block library port (not rf-rest).
    let fields = "attributes,is_dynamic,api_version,name,title,description,icon,category,keywords,parent,ancestor,\
                  allowed_blocks,provides_context,uses_context,selectors,supports,styles,textdomain,example,\
                  editor_script_handles,script_handles,view_script_handles,view_script_module_ids,editor_style_handles,\
                  style_handles,view_style_handles,block_hooks,editor_script,script,view_script,editor_style,style,_links";
    check(
        &app,
        db,
        1,
        &Req::get("/wp/v2/block-types").query(json!({"_fields": fields})),
        &[],
    );
    check(&app, db, 0, &Req::get("/wp/v2/block-types"), &[]);
    check(
        &app,
        db,
        1,
        &Req::get("/wp/v2/block-types").query(json!({"namespace": "nope"})),
        &[],
    );
    check(&app, db, 1, &Req::new("HEAD", "/wp/v2/block-types"), &[]);
}

#[test]
fn block_renderer_errors_match_php() {
    let db = "rf_test_rest_renderer";
    let Some(app) = boot(db, |_| {}) else { return };
    for user in [0, 1] {
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-renderer/core/paragraph"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-renderer/core/nope"),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-renderer/core/archives").query(json!({"post_id": 999999})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-renderer/core/archives")
                .query(json!({"attributes": {"foo": 1}})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::get("/wp/v2/block-renderer/core/archives")
                .query(json!({"attributes": {"displayAsDropdown": "x"}})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("POST", "/wp/v2/block-renderer/core/archives")
                .body(json!({"attributes": {"showPostCounts": []}})),
            &[],
        );
        check(
            &app,
            db,
            user,
            &Req::new("OPTIONS", "/wp/v2/block-renderer/core/archives"),
            &[],
        );
    }
}
