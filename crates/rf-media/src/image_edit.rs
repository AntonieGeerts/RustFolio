//! wp-admin/includes/image-edit.php: applying editor history, previews, saving edited
//! images (with the `_wp_attachment_backup_sizes` bookkeeping) and restoring originals.
//!
//! The `image_editor_save_pre` / `wp_image_editor_before_change` filters receive the
//! editor object in PHP; they are not applied here (no Value representation).

use crate::admin_image::_load_image_to_edit_path;
use crate::editor::{ImageEditor, wp_get_image_editor};
use crate::php;
use crate::sizes::Crop;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_formatting::escape::esc_js;
use rf_l10n::__;
use rf_models::attachments::{
    ImageSize, _wp_relative_upload_path, get_attached_file, get_intermediate_image_sizes, path_join, update_attached_file, wp_delete_file,
    wp_get_attachment_metadata, wp_get_attachment_url, wp_update_attachment_metadata,
};
use rf_models::meta::{delete_post_meta, get_post_meta, update_post_meta};

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn rand_100_999() -> i64 {
    use rand::Rng;
    rand::thread_rng().gen_range(100..=999)
}

fn overwrite(ctx: &Ctx) -> bool {
    ctx.cfg().constant_bool("IMAGE_EDIT_OVERWRITE", false)
}

/// `_image_get_preview_ratio( $w, $h )`.
pub fn _image_get_preview_ratio(w: f64, h: f64) -> f64 {
    let max = w.max(h);
    if max > 600.0 { 600.0 / max } else { 1.0 }
}

/// One normalized history operation.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageEditOp {
    Rotate(f64),
    Flip(i64),
    Crop { x: f64, y: f64, w: f64, h: f64, r: Option<f64> },
}

/// Normalize and merge a `history` change list (the first half of
/// `image_edit_apply_changes()`).
pub fn normalize_changes(changes: &Value) -> Vec<ImageEditOp> {
    let Some(list) = changes.as_array() else { return Vec::new() };
    let mut ops: Vec<ImageEditOp> = Vec::new();
    for obj in list {
        let num = |v: &Value| php::floatval(v);
        let op = if let Some(r) = obj.get("r") {
            ImageEditOp::Rotate(num(r))
        } else if let Some(f) = obj.get("f") {
            ImageEditOp::Flip(value_intval(f))
        } else if let Some(c) = obj.get("c") {
            ImageEditOp::Crop {
                x: c.get("x").map(num).unwrap_or(0.0),
                y: c.get("y").map(num).unwrap_or(0.0),
                w: c.get("w").map(num).unwrap_or(0.0),
                h: c.get("h").map(num).unwrap_or(0.0),
                r: c.get("r").filter(|v| !v.is_null()).map(num),
            }
        } else if let Some(t) = obj.get("type").and_then(Value::as_str) {
            match t {
                "rotate" => ImageEditOp::Rotate(obj.get("angle").map(num).unwrap_or(0.0)),
                "flip" => ImageEditOp::Flip(obj.get("axis").map(value_intval).unwrap_or(0)),
                "crop" => {
                    let c = obj.get("sel").cloned().unwrap_or(Value::Null);
                    ImageEditOp::Crop {
                        x: c.get("x").map(num).unwrap_or(0.0),
                        y: c.get("y").map(num).unwrap_or(0.0),
                        w: c.get("w").map(num).unwrap_or(0.0),
                        h: c.get("h").map(num).unwrap_or(0.0),
                        r: c.get("r").filter(|v| !v.is_null()).map(num),
                    }
                }
                _ => continue,
            }
        } else {
            continue;
        };
        match (ops.last_mut(), &op) {
            (Some(ImageEditOp::Rotate(a)), ImageEditOp::Rotate(b)) => *a += *b,
            (Some(ImageEditOp::Flip(a)), ImageEditOp::Flip(b)) => *a ^= *b,
            _ => ops.push(op),
        }
    }
    ops
}

/// `image_edit_apply_changes( $image, $changes )`.
pub fn image_edit_apply_changes(ctx: &Ctx, image: &mut ImageEditor, changes: &Value) {
    for op in normalize_changes(changes) {
        match op {
            ImageEditOp::Rotate(angle) => {
                if angle != 0.0 {
                    let _ = image.rotate(ctx, angle);
                }
            }
            ImageEditOp::Flip(axis) => {
                if axis != 0 {
                    let _ = image.flip(ctx, axis & 1 != 0, axis & 2 != 0);
                }
            }
            ImageEditOp::Crop { x, y, w, h, r } => {
                let (iw, ih) = image.get_size().unwrap_or((0, 0));
                let scale = r.unwrap_or_else(|| 1.0 / _image_get_preview_ratio(iw as f64, ih as f64));
                let _ = image.crop(
                    ctx,
                    ((x * scale) as i64) as f64,
                    ((y * scale) as i64) as f64,
                    ((w * scale) as i64) as f64,
                    ((h * scale) as i64) as f64,
                    None,
                    None,
                    false,
                );
            }
        }
    }
}

/// `wp_stream_image( $image, $mime_type, $attachment_id )` → `(Content-Type, bytes)`.
pub fn wp_stream_image(ctx: &Ctx, image: &mut ImageEditor, mime_type: &str, _attachment_id: u64) -> Option<(String, Vec<u8>)> {
    image.stream(ctx, Some(mime_type))
}

/// `stream_preview_image( $post_id )` → `(Content-Type, bytes)`, `None` for `false`.
pub fn stream_preview_image(ctx: &Ctx, post_id: u64) -> RfResult<Option<(String, Vec<u8>)>> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else { return Ok(None) };
    let path = _load_image_to_edit_path(ctx, post_id, &ImageSize::Named("full".into()))?.unwrap_or_default();
    let Ok(mut img) = wp_get_image_editor(ctx, &path, &Map::new()) else { return Ok(None) };
    if let Some(h) = ctx.req.param("history").filter(|h| !h.is_empty() && *h != "0") {
        let changes: Value = serde_json::from_str(&rf_formatting::phpfn::stripslashes(h)).unwrap_or(Value::Null);
        if truthy(&changes) {
            image_edit_apply_changes(ctx, &mut img, &changes);
        }
    }
    let (w, h) = img.get_size().unwrap_or((0, 0));
    let ratio = _image_get_preview_ratio(w as f64, h as f64);
    let w2 = (w as f64 * ratio).max(1.0);
    let h2 = (h as f64 * ratio).max(1.0);
    if img.resize(ctx, w2 as i64, h2 as i64, &Crop::No).is_err() {
        return Ok(None);
    }
    Ok(wp_stream_image(ctx, &mut img, &post.post_mime_type, post_id))
}

/// `wp_save_image_file( $filename, $image, $mime_type, $post_id )` → the saved image data.
pub fn wp_save_image_file(ctx: &Ctx, filename: &str, image: &mut ImageEditor, mime_type: &str, post_id: u64) -> Option<Map<String, Value>> {
    let saved = apply_filters(ctx, "wp_save_image_editor_file", Value::Null, &[json!(filename), Value::Null, json!(mime_type), json!(post_id)]);
    if !saved.is_null() {
        return match saved {
            Value::Object(m) => Some(m),
            v if truthy(&v) => Some(Map::new()),
            _ => None,
        };
    }
    image.save(ctx, Some(filename), Some(mime_type)).ok().map(|s| s.to_map())
}

fn err(msg: String) -> Value {
    json!({"error": msg})
}

/// `wp_restore_image( $post_id )` → `{ msg }` or `{ error }`.
pub fn wp_restore_image(ctx: &Ctx, post_id: u64) -> RfResult<Value> {
    let meta = wp_get_attachment_metadata(ctx, post_id, false)?;
    let file = get_attached_file(ctx, post_id, false)?.unwrap_or_default();
    let backup = get_post_meta(ctx, post_id, "_wp_attachment_backup_sizes", true)?;
    let (Some(mut meta), Value::Object(mut backup_sizes)) = (meta, backup.clone()) else {
        return Ok(err(__(ctx, "Cannot load image metadata.", "default")));
    };
    let old_backup = backup_sizes.clone();
    let mut restored = false;
    if !meta.contains_key("sizes") || meta["sizes"].is_null() {
        meta.insert("sizes".into(), json!({}));
    }
    let basename = php::basename(&file);
    let dirname = php::pathinfo_dirname(&file);
    let suffix = format!("{}{}", now(), rand_100_999());
    static RE_E13_DOT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-e[0-9]{13}\.").unwrap());
    static RE_E13_DASH: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-e[0-9]{13}-").unwrap());
    if let Some(Value::Object(data)) = backup_sizes.get("full-orig").cloned() {
        let dfile = data.get("file").map(to_php_string).unwrap_or_default();
        if basename != dfile {
            if overwrite(ctx) {
                if RE_E13_DOT.is_match(&basename) {
                    wp_delete_file(ctx, &file);
                }
            } else if meta.get("width").is_some_and(|v| !v.is_null()) && meta.get("height").is_some_and(|v| !v.is_null()) {
                backup_sizes.insert(
                    format!("full-{suffix}"),
                    json!({"width": meta["width"], "height": meta["height"], "filesize": meta.get("filesize").cloned().unwrap_or(Value::Null), "file": basename}),
                );
            }
        }
        let restored_file = path_join(&dirname, &dfile);
        restored = update_attached_file(ctx, post_id, &restored_file)?;
        meta.insert("file".into(), json!(_wp_relative_upload_path(ctx, &restored_file)));
        meta.insert("width".into(), data.get("width").cloned().unwrap_or(Value::Null));
        meta.insert("height".into(), data.get("height").cloned().unwrap_or(Value::Null));
        if let Some(fs) = data.get("filesize").filter(|v| !v.is_null()) {
            meta.insert("filesize".into(), fs.clone());
        }
    }
    let mut sizes = meta.get("sizes").and_then(Value::as_object).cloned().unwrap_or_default();
    for size in get_intermediate_image_sizes(ctx) {
        if let Some(data) = backup_sizes.get(&format!("{size}-orig")).cloned() {
            if let Some(cur) = sizes.get(&size) {
                let cur_file = cur.get("file").map(to_php_string).unwrap_or_default();
                if cur_file != data.get("file").map(to_php_string).unwrap_or_default() {
                    if overwrite(ctx) {
                        if RE_E13_DASH.is_match(&cur_file) {
                            wp_delete_file(ctx, &path_join(&dirname, &cur_file));
                        }
                    } else {
                        backup_sizes.insert(format!("{size}-{suffix}"), cur.clone());
                    }
                }
            }
            sizes.insert(size, data);
        } else {
            sizes.shift_remove(&size);
        }
    }
    meta.insert("sizes".into(), if sizes.is_empty() { json!([]) } else { Value::Object(sizes) });
    let ok_meta = wp_update_attachment_metadata(ctx, post_id, Value::Object(meta))?;
    if !ok_meta
        || (old_backup != backup_sizes && !update_post_meta(ctx, post_id, "_wp_attachment_backup_sizes", Value::Object(backup_sizes), &Value::Null)?)
    {
        return Ok(err(__(ctx, "Cannot save image metadata.", "default")));
    }
    if !restored {
        return Ok(err(__(ctx, "Image metadata is inconsistent.", "default")));
    }
    if overwrite(ctx) {
        delete_post_meta(ctx, post_id, "_wp_attachment_backup_sizes", &Value::String(String::new()))?;
    }
    Ok(json!({"msg": __(ctx, "Image restored successfully.", "default")}))
}

/// `wp_save_image( $post_id )` (reads `fwidth`, `fheight`, `target`, `do`, `history`,
/// `context` from the request) → `{ msg, fw?, fh?, thumbnail? }` or `{ error }`.
pub fn wp_save_image(ctx: &Ctx, post_id: u64) -> RfResult<Value> {
    let additional = crate::sizes::wp_get_additional_image_sizes(ctx);
    let mut ret = Map::new();
    let mut success = false;
    let mut delete = false;
    let mut scaled = false;
    let mut nocrop = false;
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(err(esc_js(ctx, &__(ctx, "Unable to create new image.", "default"))));
    };
    let path0 = _load_image_to_edit_path(ctx, post_id, &ImageSize::Named("full".into()))?.unwrap_or_default();
    let Ok(mut img) = wp_get_image_editor(ctx, &path0, &Map::new()) else {
        return Ok(err(esc_js(ctx, &__(ctx, "Unable to create new image.", "default"))));
    };
    let p = |k: &str| ctx.req.param(k).filter(|v| !v.is_empty() && *v != "0").map(str::to_string);
    let full_width = p("fwidth").map(|v| rf_core::php::intval(&v)).unwrap_or(0);
    let full_height = p("fheight").map(|v| rf_core::php::intval(&v)).unwrap_or(0);
    let target: String = p("target").map(|t| t.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect()).unwrap_or_default();
    let scale = p("do").as_deref() == Some("scale");
    let separately = truthy(&apply_filters(ctx, "image_edit_thumbnails_separately", json!(false), &[]));
    if scale {
        let (ow, oh) = img.get_size().unwrap_or((0, 0));
        if full_width > ow || full_height > oh {
            return Ok(err(esc_js(ctx, &__(ctx, "Images cannot be scaled to a size larger than the original.", "default"))));
        }
        if full_width > 0 && full_height > 0 {
            let diff = php::round_prec(ow as f64 / oh as f64, 2) - php::round_prec(full_width as f64 / full_height as f64, 2);
            if -0.1 < diff && diff < 0.1 && img.resize(ctx, full_width, full_height, &Crop::No).is_ok() {
                scaled = true;
            }
            if !scaled {
                return Ok(err(esc_js(ctx, &__(ctx, "Error while saving the scaled image. Please reload the page and try again.", "default"))));
            }
        }
    } else if let Some(h) = p("history") {
        let changes: Value = serde_json::from_str(&rf_formatting::phpfn::stripslashes(&h)).unwrap_or(Value::Null);
        if truthy(&changes) {
            image_edit_apply_changes(ctx, &mut img, &changes);
        }
    } else {
        return Ok(err(esc_js(ctx, &__(ctx, "Nothing to save, the image has not changed.", "default"))));
    }
    let Some(mut meta) = wp_get_attachment_metadata(ctx, post_id, false)? else {
        return Ok(err(esc_js(ctx, &__(ctx, "Image data does not exist. Please re-upload the image.", "default"))));
    };
    if !meta.contains_key("sizes") || meta["sizes"].is_null() {
        meta.insert("sizes".into(), json!({}));
    }
    let mut backup_sizes = match get_post_meta(ctx, post.id, "_wp_attachment_backup_sizes", true)? {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let path = get_attached_file(ctx, post_id, false)?.unwrap_or_default();
    let basename = php::basename(&path);
    let dirname = php::pathinfo_dirname(&path);
    let ext = php::pathinfo_extension(&path);
    let mut filename = php::pathinfo_filename(&path);
    let mut suffix: i64 = format!("{}{}", now(), rand_100_999()).parse().unwrap_or(0);
    let full_orig_file = backup_sizes.get("full-orig").and_then(|v| v.get("file")).map(to_php_string);
    let new_path;
    if overwrite(ctx) && full_orig_file.as_deref().is_some_and(|f| f != basename) {
        new_path = if separately && target == "thumbnail" { format!("{dirname}/{filename}-temp.{ext}") } else { path.clone() };
    } else {
        static RE_E: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-e([0-9]+)$").unwrap());
        loop {
            filename = RE_E.replace(&filename, "").into_owned();
            filename.push_str(&format!("-e{suffix}"));
            let candidate = format!("{dirname}/{filename}.{ext}");
            if std::path::Path::new(&candidate).exists() {
                suffix += 1;
            } else {
                new_path = candidate;
                break;
            }
        }
    }
    let Some(saved) = wp_save_image_file(ctx, &new_path, &mut img, &post.post_mime_type, post_id) else {
        return Ok(err(esc_js(ctx, &__(ctx, "Unable to save the image.", "default"))));
    };
    let mut sizes: Option<Vec<String>> = None;
    if target == "nothumb" || target == "all" || target == "full" || scaled {
        let tag = match &full_orig_file {
            Some(f) => (!overwrite(ctx) && *f != basename).then(|| format!("full-{suffix}")),
            None => Some("full-orig".to_string()),
        };
        if let Some(tag) = tag {
            backup_sizes.insert(
                tag,
                json!({
                    "width": meta.get("width").cloned().unwrap_or(Value::Null),
                    "height": meta.get("height").cloned().unwrap_or(Value::Null),
                    "filesize": meta.get("filesize").cloned().unwrap_or(Value::Null),
                    "file": basename,
                }),
            );
        }
        success = path == new_path || update_attached_file(ctx, post_id, &new_path)?;
        meta.insert("file".into(), json!(_wp_relative_upload_path(ctx, &new_path)));
        let (w, h) = img.get_size().unwrap_or((0, 0));
        meta.insert("width".into(), json!(w));
        meta.insert("height".into(), json!(h));
        meta.insert("filesize".into(), saved.get("filesize").cloned().unwrap_or(Value::Null));
        if success && (target == "nothumb" || target == "all") {
            let mut s = get_intermediate_image_sizes(ctx);
            if separately && target == "nothumb" {
                s.retain(|x| x != "thumbnail");
            }
            sizes = Some(s);
        }
        ret.insert("fw".into(), json!(w));
        ret.insert("fh".into(), json!(h));
    } else if separately && target == "thumbnail" {
        sizes = Some(vec!["thumbnail".into()]);
        success = true;
        delete = true;
        nocrop = true;
    }
    if overwrite(ctx)
        && let Some(Value::Object(ms)) = meta.get("sizes")
    {
        static RE_E13_DASH: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-e[0-9]{13}-").unwrap());
        for s in ms.values() {
            let f = s.get("file").map(to_php_string).unwrap_or_default();
            if !f.is_empty() && RE_E13_DASH.is_match(&f) {
                wp_delete_file(ctx, &path_join(&dirname, &f));
            }
        }
    }
    if let Some(sizes) = sizes {
        let mut msizes = meta.get("sizes").and_then(Value::as_object).cloned().unwrap_or_default();
        let mut req = Map::new();
        for size in sizes {
            if let Some(cur) = msizes.get(&size) {
                let tag = match backup_sizes.get(&format!("{size}-orig")) {
                    Some(b) => (!overwrite(ctx) && b.get("file") != cur.get("file")).then(|| format!("{size}-{suffix}")),
                    None => Some(format!("{size}-orig")),
                };
                if let Some(tag) = tag {
                    backup_sizes.insert(tag, cur.clone());
                }
            }
            let (w, h, crop) = match additional.get(&size) {
                Some(a) => (
                    json!(a.get("width").map(value_intval).unwrap_or(0)),
                    json!(a.get("height").map(value_intval).unwrap_or(0)),
                    if nocrop { json!(false) } else { a.get("crop").cloned().unwrap_or(json!(false)) },
                ),
                None => (
                    rf_core::options::get_option(ctx, &format!("{size}_size_w")),
                    rf_core::options::get_option(ctx, &format!("{size}_size_h")),
                    if nocrop { json!(false) } else { rf_core::options::get_option(ctx, &format!("{size}_crop")) },
                ),
            };
            req.insert(size, json!({"width": w, "height": h, "crop": crop}));
        }
        for (k, v) in img.multi_resize(ctx, &req) {
            msizes.insert(k, v);
        }
        meta.insert("sizes".into(), Value::Object(msizes));
    }
    drop(img);
    if success {
        wp_update_attachment_metadata(ctx, post_id, Value::Object(meta.clone()))?;
        update_post_meta(ctx, post_id, "_wp_attachment_backup_sizes", Value::Object(backup_sizes), &Value::Null)?;
        if target == "thumbnail" || target == "all" || target == "full" {
            if p("context").as_deref() == Some("edit-attachment") {
                let t = rf_models::attachments::wp_get_attachment_image_src_icon(ctx, post_id, &ImageSize::Dims(900, 600), true)?;
                ret.insert("thumbnail".into(), json!(t.map(|t| t.0).unwrap_or_default()));
            } else {
                let file_url = wp_get_attachment_url(ctx, post_id)?.unwrap_or_default();
                match meta.get("sizes").and_then(|s| s.get("thumbnail")).filter(|t| !php::empty(Some(t))) {
                    Some(t) => {
                        ret.insert(
                            "thumbnail".into(),
                            json!(path_join(&php::dirname(&file_url), &t.get("file").map(to_php_string).unwrap_or_default())),
                        );
                    }
                    None => {
                        ret.insert("thumbnail".into(), json!(format!("{file_url}?w=128&h=128")));
                    }
                }
            }
        }
    } else {
        delete = true;
    }
    if delete {
        wp_delete_file(ctx, &new_path);
    }
    ret.insert("msg".into(), json!(esc_js(ctx, &__(ctx, "Image saved", "default"))));
    Ok(Value::Object(ret))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_history() {
        let ops = normalize_changes(&json!([{"r": -90}, {"r": -90}, {"f": 1}, {"f": 2}, {"c": {"x": 1, "y": 2, "w": 3, "h": 4}}]));
        assert_eq!(ops, vec![ImageEditOp::Rotate(-180.0), ImageEditOp::Flip(3), ImageEditOp::Crop { x: 1.0, y: 2.0, w: 3.0, h: 4.0, r: None }]);
    }
}
