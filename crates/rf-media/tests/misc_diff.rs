//! Differential tests: `wp_enqueue_media()` / `wp_plupload_default_settings()` script data,
//! post embeds (`get_post_embed_html`, attachment oEmbed data), `prepend_attachment`, the
//! loading-optimization heuristics inside / before the main loop, and the embed template
//! helpers from embed.php.
mod support;

use regex::Regex;
use rf_core::{Map, Value, json};
use rf_media::upload::FileUpload;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use support::*;

static LOOP: AtomicU8 = AtomicU8::new(0);
static IN_LOOP: AtomicU8 = AtomicU8::new(0);

fn norm(s: &str) -> String {
    let s = Regex::new(r"(wp-embed-share-[a-z-]+)-[0-9]+-[0-9]+").unwrap().replace_all(s, "${1}-ID-RAND").into_owned();
    let s = Regex::new(r"[0-9a-f]{10}").unwrap().replace_all(&s, "NONCE").into_owned();
    let s = Regex::new(r"(secret[=\\x22: ]+\\?\x22?)[A-Za-z0-9]{10}").unwrap().replace_all(&s, "${1}SECRET").into_owned();
    let s = Regex::new(r"data-secret=(\\?\x22)[A-Za-z0-9]{10}").unwrap().replace_all(&s, "data-secret=${1}SECRET").into_owned();
    let s = Regex::new(r"secret=[A-Za-z0-9]{10}").unwrap().replace_all(&s, "secret=SECRET").into_owned();
    Regex::new(r"data-secret=&quot;[A-Za-z0-9]{10}").unwrap().replace_all(&s, "data-secret=&quot;SECRET").into_owned()
}

#[test]
fn enqueue_media_embeds_and_loop_heuristics_match_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_misc_rs";
    let php_db = "rf_test_media_misc_php";
    let rs_dir = temp_dir("misc-rs");
    let php_dir = temp_dir("misc-php");
    let src_dir = temp_dir("misc-src");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |b| {
        let br = b.registry::<rf_media::MediaBridges>();
        br.loop_state = Some(Arc::new(|_| match LOOP.load(Ordering::SeqCst) {
            1 => rf_media::LoopState { in_the_loop_main_query: false, before_main_loop: true },
            2 => rf_media::LoopState { in_the_loop_main_query: true, before_main_loop: false },
            _ => rf_media::LoopState::default(),
        }));
        br.is_singular = Some(Arc::new(|_| LOOP.load(Ordering::SeqCst) > 0));
    });
    std::fs::write(format!("{src_dir}/big.jpg"), make_jpeg(1600, 1200, None)).unwrap();
    let id = {
        let ctx = ctx(&app, "/", 1);
        let tmp = format!("{src_dir}/big.jpg.rs");
        std::fs::copy(format!("{src_dir}/big.jpg"), &tmp).unwrap();
        let mut up = FileUpload { name: "big.jpg".into(), tmp_name: tmp, error: json!(0), ..Default::default() };
        rf_media::upload::media_handle_sideload(&ctx, &mut up, 1, None, &Map::new()).unwrap().unwrap()
    };
    let mut rs = Vec::new();
    {
        let ctx = ctx(&app, "/", 1);
        rf_media::js::wp_enqueue_media(&ctx, Some(1)).unwrap();
        let data = rf_assets::scripts::with_scripts(&ctx, None, |s| s.get_data("media-views", "data").cloned());
        rs.push(data.unwrap_or(Value::Null));
        let data = rf_assets::scripts::with_scripts(&ctx, None, |s| s.get_data("wp-plupload", "data").cloned());
        rs.push(data.unwrap_or(Value::Null));
        rs.push(json!(rf_assets::scripts::with_scripts(&ctx, Vec::new(), |s| s.deps.queue.clone())));
        rs.push(json!(rf_assets::styles::with_styles(&ctx, Vec::new(), |s| s.deps.queue.clone())));
    }
    {
        let ctx = ctx(&app, "/", 1);
        rs.push(json!(rf_media::embed::get_post_embed_html(&ctx, 600, 400, 1)));
        rs.push(json!(rf_media::embed::get_post_embed_url(&ctx, id)));
        rs.push(rf_media::embed::get_oembed_response_data(&ctx, id, 400).unwrap_or(Value::Null));
        rs.push(rf_media::embed::get_oembed_response_data(&ctx, 1, 9999).unwrap_or(Value::Null));
        rf_media::bridges::set_current_post(&ctx, Some(id));
        rs.push(json!(rf_media::shortcodes::prepend_attachment(&ctx, "<p>Body</p>").unwrap()));
        rs.push(json!(rf_media::embed::wp_embed_excerpt_attachment(&ctx, "<p>Body</p>").unwrap()));
    }
    {
        // Loading heuristics: before the main loop (header image), then in the loop.
        let ctx = ctx(&app, "/?p=1", 1);
        let url = rf_models::attachments::wp_get_attachment_url(&ctx, id).unwrap().unwrap();
        let content = format!("<p><img src=\"{url}\" class=\"wp-image-{id}\" alt=\"\"></p><p><img src=\"{url}\" class=\"size-medium wp-image-{id}\"></p><iframe src=\"https://x.test/\" width=\"10\" height=\"10\"></iframe><img src=\"{url}\" width=\"50\" height=\"50\">");
        LOOP.store(1, Ordering::SeqCst);
        let sz = rf_media::sizes::size_from_value(&json!("large"));
        rs.push(json!(rf_media::img::wp_get_attachment_image(&ctx, id, &sz, false, &json!("")).unwrap()));
        let sz = rf_media::sizes::size_from_value(&json!("thumbnail"));
        rs.push(json!(rf_media::img::wp_get_attachment_image(&ctx, id, &sz, false, &json!("")).unwrap()));
        LOOP.store(2, Ordering::SeqCst);
        rs.push(json!(rf_media::img::wp_filter_content_tags(&ctx, &content, Some("the_content"))));
        rs.push(json!(rf_media::img::wp_filter_content_tags(&ctx, &content, Some("the_content"))));
        let sz = rf_media::sizes::size_from_value(&json!("medium"));
        rs.push(json!(rf_media::img::wp_get_attachment_image(&ctx, id, &sz, false, &json!("")).unwrap()));
        LOOP.store(0, Ordering::SeqCst);
    }

    let php = php_json(
        php_db,
        &format!(
            r#"require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/file.php'; require_once ABSPATH.'wp-admin/includes/image.php';
            $tmp = '{src_dir}/big.jpg.php'; copy( '{src_dir}/big.jpg', $tmp );
            $aid = media_handle_sideload( array( 'name' => 'big.jpg', 'tmp_name' => $tmp ), 1 );
            $o = array();
            wp_enqueue_media( array( 'post' => 1 ) );
            $o[] = wp_scripts()->get_data( 'media-views', 'data' );
            $o[] = wp_scripts()->get_data( 'wp-plupload', 'data' );
            $o[] = wp_scripts()->queue;
            $o[] = wp_styles()->queue;
            $o[] = get_post_embed_html( 600, 400, 1 );
            $o[] = get_post_embed_url( $aid );
            $o[] = get_oembed_response_data( $aid, 400 );
            $o[] = get_oembed_response_data( 1, 9999 );
            $GLOBALS['post'] = get_post( $aid );
            $o[] = prepend_attachment( '<p>Body</p>' );
            $o[] = wp_embed_excerpt_attachment( '<p>Body</p>' );
            $url = wp_get_attachment_url( $aid );
            $content = "<p><img src=\"$url\" class=\"wp-image-$aid\" alt=\"\"></p><p><img src=\"$url\" class=\"size-medium wp-image-$aid\"></p><iframe src=\"https://x.test/\" width=\"10\" height=\"10\"></iframe><img src=\"$url\" width=\"50\" height=\"50\">";
            $GLOBALS['wp_query'] = new WP_Query( array( 'p' => 1 ) ); $GLOBALS['wp_the_query'] = $GLOBALS['wp_query'];
            $o[] = wp_get_attachment_image( $aid, 'large' );
            $o[] = wp_get_attachment_image( $aid, 'thumbnail' );
            the_post();
            $o[] = wp_filter_content_tags( $content, 'the_content' );
            $o[] = wp_filter_content_tags( $content, 'the_content' );
            $o[] = wp_get_attachment_image( $aid, 'medium' );
            echo json_encode( $o );"#
        ),
    );
    // GD in the reference PHP can encode AVIF; the `image`-crate editor cannot, so Rust
    // (correctly for its own capabilities) flags `avif_upload_error`.
    let rs = Value::Array(rs).to_string().replace("\\\"avif_upload_error\\\":true,", "");
    let rs: Value = serde_json::from_str(&norm(&rs)).unwrap();
    let php: Value = serde_json::from_str(&norm(&php.to_string())).unwrap();
    let mut failures = Vec::new();
    for (i, (r, p)) in rs.as_array().unwrap().iter().zip(php.as_array().unwrap()).enumerate() {
        if r != p {
            failures.push(format!("#{i}:\n  rs : {r}\n  php: {p}"));
        }
    }
    assert_eq!(rs.as_array().unwrap().len(), php.as_array().unwrap().len());
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn embed_template_parts_match_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_embtpl_rs";
    let php_db = "rf_test_media_embtpl_php";
    let rs_dir = temp_dir("embtpl-rs");
    let php_dir = temp_dir("embtpl-php");
    let src_dir = temp_dir("embtpl-src");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |b| {
        b.registry::<rf_media::MediaBridges>().loop_state =
            Some(Arc::new(|_| rf_media::LoopState { in_the_loop_main_query: IN_LOOP.load(Ordering::SeqCst) > 0, before_main_loop: false }));
        b.registry::<rf_media::MediaBridges>().is_attachment = Some(Arc::new(|_| IN_LOOP.load(Ordering::SeqCst) == 2));
    });
    for db in [rs_db, php_db] {
        sql(db, "UPDATE wp_posts SET post_excerpt='Short \"excerpt\" -- here' WHERE ID=1");
    }
    std::fs::write(format!("{src_dir}/big.jpg"), make_jpeg(1600, 1200, None)).unwrap();
    std::fs::write(format!("{src_dir}/wide.jpg"), make_jpeg(2000, 800, None)).unwrap();
    let ids: Vec<u64> = {
        let ctx = ctx(&app, "/", 1);
        ["big.jpg", "wide.jpg"]
            .iter()
            .map(|n| {
                let tmp = format!("{src_dir}/{n}.rs");
                std::fs::copy(format!("{src_dir}/{n}"), &tmp).unwrap();
                let mut up = FileUpload { name: n.to_string(), tmp_name: tmp, error: json!(0), ..Default::default() };
                rf_media::upload::media_handle_sideload(&ctx, &mut up, 0, None, &Map::new()).unwrap().unwrap()
            })
            .collect()
    };
    let mut rs = Vec::new();
    let c = ctx(&app, "/", 0);
    for id in [1u64, ids[0], ids[1]] {
        let ctx = &c;
        rf_media::bridges::set_current_post(ctx, Some(id));
        IN_LOOP.store(if id == 1 { 1 } else { 2 }, Ordering::SeqCst);
        rs.push(json!(ctx.capture(|| rf_media::embed_template::embed_content(ctx))));
        IN_LOOP.store(0, Ordering::SeqCst);
        rs.push(json!(ctx.capture(|| rf_media::embed_template::print_embed_sharing_dialog(ctx))));
    }
    {
        let ctx = ctx(&app, "/", 0);
        rs.push(json!(ctx.capture(|| rf_media::embed_template::embed_404(&ctx))));
        rs.push(json!(ctx.capture(|| rf_media::embed_template::print_embed_styles(&ctx))));
        rs.push(json!(ctx.capture(|| rf_media::embed_template::print_embed_scripts(&ctx))));
        rs.push(json!(rf_media::bridges::get_language_attributes(&ctx)));
    }
    let php = php_json(
        php_db,
        &format!(
            r#"require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/file.php'; require_once ABSPATH.'wp-admin/includes/image.php';
            $ids = array();
            foreach ( array( 'big.jpg', 'wide.jpg' ) as $n ) {{ $tmp = '{src_dir}/'.$n.'.php'; copy( '{src_dir}/'.$n, $tmp ); $ids[] = media_handle_sideload( array( 'name' => $n, 'tmp_name' => $tmp ), 0 ); }}
            wp_set_current_user( 0 );
            $o = array();
            foreach ( array( array( 'p' => 1 ), array( 'attachment_id' => $ids[0] ), array( 'attachment_id' => $ids[1] ) ) as $q ) {{
                $GLOBALS['wp_query'] = new WP_Query( $q ); $GLOBALS['wp_the_query'] = $GLOBALS['wp_query'];
                the_post();
                ob_start(); require ABSPATH . WPINC . '/theme-compat/embed-content.php'; $o[] = ob_get_clean();
                ob_start(); print_embed_sharing_dialog(); $o[] = ob_get_clean();
            }}
            ob_start(); require ABSPATH . WPINC . '/theme-compat/embed-404.php'; $o[] = ob_get_clean();
            ob_start(); @print_embed_styles(); $o[] = ob_get_clean();
            ob_start(); print_embed_scripts(); $o[] = ob_get_clean();
            $o[] = get_language_attributes();
            echo json_encode( $o );"#
        ),
    );
    let rs: Value = serde_json::from_str(&norm(&Value::Array(rs).to_string())).unwrap();
    let php: Value = serde_json::from_str(&norm(&php.to_string())).unwrap();
    let mut failures = Vec::new();
    for (i, (r, p)) in rs.as_array().unwrap().iter().zip(php.as_array().unwrap()).enumerate() {
        if r != p {
            failures.push(format!("#{i}:\n  rs : {r}\n  php: {p}"));
        }
    }
    assert_eq!(rs.as_array().unwrap().len(), php.as_array().unwrap().len());
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}
