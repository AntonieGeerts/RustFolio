//! The wp-admin/async-upload.php route (plupload `action=upload-attachment`).
mod support;

use rf_core::http::{Request, UploadedFile};
use rf_core::{Ctx, Value, json};
use support::*;

fn upload_request(nonce: &str, data: Vec<u8>) -> Request {
    let mut req = Request::get("/wp-admin/async-upload.php");
    req.method = "POST".into();
    req.host = "127.0.0.1:8081".into();
    req.headers.insert("host".into(), "127.0.0.1:8081".into());
    req.post = json!({"action": "upload-attachment", "_wpnonce": nonce, "name": "up.jpg"});
    req.files.push(UploadedFile { field: "async-upload".into(), name: "up.jpg".into(), content_type: "image/jpeg".into(), data });
    req
}

#[test]
fn plupload_upload_attachment_response() {
    if !db_available() {
        return;
    }
    let dir = temp_dir("async");
    let app = build_app(clone_db("rf_test_media_async", &dir), |_| {});
    let nonce = {
        let c = ctx(&app, "/wp-admin/", 1);
        rf_auth::wp_create_nonce(&c, "media-form")
    };

    // Valid nonce → {"success":true,"data":wp_prepare_attachment_for_js()} and nothing else.
    let c = Ctx::new(app.clone(), upload_request(&nonce, make_jpeg(640, 480, None)));
    c.set_current_user_id(1);
    let resp = rf_media::async_upload::async_upload_php(&c).unwrap();
    assert_eq!(resp.status, 200);
    assert!(resp.header("content-type").unwrap_or("").starts_with("text/plain; charset=UTF-8"), "{:?}", resp.headers);
    assert_eq!(resp.header("x-content-type-options"), Some("nosniff"));
    let body = resp.body_str().to_string();
    let v: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    assert_eq!(v["success"], json!(true));
    let data = &v["data"];
    assert_eq!(data["filename"], json!("up.jpg"));
    assert_eq!(data["title"], json!("up"));
    assert_eq!(data["width"], json!(640));
    assert_eq!(data["sizes"]["medium"]["width"], json!(300));
    assert!(data["nonces"]["update"].as_str().is_some_and(|n| n.len() == 10));
    assert!(data.get("compat").is_some(), "admin request → compat markup");
    let id = data["id"].as_u64().unwrap();
    let c2 = ctx(&app, "/", 1);
    let expected = rf_media::js::wp_prepare_attachment_for_js(&c2, id).unwrap().unwrap();
    assert_eq!(data["sizes"], expected["sizes"]);
    assert!(std::path::Path::new(&dir).join(data["url"].as_str().unwrap().rsplit("/uploads/").next().unwrap()).exists());

    // Bad nonce → wp_die( -1, 403 ) in the Ajax handler.
    let c = Ctx::new(app.clone(), upload_request("bogus", make_jpeg(10, 10, None)));
    c.set_current_user_id(1);
    let resp = rf_media::async_upload::async_upload_php(&c).unwrap();
    assert_eq!(resp.status, 403);
    assert_eq!(resp.body_str(), "-1");
}
