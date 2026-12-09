//! Differential tests: non-image attachments (PDF / audio / video / text / GIF), EXIF + IPTC
//! metadata, attached galleries, playlists, media shortcodes bound to attachments,
//! attachment links / icons, `wp_prepare_attachment_for_js` and upload error paths —
//! Rust vs the reference PHP on identical database clones.
mod support;

use rf_core::{Map, Value, json};
use rf_media::upload::{FileUpload, UploadOverrides};
use support::*;

/// A JPEG with a rich EXIF block (camera, lens, exposure, dates, copyright) and an IPTC
/// (APP13 Photoshop 3.0) block with title, caption, credit, copyright and keywords.
fn make_exif_jpeg(w: u32, h: u32) -> Vec<u8> {
    use exif::experimental::Writer;
    use exif::{Field, In, Rational, Tag, Value as EV};
    let mut out = make_jpeg(w, h, None);
    let ascii = |s: &str| EV::Ascii(vec![s.as_bytes().to_vec()]);
    let fields = vec![
        Field { tag: Tag::Make, ifd_num: In::PRIMARY, value: ascii("Canon") },
        Field { tag: Tag::Model, ifd_num: In::PRIMARY, value: ascii("Canon EOS 5D") },
        Field { tag: Tag::ImageDescription, ifd_num: In::PRIMARY, value: ascii("EXIF description") },
        Field { tag: Tag::Artist, ifd_num: In::PRIMARY, value: ascii("Jane Exif") },
        Field { tag: Tag::Copyright, ifd_num: In::PRIMARY, value: ascii("(c) Jane") },
        Field { tag: Tag::DateTimeOriginal, ifd_num: In::PRIMARY, value: ascii("2021:03:04 05:06:07") },
        Field { tag: Tag::DateTimeDigitized, ifd_num: In::PRIMARY, value: ascii("2021:03:04 05:06:08") },
        Field { tag: Tag::ExposureTime, ifd_num: In::PRIMARY, value: EV::Rational(vec![Rational { num: 1, denom: 250 }]) },
        Field { tag: Tag::FNumber, ifd_num: In::PRIMARY, value: EV::Rational(vec![Rational { num: 28, denom: 10 }]) },
        Field { tag: Tag::FocalLength, ifd_num: In::PRIMARY, value: EV::Rational(vec![Rational { num: 50, denom: 1 }]) },
        Field { tag: Tag::PhotographicSensitivity, ifd_num: In::PRIMARY, value: EV::Short(vec![400]) },
        Field { tag: Tag::Orientation, ifd_num: In::PRIMARY, value: EV::Short(vec![1]) },
    ];
    let mut wr = Writer::new();
    for f in &fields {
        wr.push_field(f);
    }
    let mut tiff = std::io::Cursor::new(Vec::new());
    wr.write(&mut tiff, false).unwrap();
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff.into_inner());
    // IPTC IIM records.
    let mut iptc = Vec::new();
    let mut rec = |ds: u8, v: &str| {
        iptc.extend_from_slice(&[0x1C, 2, ds]);
        iptc.extend_from_slice(&(v.len() as u16).to_be_bytes());
        iptc.extend_from_slice(v.as_bytes());
    };
    rec(5, "IPTC Title");
    rec(120, "IPTC caption text");
    rec(80, "IPTC Byline");
    rec(110, "IPTC Credit");
    rec(116, "IPTC Copyright");
    rec(25, "alpha");
    rec(25, "beta");
    let mut app13 = b"Photoshop 3.0\0".to_vec();
    app13.extend_from_slice(b"8BIM");
    app13.extend_from_slice(&[0x04, 0x04, 0, 0]);
    app13.extend_from_slice(&(iptc.len() as u32).to_be_bytes());
    app13.extend_from_slice(&iptc);
    if iptc.len() % 2 == 1 {
        app13.push(0);
    }
    let mut segs = Vec::new();
    for (marker, body) in [(0xE1u8, app1), (0xEDu8, app13)] {
        segs.extend_from_slice(&[0xFF, marker]);
        segs.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        segs.extend_from_slice(&body);
    }
    out.splice(2..2, segs);
    out
}

fn make_gif(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 10, 255]));
    img.write_to(&mut out, image::ImageFormat::Gif).unwrap();
    out.into_inner()
}

fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("exif.jpg", make_exif_jpeg(1600, 1200)),
        ("doc.pdf", b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n".to_vec()),
        ("notes.txt", b"plain text here\n".to_vec()),
        ("anim.gif", make_gif(320, 200)),
        ("tall.png", make_png(300, 900, false)),
    ]
}

fn compare(label: &str, rs: &Value, php: &Value, failures: &mut Vec<String>) {
    let (a, b) = (rs.as_array().unwrap(), php.as_array().unwrap());
    if a.len() != b.len() {
        failures.push(format!("{label}: item count {} vs {}", a.len(), b.len()));
    }
    for (i, (r, p)) in a.iter().zip(b).enumerate() {
        if r != p {
            failures.push(format!("{label} #{i}:\n  rs : {}\n  php: {}", serde_json::to_string(r).unwrap(), serde_json::to_string(p).unwrap()));
        }
    }
}

#[test]
fn attachments_galleries_and_shortcodes_match_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_att_rs";
    let php_db = "rf_test_media_att_php";
    let rs_dir = temp_dir("att-rs");
    let php_dir = temp_dir("att-php");
    let src_dir = temp_dir("att-src");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |_| {});
    let fx = fixtures();
    for (n, b) in &fx {
        std::fs::write(format!("{src_dir}/{n}"), b).unwrap();
    }
    let mut failures = Vec::new();

    // 1. Sideload, attached to post 1.
    let mut rs = Vec::new();
    {
        let ctx = ctx(&app, "/", 1);
        for (n, b) in &fx {
            let tmp = format!("{src_dir}/{n}.rs.tmp");
            std::fs::copy(format!("{src_dir}/{n}"), &tmp).unwrap();
            let mut up = FileUpload { name: n.to_string(), tmp_name: tmp, error: json!(0), size: b.len() as i64, ..Default::default() };
            let id = rf_media::upload::media_handle_sideload(&ctx, &mut up, 1, None, &Map::new()).unwrap().expect("sideload");
            let meta = rf_models::attachments::wp_get_attachment_metadata(&ctx, id, false).unwrap().map(Value::Object).unwrap_or(Value::Bool(false));
            let file = rf_models::attachments::get_attached_file(&ctx, id, false).unwrap().unwrap_or_default();
            let p = rf_models::posts::get_post(&ctx, id).unwrap().unwrap();
            rs.push(json!([id, meta, file.replace(&rs_dir, "UPLOADS"), p.post_title, p.post_excerpt, p.post_content, p.post_mime_type, p.post_parent, p.guid]));
        }
    }
    let names: Vec<&str> = fx.iter().map(|f| f.0).collect();
    let php_up = php_json(
        php_db,
        &format!(
            r#"require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/file.php'; require_once ABSPATH.'wp-admin/includes/image.php';
            $out = array();
            foreach ( json_decode('{}') as $n ) {{
                $tmp = '{src_dir}/'.$n.'.php.tmp'; copy('{src_dir}/'.$n, $tmp);
                $id = media_handle_sideload( array( 'name' => $n, 'tmp_name' => $tmp ), 1 );
                if ( is_wp_error( $id ) ) {{ echo json_encode( $id->get_error_message() ); exit; }}
                $p = get_post( $id );
                $out[] = array( $id, wp_get_attachment_metadata( $id ), str_replace( '{php_dir}', 'UPLOADS', get_attached_file( $id ) ), $p->post_title, $p->post_excerpt, $p->post_content, $p->post_mime_type, $p->post_parent, $p->guid );
            }}
            echo json_encode( $out );"#,
            serde_json::to_string(&names).unwrap()
        ),
    );
    let mut rs = Value::Array(rs);
    let mut php_up = php_up;
    strip_filesizes(&mut rs);
    strip_filesizes(&mut php_up);
    let guid_fix = |v: &mut Value, dir: &str| {
        for item in v.as_array_mut().unwrap() {
            item[8] = json!(item[8].as_str().unwrap_or("").replace(dir, "UPLOADS"));
        }
    };
    guid_fix(&mut rs, &rs_dir);
    guid_fix(&mut php_up, &php_dir);
    compare("sideload", &rs, &php_up, &mut failures);
    let ids: Vec<u64> = rs.as_array().unwrap().iter().map(|r| r[0].as_u64().unwrap()).collect();
    let ids_csv = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    // Give two attachments captions/alt text (same SQL on both sides).
    for db in [rs_db, php_db] {
        sql(db, &format!("UPDATE wp_posts SET post_excerpt='Cap <b>one</b>' WHERE ID={}", ids[0]));
        sql(db, &format!("UPDATE wp_posts SET post_excerpt='Cap two', post_title='Anim & GIF' WHERE ID={}", ids[3]));
        sql(db, &format!("INSERT INTO wp_postmeta (post_id, meta_key, meta_value) VALUES ({}, '_wp_attachment_image_alt', 'Alt \"q\"')", ids[4]));
    }

    // 2. Markup.
    let probes_rs = {
        let ctx = ctx(&app, "/", 1);
        rf_media::bridges::set_current_post(&ctx, Some(1));
        let mut o = Vec::new();
        for id in &ids {
            for (size, icon) in [("thumbnail", true), ("medium", false), ("full", true)] {
                let sz = rf_media::sizes::size_from_value(&json!(size));
                o.push(json!(rf_media::img::wp_get_attachment_image(&ctx, *id, &sz, icon, &json!("")).unwrap()));
            }
            let sz = rf_media::sizes::size_from_value(&json!("medium"));
            o.push(json!(rf_media::img::wp_get_attachment_image(&ctx, *id, &sz, false, &json!({"class": "my-class", "loading": false, "decoding": "sync", "fetchpriority": "high", "data-x": "a\"b"})).unwrap()));
            o.push(json!(rf_media::img::wp_get_attachment_image(&ctx, *id, &sz, false, &json!("alt=Hello&sizes=50vw")).unwrap()));
            o.push(json!(rf_media::shortcodes::wp_get_attachment_link(&ctx, *id, &rf_media::sizes::size_from_value(&json!("thumbnail")), false, true, None, &json!("")).unwrap()));
            o.push(json!(rf_media::shortcodes::wp_get_attachment_link(&ctx, *id, &rf_media::sizes::size_from_value(&json!("none")), true, false, None, &json!("")).unwrap()));
            o.push(json!(rf_media::shortcodes::wp_get_attachment_link(&ctx, *id, &rf_media::sizes::size_from_value(&json!("medium")), false, false, Some("Text <i>x</i>"), &json!("")).unwrap()));
            o.push(json!(rf_models::attachments::wp_mime_type_icon(&ctx, &id.to_string(), ".png").unwrap()));
            o.push(rf_media::js::wp_get_attachment_thumb_url(&ctx, *id).unwrap().map(Value::from).unwrap_or(json!(false)));
        }
        for sc in [
            "[gallery]".to_string(),
            format!("[gallery ids=\"{ids_csv}\" link=\"none\" size=\"thumbnail\" columns=\"0\"]"),
            format!("[gallery ids=\"{ids_csv}\" orderby=\"ID\" order=\"DESC\" itemtag=\"li\" icontag=\"span\" captiontag=\"p\" columns=\"4\"]"),
            format!("[gallery id=\"1\" exclude=\"{}\" link=\"post\"]", ids[0]),
            format!("[gallery include=\"{},{}\" size=\"full\"]", ids[4], ids[0]),
            "[gallery ids=\"999999\"]".to_string(),
            format!("[playlist ids=\"{ids_csv}\"]"),
            "[playlist]".to_string(),
            format!("[gallery ids=\"{}\" link=\"file\" size=\"large\"]", ids[0]),
        ] {
            o.push(json!(rf_formatting::shortcodes::do_shortcode(&ctx, &sc, false)));
        }
        let url0 = rf_models::attachments::wp_get_attachment_url(&ctx, ids[0]).unwrap().unwrap();
        let url4 = rf_models::attachments::wp_get_attachment_url(&ctx, ids[4]).unwrap().unwrap();
        let content = format!(
            "<p><img src=\"{url0}\" alt=\"a\" class=\"alignnone size-large wp-image-{}\" /></p>\n<p><img src=\"{url4}\" class=\"wp-image-{}\" width=\"100\" height=\"300\" loading=\"eager\"></p>\n<img src=\"https://other.example/x.jpg\" width=\"10\" height=\"10\">\n<iframe src=\"https://www.youtube.com/embed/x\" width=\"560\" height=\"315\"></iframe>\n<iframe src=\"https://x.test/\"></iframe>\n<img src=\"{url0}\" srcset=\"a 1x\" class=\"wp-image-{}\">\n<img src=\"data:image/png;base64,xyz\" class=\"wp-image-{}\">",
            ids[0], ids[4], ids[0], ids[0]
        );
        for ctxname in ["the_content", "wp_get_attachment_image", "template", "widget_block_content"] {
            o.push(json!(rf_media::img::wp_filter_content_tags(&ctx, &content, Some(ctxname))));
        }
        o.push(json!(rf_media::shortcodes::get_media_embedded_in_content(&ctx, &content, None)));
        o.push(json!(rf_media::shortcodes::attachment_url_to_postid(&ctx, &url0).unwrap()));
        o.push(json!(rf_media::shortcodes::get_attached_media(&ctx, "image", 1).unwrap().keys().collect::<Vec<_>>()));
        o.push(json!(rf_media::shortcodes::get_attached_media(&ctx, "", 1).unwrap().keys().collect::<Vec<_>>()));
        o
    };
    let php_probes = php_json(
        php_db,
        &format!(
            r#"$ids = array({ids_csv}); $o = array(); $GLOBALS['post'] = get_post( 1 );
            foreach ( $ids as $id ) {{
                foreach ( array( array( 'thumbnail', true ), array( 'medium', false ), array( 'full', true ) ) as $s ) {{ $o[] = wp_get_attachment_image( $id, $s[0], $s[1] ); }}
                $o[] = wp_get_attachment_image( $id, 'medium', false, array( 'class' => 'my-class', 'loading' => false, 'decoding' => 'sync', 'fetchpriority' => 'high', 'data-x' => 'a"b' ) );
                $o[] = wp_get_attachment_image( $id, 'medium', false, 'alt=Hello&sizes=50vw' );
                $o[] = wp_get_attachment_link( $id, 'thumbnail', false, true );
                $o[] = wp_get_attachment_link( $id, 'none', true );
                $o[] = wp_get_attachment_link( $id, 'medium', false, false, 'Text <i>x</i>' );
                $o[] = wp_mime_type_icon( $id, '.png' );
                $o[] = wp_get_attachment_thumb_url( $id );
            }}
            $first = $ids[0]; $last = $ids[4];
            foreach ( array( '[gallery]', '[gallery ids="{ids_csv}" link="none" size="thumbnail" columns="0"]', '[gallery ids="{ids_csv}" orderby="ID" order="DESC" itemtag="li" icontag="span" captiontag="p" columns="4"]', "[gallery id=\"1\" exclude=\"$first\" link=\"post\"]", "[gallery include=\"$last,$first\" size=\"full\"]", '[gallery ids="999999"]', '[playlist ids="{ids_csv}"]', '[playlist]', "[gallery ids=\"$first\" link=\"file\" size=\"large\"]" ) as $sc ) {{ $o[] = do_shortcode( $sc ); }}
            $url0 = wp_get_attachment_url( $first ); $url4 = wp_get_attachment_url( $last );
            $content = "<p><img src=\"$url0\" alt=\"a\" class=\"alignnone size-large wp-image-$first\" /></p>\n<p><img src=\"$url4\" class=\"wp-image-$last\" width=\"100\" height=\"300\" loading=\"eager\"></p>\n<img src=\"https://other.example/x.jpg\" width=\"10\" height=\"10\">\n<iframe src=\"https://www.youtube.com/embed/x\" width=\"560\" height=\"315\"></iframe>\n<iframe src=\"https://x.test/\"></iframe>\n<img src=\"$url0\" srcset=\"a 1x\" class=\"wp-image-$first\">\n<img src=\"data:image/png;base64,xyz\" class=\"wp-image-$first\">";
            foreach ( array( 'the_content', 'wp_get_attachment_image', 'template', 'widget_block_content' ) as $c ) {{ $o[] = wp_filter_content_tags( $content, $c ); }}
            $o[] = get_media_embedded_in_content( $content );
            $o[] = attachment_url_to_postid( $url0 );
            $o[] = array_keys( get_attached_media( 'image', 1 ) );
            $o[] = array_keys( get_attached_media( '', 1 ) );
            echo json_encode( $o );"#
        ),
    );
    compare("markup", &Value::Array(probes_rs), &php_probes, &mut failures);

    // 3. wp_prepare_attachment_for_js.
    let ctx = ctx(&app, "/", 1);
    let mut rs_js = Value::Array(ids.iter().map(|id| rf_media::js::wp_prepare_attachment_for_js(&ctx, *id).unwrap().unwrap()).collect());
    let mut php_js = php_json(php_db, &format!("$o = array(); foreach ( array({ids_csv}) as $id ) {{ $o[] = wp_prepare_attachment_for_js( $id ); }} echo json_encode( $o );"));
    for v in [&mut rs_js, &mut php_js] {
        strip_filesizes(v);
        for item in v.as_array_mut().unwrap() {
            item["nonces"] = json!(null);
            item["date"] = json!(null);
            item["modified"] = json!(null);
        }
    }
    compare("prepare_for_js", &rs_js, &php_js, &mut failures);

    // 4. Upload error paths and wp_upload_bits.
    let mut rs_err = Vec::new();
    let cases: Vec<(&str, &[u8], i64, Value)> = vec![
        ("evil.exe", b"MZ\x90\x00", 4, json!(0)),
        ("fake.jpg", b"not an image at all", 19, json!(0)),
        ("empty.txt", b"", 0, json!(0)),
        ("big.txt", b"x", 1, json!(1)),
        ("partial.txt", b"x", 1, json!(3)),
        ("none.txt", b"x", 1, json!(4)),
        ("script.php", b"<?php", 5, json!(0)),
        ("ok file.txt", b"hello", 5, json!(0)),
    ];
    for (n, b, size, err) in &cases {
        let tmp = format!("{src_dir}/{n}.rs.err");
        std::fs::write(&tmp, b).unwrap();
        let mut up = FileUpload { name: n.to_string(), tmp_name: tmp, error: err.clone(), size: *size, ..Default::default() };
        let mut r = rf_media::upload::wp_handle_sideload(&ctx, &mut up, &UploadOverrides::no_form_test(), None);
        if let Some(f) = r.get("file").and_then(Value::as_str).map(|f| f.replace(&rs_dir, "UPLOADS")) {
            r["file"] = json!(f);
        }
        rs_err.push(r);
    }
    for (n, b) in [("bits.txt", &b"hello bits"[..]), ("bits.php", &b"<?php"[..]), ("bits.png", &make_png(5, 5, false)[..])] {
        let mut r = rf_media::upload::wp_upload_bits(&ctx, n, b, Some("2020-05-06 07:08:09"));
        if let Some(f) = r.get("file").and_then(Value::as_str).map(|f| f.replace(&rs_dir, "UPLOADS")) {
            r["file"] = json!(f);
        }
        rs_err.push(r);
    }
    let cases_php: Vec<Value> = cases.iter().map(|(n, _, size, err)| json!([n, size, err])).collect();
    for (n, b, _, _) in &cases {
        std::fs::write(format!("{src_dir}/{n}.php.err"), b).unwrap();
    }
    std::fs::write(format!("{src_dir}/png5"), make_png(5, 5, false)).unwrap();
    let php_err = php_json(
        php_db,
        &format!(
            r#"require_once ABSPATH.'wp-admin/includes/file.php'; $o = array();
            foreach ( json_decode('{}') as $c ) {{
                $f = array( 'name' => $c[0], 'tmp_name' => '{src_dir}/'.$c[0].'.php.err', 'size' => $c[1], 'error' => $c[2] );
                $r = wp_handle_sideload( $f, array( 'test_form' => false ) );
                if ( isset( $r['file'] ) ) {{ $r['file'] = str_replace( '{php_dir}', 'UPLOADS', $r['file'] ); }}
                $o[] = $r;
            }}
            foreach ( array( array( 'bits.txt', 'hello bits' ), array( 'bits.php', '<?php' ), array( 'bits.png', file_get_contents( '{src_dir}/png5' ) ) ) as $b ) {{
                $r = wp_upload_bits( $b[0], null, $b[1], '2020-05-06 07:08:09' );
                if ( isset( $r['file'] ) ) {{ $r['file'] = str_replace( '{php_dir}', 'UPLOADS', $r['file'] ); }}
                $o[] = $r;
            }}
            echo json_encode( $o );"#,
            serde_json::to_string(&cases_php).unwrap(),
        ),
    );
    let rs_err = Value::Array(rs_err).to_string().replace(&rs_dir, "UPLOADS");
    let php_err_s = php_err.to_string().replace(&php_dir, "UPLOADS");
    compare("upload errors", &serde_json::from_str(&rs_err).unwrap(), &serde_json::from_str(&php_err_s).unwrap(), &mut failures);

    if !failures.is_empty() {
        panic!("{} mismatches:\n{}", failures.len(), failures.join("\n"));
    }
}
