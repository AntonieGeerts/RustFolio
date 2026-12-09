//! Differential tests: uploads (sideload) → files, metadata, markup, JSON against PHP.
mod support;

use rf_core::{Map, Value, json};
use rf_media::upload::FileUpload;
use support::*;

struct Fixture {
    name: &'static str,
    bytes: Vec<u8>,
}

fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture { name: "Photo Big.jpg", bytes: make_jpeg(3000, 2000, None) },
        Fixture { name: "rotated.jpg", bytes: make_jpeg(1200, 800, Some(6)) },
        Fixture { name: "small.png", bytes: make_png(400, 300, false) },
        Fixture { name: "alpha.png", bytes: make_png(1100, 700, true) },
        Fixture { name: "pic.webp", bytes: make_webp(900, 1300) },
        Fixture { name: "photo-big.jpg", bytes: make_jpeg(800, 600, None) },
    ]
}

fn list_files(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(base: &std::path::Path, d: &std::path::Path, out: &mut Vec<String>) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else {
                    out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
                }
            }
        }
    }
    walk(std::path::Path::new(dir), std::path::Path::new(dir), &mut out);
    out.sort();
    out
}

#[test]
fn sideload_metadata_and_markup_match_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_up_rs";
    let php_db = "rf_test_media_up_php";
    let rs_dir = temp_dir("up-rs");
    let php_dir = temp_dir("up-php");
    let src_dir = temp_dir("up-src");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |_| {});

    let fx = fixtures();
    for f in &fx {
        std::fs::write(format!("{src_dir}/{}", f.name), &f.bytes).unwrap();
    }

    // Rust side.
    let mut rs_results = Vec::new();
    {
        let ctx = ctx(&app, "/", 1);
        for f in &fx {
            let tmp = format!("{src_dir}/{}.rs.tmp", f.name);
            std::fs::copy(format!("{src_dir}/{}", f.name), &tmp).unwrap();
            let mut up = FileUpload { name: f.name.to_string(), tmp_name: tmp, error: json!(0), size: f.bytes.len() as i64, ..Default::default() };
            let id = rf_media::upload::media_handle_sideload(&ctx, &mut up, 0, None, &Map::new()).unwrap().expect("sideload");
            let meta = rf_models::attachments::wp_get_attachment_metadata(&ctx, id, false).unwrap().map(Value::Object).unwrap_or(Value::Null);
            let file = rf_models::attachments::get_attached_file(&ctx, id, false).unwrap().unwrap_or_default();
            rs_results.push(json!([id, meta, file.replace(&rs_dir, "UPLOADS")]));
        }
    }

    // PHP side.
    let names: Vec<&str> = fx.iter().map(|f| f.name).collect();
    let code = format!(
        r#"require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/file.php'; require_once ABSPATH.'wp-admin/includes/image.php';
        $out = array();
        foreach ( json_decode('{}') as $n ) {{
            $tmp = '{src_dir}/'.$n.'.php.tmp'; copy('{src_dir}/'.$n, $tmp);
            $id = media_handle_sideload( array( 'name' => $n, 'tmp_name' => $tmp ), 0 );
            if ( is_wp_error( $id ) ) {{ echo json_encode( $id->get_error_message() ); exit; }}
            $out[] = array( $id, wp_get_attachment_metadata( $id ), str_replace( '{php_dir}', 'UPLOADS', get_attached_file( $id ) ) );
        }}
        echo json_encode( $out );"#,
        serde_json::to_string(&names).unwrap()
    );
    let php_results = php_json(php_db, &code);

    let mut a = Value::Array(rs_results);
    let mut b = php_results;
    strip_filesizes(&mut a);
    strip_filesizes(&mut b);
    // PHP's image_meta comes from exif_read_data(); compare only the keys WordPress fills.
    assert_eq!(a, b, "attachment ids / metadata / attached files");
    assert_eq!(list_files(&rs_dir), list_files(&php_dir), "files written to the upload dir");

    // Markup and JSON for the uploaded attachments.
    let ids: Vec<u64> = a.as_array().unwrap().iter().map(|r| r[0].as_u64().unwrap()).collect();
    let ids_csv = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let ctx = ctx(&app, "/", 1);
    let mut rs_markup = Vec::new();
    for id in &ids {
        for size in [json!("thumbnail"), json!("medium"), json!("large"), json!("full"), json!([300, 200])] {
            let sz = rf_media::sizes::size_from_value(&size);
            rs_markup.push(json!(rf_media::img::wp_get_attachment_image(&ctx, *id, &sz, false, &json!("")).unwrap()));
        }
        let url = rf_models::attachments::wp_get_attachment_url(&ctx, *id).unwrap().unwrap_or_default();
        let content = format!("<p><img src=\"{url}\" class=\"wp-image-{id}\" alt=\"x\"></p>\n<p><img class=\"size-medium wp-image-{id}\" src=\"{url}\"/></p>");
        rs_markup.push(json!(rf_media::img::wp_filter_content_tags(&ctx, &content, Some("the_content"))));
    }
    let gallery = format!("[gallery ids=\"{ids_csv}\" columns=\"2\" size=\"medium\" link=\"file\"]");
    rs_markup.push(json!(rf_formatting::shortcodes::do_shortcode(&ctx, &gallery, false)));
    let caption = format!("[caption id=\"attachment_{}\" align=\"alignright\" width=\"300\"]<img class=\"wp-image-{}\" src=\"x.jpg\" width=\"300\" height=\"200\" /> A caption[/caption]", ids[0], ids[0]);
    rs_markup.push(json!(rf_formatting::shortcodes::do_shortcode(&ctx, &caption, false)));

    let code = format!(
        r#"$ids = array({ids_csv}); $out = array();
        foreach ( $ids as $id ) {{
            foreach ( array( 'thumbnail', 'medium', 'large', 'full', array( 300, 200 ) ) as $s ) {{ $out[] = wp_get_attachment_image( $id, $s ); }}
            $url = wp_get_attachment_url( $id );
            $out[] = wp_filter_content_tags( "<p><img src=\"$url\" class=\"wp-image-$id\" alt=\"x\"></p>\n<p><img class=\"size-medium wp-image-$id\" src=\"$url\"/></p>", 'the_content' );
        }}
        $out[] = do_shortcode( '[gallery ids="{ids_csv}" columns="2" size="medium" link="file"]' );
        $out[] = do_shortcode( '{caption}' );
        echo json_encode( $out );"#,
        caption = caption.replace('\'', "\\'")
    );
    let php_markup = php_json(php_db, &code);
    let rs_markup = Value::Array(rs_markup);
    for (i, (r, p)) in rs_markup.as_array().unwrap().iter().zip(php_markup.as_array().unwrap()).enumerate() {
        assert_eq!(r, p, "markup #{i}");
    }

    // wp_prepare_attachment_for_js (nonces depend on the session; dates are equal).
    let mut rs_js = Vec::new();
    for id in &ids {
        rs_js.push(rf_media::js::wp_prepare_attachment_for_js(&ctx, *id).unwrap().unwrap());
    }
    let mut rs_js = Value::Array(rs_js);
    let mut php_js = php_json(php_db, &format!("$o = array(); foreach ( array({ids_csv}) as $id ) {{ $o[] = wp_prepare_attachment_for_js( $id ); }} echo json_encode( $o );"));
    for v in [&mut rs_js, &mut php_js] {
        strip_filesizes(v);
        for item in v.as_array_mut().unwrap() {
            item["nonces"] = json!(null);
            // Upload times differ by the seconds between the two runs.
            item["date"] = json!(null);
            item["modified"] = json!(null);
        }
    }
    for (i, (r, p)) in rs_js.as_array().unwrap().iter().zip(php_js.as_array().unwrap()).enumerate() {
        assert_eq!(r, p, "wp_prepare_attachment_for_js #{i}");
    }
}
