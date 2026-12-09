//! Differential tests for wp-admin/includes/image-edit.php and image.php editing helpers:
//! `wp_save_image()` (history: rotate / flip / crop, scale), `wp_restore_image()`,
//! `wp_crop_image()`, `wp_update_image_subsizes()` / `wp_get_missing_image_subsizes()`.
mod support;

use regex::Regex;
use rf_core::http::Request;
use rf_core::{Ctx, Map, Value, json};
use rf_media::upload::FileUpload;
use support::*;

/// `-e1234567890123` edit suffixes depend on time() and rand(): normalize them.
fn norm(s: &str, dir: &str) -> String {
    let s = s.replace(dir, "UPLOADS");
    let s = Regex::new(r"-e[0-9]{13,}").unwrap().replace_all(&s, "-eSUFFIX").into_owned();
    Regex::new(r#""([a-z_]+)-[0-9]{13,}""#).unwrap().replace_all(&s, "\"$1-SUFFIX\"").into_owned()
}

fn edit_request(params: &[(&str, &str)]) -> Request {
    let mut req = Request::get("/wp-admin/admin-ajax.php");
    req.method = "POST".into();
    req.host = "127.0.0.1:8081".into();
    let mut m = Map::new();
    for (k, v) in params {
        m.insert(k.to_string(), json!(v));
    }
    req.post = Value::Object(m);
    req
}

#[test]
fn image_edit_save_restore_crop_match_php() {
    if !available() {
        return;
    }
    let rs_db = "rf_test_media_edit_rs";
    let php_db = "rf_test_media_edit_php";
    let rs_dir = temp_dir("edit-rs");
    let php_dir = temp_dir("edit-php");
    let src_dir = temp_dir("edit-src");
    drop(clone_db(php_db, &php_dir));
    let app = build_app(clone_db(rs_db, &rs_dir), |_| {});
    std::fs::write(format!("{src_dir}/edit.jpg"), make_jpeg(1200, 900, None)).unwrap();
    std::fs::write(format!("{src_dir}/edit2.png"), make_png(800, 500, false)).unwrap();

    let steps: Vec<Vec<(&str, &str)>> = vec![
        vec![("history", r#"[{"r":-90},{"r":-90},{"r":-90}]"#), ("target", "all"), ("do", "save")],
        vec![("history", r#"[{"f":1},{"c":{"x":10,"y":20,"w":300,"h":200}}]"#), ("target", "all"), ("do", "save")],
        vec![("do", "scale"), ("fwidth", "450"), ("fheight", "600"), ("target", "all")],
        vec![("do", "scale"), ("fwidth", "4500"), ("fheight", "6000"), ("target", "all")],
        vec![("target", "all"), ("do", "save")],
        vec![("history", r#"[{"type":"rotate","angle":180}]"#), ("target", "full"), ("context", "edit-attachment")],
    ];

    // Rust.
    let mut rs = Vec::new();
    let (id, id2) = {
        let ctx = ctx(&app, "/", 1);
        let mut ids = Vec::new();
        for n in ["edit.jpg", "edit2.png"] {
            let tmp = format!("{src_dir}/{n}.rs.tmp");
            std::fs::copy(format!("{src_dir}/{n}"), &tmp).unwrap();
            let mut up = FileUpload { name: n.into(), tmp_name: tmp, error: json!(0), ..Default::default() };
            ids.push(rf_media::upload::media_handle_sideload(&ctx, &mut up, 0, None, &Map::new()).unwrap().unwrap());
        }
        (ids[0], ids[1])
    };
    let snapshot = |ctx: &Ctx, id: u64| -> Value {
        json!([
            rf_models::attachments::wp_get_attachment_metadata(ctx, id, false).unwrap().map(Value::Object).unwrap_or(Value::Null),
            rf_models::meta::get_post_meta(ctx, id, "_wp_attachment_backup_sizes", true).unwrap(),
            rf_models::attachments::get_attached_file(ctx, id, false).unwrap(),
        ])
    };
    for step in &steps {
        let c = Ctx::new(app.clone(), edit_request(step));
        c.set_current_user_id(1);
        let r = rf_media::image_edit::wp_save_image(&c, id).unwrap();
        rs.push(r);
        rs.push(snapshot(&c, id));
    }
    {
        let c = ctx(&app, "/", 1);
        rs.push(rf_media::image_edit::wp_restore_image(&c, id).unwrap());
        rs.push(snapshot(&c, id));
        rs.push(rf_media::image_edit::wp_restore_image(&c, id2).unwrap());
        let cropped = rf_media::admin_image::wp_crop_image(&c, &id2.to_string(), 100.0, 50.0, 400.0, 300.0, 200.0, 150.0, false, None).unwrap().unwrap();
        rs.push(json!(cropped));
        rs.push(json!(rf_media::imagesize::getimagesize(&cropped, None).map(|s| [s.width, s.height])));
        let cropped2 = rf_media::admin_image::wp_crop_image(&c, &format!("{rs_dir}/x/../{}", "nothing.jpg"), 0.0, 0.0, 10.0, 10.0, 5.0, 5.0, false, None).unwrap();
        rs.push(json!(cropped2.err().map(|e| e.get_error_code().to_string())));
        // Remove two sub-sizes, then regenerate the missing ones.
        rf_core::options::update_option(&c, "medium_large_size_w", json!(0), None).unwrap();
        let mut meta = rf_models::attachments::wp_get_attachment_metadata(&c, id2, false).unwrap().unwrap();
        meta["sizes"].as_object_mut().unwrap().shift_remove("medium");
        rf_models::attachments::wp_update_attachment_metadata(&c, id2, Value::Object(meta)).unwrap();
        rs.push(Value::Object(rf_media::admin_image::wp_get_missing_image_subsizes(&c, id2).unwrap()));
        rs.push(match rf_media::admin_image::wp_update_image_subsizes(&c, id2).unwrap() {
            Ok(m) => Value::Object(m),
            Err(e) => json!(e.get_error_code()),
        });
        rs.push(json!(rf_media::admin_image::wp_get_original_image_path(&c, id2, false).unwrap()));
        rs.push(json!(rf_media::admin_image::file_is_displayable_image(&c, &cropped)));
        rs.push(json!(rf_media::admin_image::file_is_valid_image(&c, &format!("{src_dir}/edit.jpg"))));
    }

    // PHP.
    let steps_json = serde_json::to_string(&steps.iter().map(|s| s.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<String, Value>>()).collect::<Vec<_>>()).unwrap();
    let code = format!(
        r#"require_once ABSPATH.'wp-admin/includes/media.php'; require_once ABSPATH.'wp-admin/includes/file.php'; require_once ABSPATH.'wp-admin/includes/image.php'; require_once ABSPATH.'wp-admin/includes/image-edit.php';
        $ids = array();
        foreach ( array( 'edit.jpg', 'edit2.png' ) as $n ) {{ $tmp = '{src_dir}/'.$n.'.php.tmp'; copy( '{src_dir}/'.$n, $tmp ); $ids[] = media_handle_sideload( array( 'name' => $n, 'tmp_name' => $tmp ), 0 ); }}
        list( $id, $id2 ) = $ids;
        $snap = function( $id ) {{ return array( wp_get_attachment_metadata( $id ), get_post_meta( $id, '_wp_attachment_backup_sizes', true ), get_attached_file( $id ) ); }};
        $o = array();
        foreach ( json_decode( '{steps_json}', true ) as $step ) {{
            $_REQUEST = $step; $_POST = $step;
            $o[] = wp_save_image( $id );
            $o[] = $snap( $id );
        }}
        $_REQUEST = array(); $_POST = array();
        $o[] = wp_restore_image( $id );
        $o[] = $snap( $id );
        $o[] = wp_restore_image( $id2 );
        $c = wp_crop_image( $id2, 100, 50, 400, 300, 200, 150 );
        $o[] = $c;
        $s = getimagesize( $c ); $o[] = array( $s[0], $s[1] );
        $c2 = wp_crop_image( '{php_dir}/x/../nothing.jpg', 0, 0, 10, 10, 5, 5 );
        $o[] = is_wp_error( $c2 ) ? $c2->get_error_code() : $c2;
        update_option( 'medium_large_size_w', 0 );
        $meta = wp_get_attachment_metadata( $id2 ); unset( $meta['sizes']['medium'] ); wp_update_attachment_metadata( $id2, $meta );
        $o[] = wp_get_missing_image_subsizes( $id2 );
        $u = wp_update_image_subsizes( $id2 ); $o[] = is_wp_error( $u ) ? $u->get_error_code() : $u;
        $o[] = wp_get_original_image_path( $id2 );
        $o[] = file_is_displayable_image( $c );
        $o[] = file_is_valid_image( '{src_dir}/edit.jpg' );
        echo json_encode( $o );"#
    );
    let php = php_json(php_db, &code);
    let mut rs = Value::Array(rs);
    let mut php = php;
    strip_filesizes(&mut rs);
    strip_filesizes(&mut php);
    let rs: Value = serde_json::from_str(&norm(&rs.to_string(), &rs_dir)).unwrap();
    let php: Value = serde_json::from_str(&norm(&php.to_string(), &php_dir)).unwrap();
    let mut failures = Vec::new();
    for (i, (r, p)) in rs.as_array().unwrap().iter().zip(php.as_array().unwrap()).enumerate() {
        if r != p {
            failures.push(format!("#{i}:\n  rs : {r}\n  php: {p}"));
        }
    }
    assert_eq!(rs.as_array().unwrap().len(), php.as_array().unwrap().len());
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}
