//! Differential tests: MIME/extension checks, unique file names, audio/video shortcodes,
//! embeds (offline), oEmbed discovery/response data — Rust vs the reference PHP.
mod support;

use regex::Regex;
use rf_core::{Value, json};
use support::*;

fn normalize_secrets(s: &str) -> String {
    let re = Regex::new(r"(secret[=\x22: ]+\\?\x22?)[A-Za-z0-9]{10}").unwrap();
    let s = re.replace_all(s, "${1}SECRET").into_owned();
    Regex::new(r"data-secret=(\\?\x22)[A-Za-z0-9]{10}").unwrap().replace_all(&s, "data-secret=${1}SECRET").into_owned()
}

#[test]
fn filetype_checks_and_unique_filenames_match_php() {
    if !available() {
        return;
    }
    let db_rs = "rf_test_media_ft_rs";
    let db_php = "rf_test_media_ft_php";
    let dir = temp_dir("ft");
    drop(clone_db(db_php, &dir));
    let app = build_app(clone_db(db_rs, &dir), |_| {});
    let jpeg = make_jpeg(20, 10, None);
    let png = make_png(20, 10, false);
    let webp = make_webp(8, 8);
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("photo.jpg", jpeg.clone()),
        ("photo.jpeg", jpeg.clone()),
        ("photo.png", jpeg.clone()),
        ("image.jpg", png.clone()),
        ("image.gif", png.clone()),
        ("pic.webp", webp.clone()),
        ("pic.jpg", webp.clone()),
        ("notes.txt", b"plain text here\n".to_vec()),
        ("notes.jpg", b"plain text here\n".to_vec()),
        ("data.csv", b"a,b,c\n1,2,3\n".to_vec()),
        ("doc.pdf", b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n".to_vec()),
        ("page.html", b"<!DOCTYPE html><html><body>x</body></html>".to_vec()),
        ("script.php", b"<?php echo 1;".to_vec()),
        ("archive.zip", b"PK\x03\x04\x14\x00\x00\x00\x00\x00".to_vec()),
        ("song.mp3", b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec()),
        ("noext", b"hello".to_vec()),
        ("UPPER.JPG", jpeg.clone()),
        ("vector.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec()),
        ("sheet.xlsx", b"PK\x03\x04\x14\x00\x06\x00".to_vec()),
        ("movie.mp4", b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom".to_vec()),
        ("icon.ico", vec![0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0]),
    ];
    let src = format!("{dir}/src");
    std::fs::create_dir_all(&src).unwrap();
    for (n, b) in &files {
        std::fs::write(format!("{src}/{n}"), b).unwrap();
    }
    let ctx = ctx(&app, "/", 1);
    let mut rs = Vec::new();
    for (n, _) in &files {
        let r = rf_media::upload::wp_check_filetype_and_ext(&ctx, &format!("{src}/{n}"), n, None);
        rs.push(r.to_value());
    }
    // wp_unique_filename collisions.
    let ud = format!("{dir}/uniq");
    std::fs::create_dir_all(&ud).unwrap();
    for f in ["a.jpg", "a-150x150.jpg", "b-scaled.jpg", "c.png", "d-1.jpg", "d.jpg", "e.webp", "f-rotated.jpg", "g-300x200.png"] {
        std::fs::write(format!("{ud}/{f}"), b"x").unwrap();
    }
    let names = ["a.jpg", "A.jpg", "b.jpg", "b-scaled.jpg", "c.jpg", "c.png", "d.jpg", "e.jpg", "f.jpg", "g.png", "g-300x200.png", "new file (1).JPG", "h.tar.gz", "über.jpg"];
    for n in names {
        rs.push(json!(rf_media::upload::wp_unique_filename(&ctx, &ud, n, None)));
    }
    let rs = Value::Array(rs);
    let file_names: Vec<&str> = files.iter().map(|f| f.0).collect();
    let code = format!(
        r#"require_once ABSPATH.'wp-admin/includes/file.php'; $o = array();
        foreach ( json_decode('{}') as $n ) {{ $o[] = wp_check_filetype_and_ext( '{src}/'.$n, $n ); }}
        foreach ( json_decode('{}') as $n ) {{ $o[] = wp_unique_filename( '{ud}', $n ); }}
        echo json_encode( $o );"#,
        serde_json::to_string(&file_names).unwrap(),
        serde_json::to_string(&names).unwrap().replace('\'', "\\'"),
    );
    let php = php_json(db_php, &code);
    assert_eq!(rs.as_array().unwrap().len(), php.as_array().unwrap().len(), "item count");
    for (i, (r, p)) in rs.as_array().unwrap().iter().zip(php.as_array().unwrap()).enumerate() {
        let label = file_names.get(i).copied().unwrap_or_else(|| names[i - file_names.len()]);
        assert_eq!(r, p, "#{i} {label}");
    }
}

#[test]
fn media_shortcodes_and_embeds_match_php() {
    if !available() {
        return;
    }
    let db_rs = "rf_test_media_sc_rs";
    let db_php = "rf_test_media_sc_php";
    let dir = temp_dir("sc");
    drop(clone_db(db_php, &dir));
    let app = build_app(clone_db(db_rs, &dir), |b| {
        let br = b.registry::<rf_media::MediaBridges>();
        br.is_singular = Some(std::sync::Arc::new(|_| true));
    });
    let ctx = ctx(&app, "/", 1);
    let shortcodes = [
        r#"[audio src="http://example.com/a.mp3"]"#,
        r#"[audio mp3="http://example.com/a.mp3" ogg="http://example.com/a.ogg" loop="on" autoplay="1" preload="auto"]"#,
        r#"[video src="http://example.com/v.mp4" width="640" height="360" poster="http://example.com/p.jpg"]"#,
        r#"[video mp4="http://example.com/v.mp4" webm="http://example.com/v.webm" width="1200" height="600"]"#,
        r#"[video src="https://www.youtube.com/watch?v=abc123"]"#,
        r#"[caption id="x1" align="aligncenter" width="500" caption="Hello & <b>bold</b>"]<a href="/x"><img src="a.jpg" width="500" height="300" /></a>[/caption]"#,
        r#"[caption width="0"]<img src="a.jpg" />[/caption]"#,
    ];
    let mut rs = Vec::new();
    for s in shortcodes {
        rs.push(json!(rf_formatting::shortcodes::do_shortcode(&ctx, s, false)));
    }
    let content = "<p>Intro</p>\nhttp://example.invalid/some/page\n\n<p>https://example.com/music/track.mp3</p>\n\n[embed width=\"400\"]https://example.com/clip.mp4[/embed]\n\n[embed]http://example.invalid/other[/embed]\n\nText http://example.invalid/inline stays.\n";
    let embedded = rf_media::embed::autoembed(&ctx, &rf_media::embed::run_shortcode(&ctx, content));
    rs.push(json!(embedded));
    rs.push(json!(rf_formatting::shortcodes::do_shortcode(&ctx, &embedded, false)));
    rs.push(json!(rf_media::embed::wp_embed_defaults(&ctx, "")));
    // oEmbed discovery and response data for post 1.
    rf_media::bridges::set_current_post(&ctx, Some(1));
    ctx.ob_start();
    rf_media::embed::wp_oembed_add_discovery_links(&ctx);
    rs.push(json!(ctx.ob_get_clean().unwrap_or_default()));
    rs.push(json!(rf_media::embed::get_post_embed_url(&ctx, 1)));
    rs.push(json!(rf_media::embed::get_oembed_endpoint_url(&ctx, "http://127.0.0.1:8081/?p=1", "xml")));
    let data = rf_media::embed::get_oembed_response_data(&ctx, 1, 600).unwrap();
    rs.push(json!(normalize_secrets(&serde_json::to_string(&data).unwrap())));
    rs.push(json!(rf_media::embed::_oembed_create_xml(&ctx, &json!({"version": "1.0", "title": "Tom's \"x\" & <b>", "n": 5, "list": ["a", "b"]}))));
    let rich = "<blockquote><a href=\"https://x.test/p\">P</a></blockquote><script>alert(1)</script><iframe src=\"https://x.test/embed\" width=\"500\" height=\"300\" onload=\"x()\" Title=\"Hi\"></iframe>";
    let r = rf_media::embed::wp_filter_oembed_iframe_title_attribute(&ctx, json!(rich), &json!({"type": "rich", "title": "Data title"}), "https://x.test/p");
    rs.push(r.clone());
    let r2 = rf_media::embed::wp_filter_oembed_result(&ctx, r, &json!({"type": "rich"}), "https://x.test/p");
    rs.push(json!(normalize_secrets(&rf_core::php::to_php_string(&r2))));
    rs.push(json!(rf_media::oembed::_strip_newlines("<div>\n<pre>a\n b</pre>\n</div>")));
    rs.push(json!(rf_media::oembed::get_provider(&ctx, "https://www.youtube.com/watch?v=x", false)));
    rs.push(json!(rf_media::oembed::get_provider(&ctx, "https://vimeo.com/12345", false)));
    rs.push(json!(rf_media::oembed::get_provider(&ctx, "https://example.com/x", false)));
    rf_media::oembed::wp_oembed_add_provider(&ctx, "http://www.example.org/videos/*", "https://example.org/oembed/{format}", false);
    rs.push(json!(rf_media::oembed::get_provider(&ctx, "https://www.example.org/videos/123", false)));
    rs.push(json!(rf_media::oembed::get_provider(&ctx, "http://www.example.org/other/123", false)));
    let rs = Value::Array(rs);

    let code = format!(
        r#"global $wp_embed; $o = array();
        foreach ( json_decode('{sc}') as $s ) {{ $o[] = do_shortcode( $s ); }}
        $content = json_decode('{content}');
        $e = $wp_embed->autoembed( $wp_embed->run_shortcode( $content ) );
        $o[] = $e; $o[] = do_shortcode( $e );
        $o[] = wp_embed_defaults();
        $GLOBALS['wp_query'] = new WP_Query( array( 'p' => 1 ) ); $GLOBALS['wp_the_query'] = $GLOBALS['wp_query']; $GLOBALS['post'] = get_post( 1 ); setup_postdata( $GLOBALS['post'] );
        ob_start(); wp_oembed_add_discovery_links(); $o[] = ob_get_clean();
        $o[] = get_post_embed_url( 1 );
        $o[] = get_oembed_endpoint_url( 'http://127.0.0.1:8081/?p=1', 'xml' );
        $o[] = get_oembed_response_data( 1, 600 );
        $o[] = _oembed_create_xml( array( 'version' => '1.0', 'title' => 'Tom\'s "x" & <b>', 'n' => 5, 'list' => array( 'a', 'b' ) ) );
        $rich = json_decode('{rich}');
        $r = wp_filter_oembed_iframe_title_attribute( $rich, (object) array( 'type' => 'rich', 'title' => 'Data title' ), 'https://x.test/p' );
        $o[] = $r;
        $o[] = wp_filter_oembed_result( $r, (object) array( 'type' => 'rich' ), 'https://x.test/p' );
        $oe = _wp_oembed_get_object();
        $o[] = $oe->_strip_newlines( "<div>\n<pre>a\n b</pre>\n</div>", null, '' );
        foreach ( array( 'https://www.youtube.com/watch?v=x', 'https://vimeo.com/12345', 'https://example.com/x' ) as $u ) {{ $p = $oe->get_provider( $u, array( 'discover' => false ) ); $o[] = $p ? $p : null; }}
        wp_oembed_add_provider( 'http://www.example.org/videos/*', 'https://example.org/oembed/{{format}}', false );
        foreach ( array( 'https://www.example.org/videos/123', 'http://www.example.org/other/123' ) as $u ) {{ $p = $oe->get_provider( $u, array( 'discover' => false ) ); $o[] = $p ? $p : null; }}
        echo json_encode( $o );"#,
        sc = serde_json::to_string(&shortcodes).unwrap().replace('\\', "\\\\").replace('\'', "\\'"),
        content = serde_json::to_string(content).unwrap().replace('\\', "\\\\").replace('\'', "\\'"),
        rich = serde_json::to_string(rich).unwrap().replace('\\', "\\\\").replace('\'', "\\'"),
    );
    let mut php = php_json(db_php, &code);
    // Normalize PHP's random secrets the same way, and the host (wp-php serves 8082 links
    // only for $_SERVER-derived URLs; home/siteurl are 8081 in both clones).
    let arr = php.as_array_mut().unwrap();
    let idx_data = shortcodes.len() + 6;
    arr[idx_data] = json!(normalize_secrets(&serde_json::to_string(&arr[idx_data]).unwrap()));
    let idx_r2 = shortcodes.len() + 9;
    arr[idx_r2] = json!(normalize_secrets(&rf_core::php::to_php_string(&arr[idx_r2])));
    assert_eq!(rs.as_array().unwrap().len(), php.as_array().unwrap().len(), "item count");
    for (i, (r, p)) in rs.as_array().unwrap().iter().zip(php.as_array().unwrap()).enumerate() {
        assert_eq!(r, p, "item #{i}");
    }
    // Both sides cached the failed lookups as `{{unknown}}` oembed_cache posts.
    let q = "SELECT post_name, post_content, post_status FROM wp_posts WHERE post_type='oembed_cache' ORDER BY post_name";
    let rows = |db: &str| -> Vec<(String, String, String)> {
        let cfg = rf_core::testing::test_config(db);
        let conn = rf_core::db::Db::connect(&cfg).unwrap();
        conn.get_results(q, rf_core::db::params(&[] as &[String])).unwrap().iter().map(|r| (r.s("post_name").to_string(), r.s("post_content").to_string(), r.s("post_status").to_string())).collect()
    };
    let (a, b) = (rows(db_rs), rows(db_php));
    eprintln!("oembed_cache rows: {a:?}\nembedded: {}", rs[shortcodes.len()]);
    assert_eq!(a, b);
}
