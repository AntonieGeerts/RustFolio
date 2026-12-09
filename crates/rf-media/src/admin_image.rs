//! wp-admin/includes/image.php: attachment metadata generation and sub-size creation
//! (`wp_generate_attachment_metadata()`, `wp_create_image_subsizes()`, `_wp_make_subsizes()`,
//! `wp_update_image_subsizes()`, `wp_get_missing_image_subsizes()`,
//! `_wp_image_meta_replace_original()`, `wp_crop_image()`, `file_is_valid_image()`,
//! `file_is_displayable_image()`, `_load_image_to_edit_path()`, `_copy_image_file()`,
//! `wp_copy_parent_attachment_properties()`), plus `wp_get_original_image_path()` /
//! `wp_get_original_image_url()` (post.php), `wp_maybe_generate_attachment_metadata()`
//! (media.php) and `wp_read_audio_metadata()` / `wp_read_video_metadata()` (on the getID3 port).

use crate::editor::wp_get_image_editor;
use crate::imagesize::{imagetype, wp_getimagesize};
use crate::php;
use crate::sizes::{Crop, image_resize_dimensions};
use crate::upload::{wp_filesize, wp_mkdir_p, wp_unique_filename};
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_l10n::__;
use rf_models::attachments::{
    _wp_relative_upload_path, ImageSize, get_attached_file, path_join, update_attached_file, wp_attachment_is, wp_attachment_is_image,
    wp_get_attachment_metadata, wp_get_attachment_url, wp_get_registered_image_subsizes, wp_update_attachment_metadata,
};
use std::sync::Arc;

/// Replacement reader for audio/video files. Without one, the built-in getID3 port
/// (MP3/ID3, WAV, FLAC, Ogg Vorbis/Opus, QuickTime/MP4) is used, and other formats fall back to a guess
/// that returns only `fileformat`, `filesize` and `mime_type`.
#[derive(Default, Clone)]
pub struct MediaMetadataReader {
    /// `(ctx, file, "audio" | "video")` → the metadata array before the
    /// `wp_read_{audio,video}_metadata` filter.
    pub read: Option<Arc<dyn Fn(&Ctx, &str, &str) -> Option<Map<String, Value>> + Send + Sync>>,
}

/// `file_is_valid_image( $path )`.
pub fn file_is_valid_image(ctx: &Ctx, path: &str) -> bool {
    wp_getimagesize(ctx, path, None).is_some()
}

/// `file_is_displayable_image( $path )`.
pub fn file_is_displayable_image(ctx: &Ctx, path: &str) -> bool {
    let types = [imagetype::GIF, imagetype::JPEG, imagetype::PNG, imagetype::BMP, imagetype::ICO, imagetype::WEBP, imagetype::AVIF];
    let result = wp_getimagesize(ctx, path, None).is_some_and(|i| types.contains(&i.image_type));
    truthy(&apply_filters(ctx, "file_is_displayable_image", json!(result), &[json!(path)]))
}

/// `wp_get_original_image_path( $attachment_id, $unfiltered )` — `None` for `false`.
pub fn wp_get_original_image_path(ctx: &Ctx, attachment_id: u64, unfiltered: bool) -> RfResult<Option<String>> {
    if !wp_attachment_is_image(ctx, attachment_id)? {
        return Ok(None);
    }
    let meta = wp_get_attachment_metadata(ctx, attachment_id, false)?.unwrap_or_default();
    let image_file = get_attached_file(ctx, attachment_id, unfiltered)?.unwrap_or_default();
    let original = match meta.get("original_image").filter(|v| truthy(v)) {
        Some(o) => path_join(&php::dirname(&image_file), &to_php_string(o)),
        None => image_file,
    };
    let v = apply_filters(ctx, "wp_get_original_image_path", json!(original), &[json!(attachment_id)]);
    Ok(truthy(&v).then(|| to_php_string(&v)))
}

/// `wp_get_original_image_url( $attachment_id )` — `None` for `false`.
pub fn wp_get_original_image_url(ctx: &Ctx, attachment_id: u64) -> RfResult<Option<String>> {
    if !wp_attachment_is_image(ctx, attachment_id)? {
        return Ok(None);
    }
    let Some(url) = wp_get_attachment_url(ctx, attachment_id)? else { return Ok(None) };
    let meta = wp_get_attachment_metadata(ctx, attachment_id, false)?.unwrap_or_default();
    let original = match meta.get("original_image").filter(|v| truthy(v)) {
        Some(o) => path_join(&php::dirname(&url), &to_php_string(o)),
        None => url,
    };
    let v = apply_filters(ctx, "wp_get_original_image_url", json!(original), &[json!(attachment_id)]);
    Ok(truthy(&v).then(|| to_php_string(&v)))
}

/// `wp_get_missing_image_subsizes( $attachment_id )`.
pub fn wp_get_missing_image_subsizes(ctx: &Ctx, attachment_id: u64) -> RfResult<Map<String, Value>> {
    if !wp_attachment_is_image(ctx, attachment_id)? {
        return Ok(Map::new());
    }
    let registered: Map<String, Value> = wp_get_registered_image_subsizes(ctx).into_iter().collect();
    let Some(mut image_meta) = wp_get_attachment_metadata(ctx, attachment_id, false)?.filter(|m| !m.is_empty()) else {
        return Ok(registered);
    };
    let mut imagesize = None;
    if image_meta.get("original_image").is_some_and(truthy)
        && let Some(f) = wp_get_original_image_path(ctx, attachment_id, false)?
    {
        imagesize = wp_getimagesize(ctx, &f, None);
    }
    let (fw, fh) = match imagesize {
        Some(s) => (s.width, s.height),
        None => (image_meta.get("width").map(value_intval).unwrap_or(0), image_meta.get("height").map(value_intval).unwrap_or(0)),
    };
    let mut possible = Map::new();
    for (name, data) in &registered {
        let w = data.get("width").map(value_intval).unwrap_or(0);
        let h = data.get("height").map(value_intval).unwrap_or(0);
        let crop = Crop::from_value(data.get("crop").unwrap_or(&Value::Bool(false)));
        if image_resize_dimensions(ctx, fw, fh, w, h, &crop).is_some() {
            possible.insert(name.clone(), data.clone());
        }
    }
    if !image_meta.get("sizes").is_some_and(truthy) {
        image_meta.insert("sizes".into(), json!([]));
    }
    let existing = image_meta.get("sizes").and_then(Value::as_object).cloned().unwrap_or_default();
    let missing: Map<String, Value> = possible.into_iter().filter(|(k, _)| !existing.contains_key(k)).collect();
    let v = apply_filters(ctx, "wp_get_missing_image_subsizes", Value::Object(missing), &[Value::Object(image_meta), json!(attachment_id)]);
    Ok(v.as_object().cloned().unwrap_or_default())
}

/// `wp_update_image_subsizes( $attachment_id )`.
pub fn wp_update_image_subsizes(ctx: &Ctx, attachment_id: u64) -> RfResult<Result<Map<String, Value>, WpError>> {
    let image_meta = wp_get_attachment_metadata(ctx, attachment_id, false)?.filter(|m| !m.is_empty());
    let image_file = wp_get_original_image_path(ctx, attachment_id, false)?;
    let meta = match image_meta {
        None => match image_file.filter(|f| !f.is_empty()) {
            Some(f) => wp_create_image_subsizes(ctx, &f, attachment_id)?,
            None => return Ok(Err(WpError::new("invalid_attachment", __(ctx, "The attached file cannot be found.", "default")))),
        },
        Some(m) => {
            let missing = wp_get_missing_image_subsizes(ctx, attachment_id)?;
            if missing.is_empty() {
                return Ok(Ok(m));
            }
            _wp_make_subsizes(ctx, &missing, &image_file.unwrap_or_default(), m, attachment_id)?
        }
    };
    let v = apply_filters(ctx, "wp_generate_attachment_metadata", Value::Object(meta), &[json!(attachment_id), json!("update")]);
    wp_update_attachment_metadata(ctx, attachment_id, v.clone())?;
    Ok(Ok(v.as_object().cloned().unwrap_or_default()))
}

/// `_wp_image_meta_replace_original( $saved_data, $original_file, $image_meta, $attachment_id )`.
pub fn _wp_image_meta_replace_original(
    ctx: &Ctx,
    saved: &crate::editor::SavedImage,
    original_file: &str,
    mut image_meta: Map<String, Value>,
    attachment_id: u64,
) -> RfResult<Map<String, Value>> {
    update_attached_file(ctx, attachment_id, &saved.path)?;
    image_meta.insert("width".into(), json!(saved.width));
    image_meta.insert("height".into(), json!(saved.height));
    image_meta.insert("file".into(), json!(_wp_relative_upload_path(ctx, &saved.path)));
    image_meta.insert("filesize".into(), json!(wp_filesize(ctx, &saved.path)));
    image_meta.insert("original_image".into(), json!(php::wp_basename(original_file, "")));
    Ok(image_meta)
}

/// `wp_create_image_subsizes( $file, $attachment_id )`.
pub fn wp_create_image_subsizes(ctx: &Ctx, file: &str, attachment_id: u64) -> RfResult<Map<String, Value>> {
    let Some(imagesize) = wp_getimagesize(ctx, file, None) else { return Ok(Map::new()) };
    let mut image_meta = Map::new();
    image_meta.insert("width".into(), json!(imagesize.width));
    image_meta.insert("height".into(), json!(imagesize.height));
    image_meta.insert("file".into(), json!(_wp_relative_upload_path(ctx, file)));
    image_meta.insert("filesize".into(), json!(wp_filesize(ctx, file)));
    image_meta.insert("sizes".into(), json!([]));
    let exif_meta = crate::exif::wp_read_image_metadata(ctx, file);
    if let Some(e) = &exif_meta {
        image_meta.insert("image_meta".into(), Value::Object(e.clone()));
    }
    let threshold = value_intval(&apply_filters(ctx, "big_image_size_threshold", json!(2560), &[imagesize.to_value(), json!(file), json!(attachment_id)]));
    let mut scale_down = false;
    let mut convert = false;
    if threshold != 0 && (imagesize.width > threshold || imagesize.height > threshold) {
        scale_down = true;
    } else {
        let of = crate::editor::wp_get_image_editor_output_format(ctx, file, &imagesize.mime);
        if of.get(&imagesize.mime).is_some_and(|o| *o != imagesize.mime) {
            convert = true;
        }
    }
    let orientation = exif_meta.as_ref().and_then(|e| e.get("orientation")).map(value_intval).unwrap_or(0);
    if scale_down || convert {
        let Ok(mut editor) = wp_get_image_editor(ctx, file, &Map::new()) else { return Ok(image_meta) };
        let mut resized: Result<bool, WpError> = Ok(true);
        if scale_down {
            resized = editor.resize(ctx, threshold, threshold, &Crop::No).map(|_| true);
        }
        let mut rotated: Option<Result<bool, WpError>> = None;
        if resized.is_ok() && exif_meta.is_some() {
            resized = editor.maybe_exif_rotate(ctx);
            rotated = Some(resized.clone());
        }
        if resized.is_ok() {
            let saved = if scale_down {
                let f = editor.generate_filename(Some("scaled"), None, None);
                editor.save(ctx, Some(&f), None)
            } else {
                let f = editor.generate_filename(Some(""), None, None);
                editor.save(ctx, Some(&f), None)
            };
            if let Ok(saved) = saved {
                image_meta = _wp_image_meta_replace_original(ctx, &saved, file, image_meta, attachment_id)?;
                if matches!(rotated, Some(Ok(true))) {
                    reset_orientation(&mut image_meta);
                }
            }
        }
    } else if orientation != 0 && orientation != 1 {
        let Ok(mut editor) = wp_get_image_editor(ctx, file, &Map::new()) else { return Ok(image_meta) };
        if let Ok(true) = editor.maybe_exif_rotate(ctx) {
            let f = editor.generate_filename(Some("rotated"), None, None);
            if let Ok(saved) = editor.save(ctx, Some(&f), None) {
                image_meta = _wp_image_meta_replace_original(ctx, &saved, file, image_meta, attachment_id)?;
                reset_orientation(&mut image_meta);
            }
        }
    }
    wp_update_attachment_metadata(ctx, attachment_id, Value::Object(image_meta.clone()))?;
    let new_sizes: Map<String, Value> = wp_get_registered_image_subsizes(ctx).into_iter().collect();
    let new_sizes = apply_filters(ctx, "intermediate_image_sizes_advanced", Value::Object(new_sizes), &[Value::Object(image_meta.clone()), json!(attachment_id)]);
    _wp_make_subsizes(ctx, &new_sizes.as_object().cloned().unwrap_or_default(), file, image_meta, attachment_id)
}

fn reset_orientation(image_meta: &mut Map<String, Value>) {
    if let Some(Value::Object(im)) = image_meta.get_mut("image_meta")
        && im.get("orientation").is_some_and(truthy)
    {
        im.insert("orientation".into(), json!(1));
    }
}

/// `_wp_make_subsizes( $new_sizes, $file, $image_meta, $attachment_id )`.
pub fn _wp_make_subsizes(
    ctx: &Ctx,
    new_sizes: &Map<String, Value>,
    file: &str,
    mut image_meta: Map<String, Value>,
    attachment_id: u64,
) -> RfResult<Map<String, Value>> {
    if image_meta.is_empty() {
        return Ok(Map::new());
    }
    let mut new_sizes = new_sizes.clone();
    match image_meta.get("sizes") {
        Some(Value::Object(s)) => {
            for k in s.keys() {
                new_sizes.shift_remove(k);
            }
        }
        Some(Value::Array(_)) => {}
        _ => {
            image_meta.insert("sizes".into(), json!([]));
        }
    }
    if new_sizes.is_empty() {
        return Ok(image_meta);
    }
    // array_filter( array_merge( $priority, $new_sizes ) ).
    let mut ordered = Map::new();
    for p in ["medium", "large", "thumbnail", "medium_large"] {
        ordered.insert(p.to_string(), Value::Null);
    }
    for (k, v) in new_sizes {
        ordered.insert(k, v);
    }
    let ordered: Map<String, Value> = ordered.into_iter().filter(|(_, v)| truthy(v)).collect();
    let Ok(mut editor) = wp_get_image_editor(ctx, file, &Map::new()) else { return Ok(image_meta) };
    if image_meta.get("image_meta").is_some_and(truthy) {
        let _ = editor.maybe_exif_rotate(ctx);
    }
    for (name, data) in &ordered {
        if let Ok(saved) = editor.make_subsize(ctx, data) {
            let sizes = image_meta.entry("sizes").or_insert_with(|| json!({}));
            if !sizes.is_object() {
                *sizes = json!({});
            }
            if let Some(s) = sizes.as_object_mut() {
                s.insert(name.clone(), Value::Object(saved.to_size_meta()));
            }
            wp_update_attachment_metadata(ctx, attachment_id, Value::Object(image_meta.clone()))?;
        }
    }
    Ok(image_meta)
}

fn fallback_av_metadata(ctx: &Ctx, file: &str) -> Map<String, Value> {
    let ext = php::strtolower(&php::pathinfo_extension(file));
    let (format, mime) = match ext.as_str() {
        "mp3" => ("mp3", "audio/mpeg"),
        "m4a" | "m4b" => ("mp4", "audio/mp4"),
        "ogg" | "oga" => ("ogg", "audio/ogg"),
        "wav" => ("riff", "audio/wav"),
        "flac" => ("flac", "audio/flac"),
        "wma" | "wmv" | "asf" => ("asf", "video/x-ms-asf"),
        "mp4" | "m4v" => ("quicktime", "video/mp4"),
        "mov" => ("quicktime", "video/quicktime"),
        "webm" => ("webm", "video/webm"),
        "mkv" => ("matroska", "video/x-matroska"),
        "ogv" => ("ogg", "video/ogg"),
        "flv" => ("flv", "video/x-flv"),
        "avi" => ("riff", "video/avi"),
        "3gp" | "3gpp" => ("quicktime", "video/3gpp"),
        _ => ("", ""),
    };
    let mut m = Map::new();
    if !format.is_empty() {
        m.insert("fileformat".into(), json!(format));
    }
    let size = wp_filesize(ctx, file);
    if size > 0 {
        m.insert("filesize".into(), json!(size));
    }
    if !mime.is_empty() {
        m.insert("mime_type".into(), json!(mime));
    }
    m
}

fn read_av(ctx: &Ctx, file: &str, kind: &str) -> Option<Map<String, Value>> {
    if !std::path::Path::new(file).exists() {
        return None;
    }
    let meta = match ctx.reg::<MediaMetadataReader>().and_then(|r| r.read.clone()) {
        Some(f) => f(ctx, file, kind).unwrap_or_default(),
        None => match crate::getid3::analyze(file) {
            Some(info) if kind == "audio" => crate::getid3::wp_audio_metadata(ctx, &info),
            Some(info) => crate::getid3::wp_video_metadata(ctx, &info),
            None => fallback_av_metadata(ctx, file),
        },
    };
    let ff = meta.get("fileformat").cloned().unwrap_or(Value::Null);
    let v = apply_filters(ctx, &format!("wp_read_{kind}_metadata"), Value::Object(meta), &[json!(file), ff, json!({})]);
    Some(v.as_object().cloned().unwrap_or_default())
}

/// `wp_read_audio_metadata( $file )` — getID3 is the built-in port (or [`MediaMetadataReader`]).
pub fn wp_read_audio_metadata(ctx: &Ctx, file: &str) -> Option<Map<String, Value>> {
    read_av(ctx, file, "audio")
}

/// `wp_read_video_metadata( $file )` — getID3 is the built-in port (or [`MediaMetadataReader`]).
pub fn wp_read_video_metadata(ctx: &Ctx, file: &str) -> Option<Map<String, Value>> {
    read_av(ctx, file, "video")
}

/// `wp_generate_attachment_metadata( $attachment_id, $file )`.
pub fn wp_generate_attachment_metadata(ctx: &Ctx, attachment_id: u64, file: &str) -> RfResult<Map<String, Value>> {
    let attachment = rf_models::posts::get_post(ctx, attachment_id)?;
    let mime_type = attachment.as_ref().map(|p| p.post_mime_type.clone()).unwrap_or_default();
    let mut metadata = Map::new();
    let mut support = false;
    if mime_type == "image/heic" || (mime_type.starts_with("image/") && file_is_displayable_image(ctx, file)) {
        metadata = wp_create_image_subsizes(ctx, file, attachment_id)?;
    } else if wp_attachment_is(ctx, "video", attachment_id)? {
        metadata = wp_read_video_metadata(ctx, file).unwrap_or_default();
        support = crate::bridges::current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:video")])
            || rf_models::post_types::post_type_supports(ctx, "attachment:video", "thumbnail");
    } else if wp_attachment_is(ctx, "audio", attachment_id)? {
        metadata = wp_read_audio_metadata(ctx, file).unwrap_or_default();
        support = crate::bridges::current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:audio")])
            || rf_models::post_types::post_type_supports(ctx, "attachment:audio", "thumbnail");
    }
    let _ = support; // Embedded cover art needs a MediaMetadataReader that returns `image.data`.
    if mime_type == "application/pdf" {
        let fallback = apply_filters(ctx, "fallback_intermediate_image_sizes", json!(["thumbnail", "medium", "large"]), &[Value::Object(metadata.clone())]);
        let fallback: Vec<String> = fallback.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
        let mut merged: Map<String, Value> = wp_get_registered_image_subsizes(ctx).into_iter().filter(|(k, _)| fallback.contains(k)).collect();
        if let Some(Value::Object(t)) = merged.get_mut("thumbnail") {
            t.insert("crop".into(), json!(false));
        }
        if !merged.is_empty()
            && let Ok(mut editor) = wp_get_image_editor(ctx, file, &Map::new())
        {
            let dirname = format!("{}/", php::dirname(file));
            let ext = format!(".{}", php::pathinfo_extension(file));
            let preview = format!("{dirname}{}", wp_unique_filename(ctx, &dirname, &format!("{}-pdf.jpg", php::wp_basename(file, &ext)), None));
            if let Ok(up) = editor.save(ctx, Some(&preview), Some("image/jpeg")) {
                let mut sizes = Map::new();
                sizes.insert("full".into(), Value::Object(up.to_size_meta()));
                metadata.insert("sizes".into(), Value::Object(sizes));
                wp_update_attachment_metadata(ctx, attachment_id, Value::Object(metadata.clone()))?;
                metadata = _wp_make_subsizes(ctx, &merged, &up.path, metadata, attachment_id)?;
            }
        }
    }
    if let Some(Value::Object(img)) = metadata.get_mut("image") {
        img.shift_remove("data");
    }
    if !metadata.contains_key("filesize") && std::path::Path::new(file).exists() {
        metadata.insert("filesize".into(), json!(wp_filesize(ctx, file)));
    }
    let v = apply_filters(ctx, "wp_generate_attachment_metadata", Value::Object(metadata), &[json!(attachment_id), json!("create")]);
    Ok(match v {
        Value::Object(m) => m,
        _ => Map::new(),
    })
}

/// `wp_maybe_generate_attachment_metadata( $attachment )`.
pub fn wp_maybe_generate_attachment_metadata(ctx: &Ctx, attachment_id: u64) -> RfResult<()> {
    if attachment_id == 0 {
        return Ok(());
    }
    let file = get_attached_file(ctx, attachment_id, false)?.unwrap_or_default();
    let meta = wp_get_attachment_metadata(ctx, attachment_id, false)?;
    if meta.is_none_or(|m| m.is_empty()) && !file.is_empty() && std::path::Path::new(&file).exists() {
        let raw = rf_models::meta::get_post_meta(ctx, attachment_id, "_wp_attachment_metadata", false)?;
        let has_key = raw.as_array().is_some_and(|a| !a.is_empty());
        let lock = format!("wp_generating_att_{attachment_id}");
        if !has_key && !truthy(&rf_core::options::get_transient(ctx, &lock)) {
            rf_core::options::set_transient(ctx, &lock, json!(file), 0)?;
            let m = wp_generate_attachment_metadata(ctx, attachment_id, &file)?;
            wp_update_attachment_metadata(ctx, attachment_id, Value::Object(m))?;
            rf_core::options::delete_transient(ctx, &lock)?;
        }
    }
    Ok(())
}

/// `_load_image_to_edit_path( $attachment_id, $size )`.
pub fn _load_image_to_edit_path(ctx: &Ctx, attachment_id: u64, size: &ImageSize) -> RfResult<Option<String>> {
    let mut filepath = get_attached_file(ctx, attachment_id, false)?.unwrap_or_default();
    let full = matches!(size, ImageSize::Named(n) if n == "full");
    let mut fp: Value = json!(filepath);
    if !filepath.is_empty() && std::path::Path::new(&filepath).exists() {
        if !full && let Some(data) = rf_models::attachments::image_get_intermediate_size(ctx, attachment_id, size)? {
            filepath = path_join(&php::dirname(&filepath), &data.get("file").map(to_php_string).unwrap_or_default());
            fp = apply_filters(ctx, "load_image_to_edit_filesystempath", json!(filepath), &[json!(attachment_id), crate::sizes::size_to_value(size)]);
        }
    } else {
        let url = wp_get_attachment_url(ctx, attachment_id)?.map(Value::from).unwrap_or(Value::Bool(false));
        fp = apply_filters(ctx, "load_image_to_edit_attachmenturl", url, &[json!(attachment_id), crate::sizes::size_to_value(size)]);
    }
    let v = apply_filters(ctx, "load_image_to_edit_path", fp, &[json!(attachment_id), crate::sizes::size_to_value(size)]);
    Ok(truthy(&v).then(|| to_php_string(&v)))
}

/// `_copy_image_file( $attachment_id )`.
pub fn _copy_image_file(ctx: &Ctx, attachment_id: u64) -> RfResult<Option<String>> {
    let dst = get_attached_file(ctx, attachment_id, false)?.unwrap_or_default();
    let mut src = Some(dst.clone());
    if !std::path::Path::new(&dst).exists() {
        src = _load_image_to_edit_path(ctx, attachment_id, &ImageSize::Named("full".into()))?;
    }
    let Some(src) = src.filter(|s| !s.is_empty()) else { return Ok(None) };
    let base = php::wp_basename(&dst, "");
    let dst = dst.replace(&base, &format!("copy-{base}"));
    let dir = php::dirname(&dst);
    let dst = format!("{dir}/{}", wp_unique_filename(ctx, &dir, &php::wp_basename(&dst, ""), None));
    wp_mkdir_p(&php::dirname(&dst));
    Ok(std::fs::copy(&src, &dst).ok().map(|_| dst))
}

/// `wp_crop_image( $src, ... )`; `src` is an attachment ID (numeric) or a path. Returns the
/// new file path.
#[allow(clippy::too_many_arguments)]
pub fn wp_crop_image(
    ctx: &Ctx,
    src: &str,
    src_x: f64,
    src_y: f64,
    src_w: f64,
    src_h: f64,
    dst_w: f64,
    dst_h: f64,
    src_abs: bool,
    dst_file: Option<&str>,
) -> RfResult<Result<String, WpError>> {
    let mut src_file = src.to_string();
    let mut src_path = src.to_string();
    if rf_core::php::is_numeric(src) {
        let id = rf_core::php::intval(src) as u64;
        src_file = get_attached_file(ctx, id, false)?.unwrap_or_default();
        src_path = if !std::path::Path::new(&src_file).exists() {
            _load_image_to_edit_path(ctx, id, &ImageSize::Named("full".into()))?.unwrap_or_default()
        } else {
            src_file.clone()
        };
    }
    let mut editor = match wp_get_image_editor(ctx, &src_path, &Map::new()) {
        Ok(e) => e,
        Err(e) => return Ok(Err(e)),
    };
    if let Err(e) = editor.crop(ctx, src_x, src_y, src_w, src_h, Some(dst_w), Some(dst_h), src_abs) {
        return Ok(Err(e));
    }
    let dst = match dst_file.filter(|d| !d.is_empty()) {
        Some(d) => d.to_string(),
        None => {
            let b = php::wp_basename(&src_file, "");
            src_file.replace(&b, &format!("cropped-{b}"))
        }
    };
    let dir = php::dirname(&dst);
    wp_mkdir_p(&dir);
    let dst = format!("{dir}/{}", wp_unique_filename(ctx, &dir, &php::wp_basename(&dst, ""), None));
    match editor.save(ctx, Some(&dst), None) {
        Err(e) => Ok(Err(e)),
        Ok(r) if !r.path.is_empty() => Ok(Ok(r.path)),
        Ok(_) => Ok(Ok(dst)),
    }
}

/// `wp_copy_parent_attachment_properties( $cropped, $parent_attachment_id, $context )`.
pub fn wp_copy_parent_attachment_properties(ctx: &Ctx, cropped: &str, parent_attachment_id: u64, context: &str) -> RfResult<Map<String, Value>> {
    let parent = rf_models::posts::get_post(ctx, parent_attachment_id)?.unwrap_or_default();
    let parent_url = wp_get_attachment_url(ctx, parent.id)?.unwrap_or_default();
    let parent_basename = php::wp_basename(&parent_url, "");
    let url = parent_url.replace(&parent_basename, &php::wp_basename(cropped, ""));
    let image_type = wp_getimagesize(ctx, cropped, None).map(|s| s.mime).unwrap_or_else(|| "image/jpeg".into());
    let sanitized = rf_formatting::sanitize::sanitize_file_name(ctx, &parent.post_title);
    let use_title = !parent.post_title.trim().is_empty() && parent_basename != sanitized && php::pathinfo_filename(&parent_basename) != sanitized;
    let use_desc = !parent.post_content.trim().is_empty();
    let mut a = Map::new();
    a.insert("post_title".into(), json!(if use_title { parent.post_title.clone() } else { php::wp_basename(cropped, "") }));
    a.insert("post_content".into(), json!(if use_desc { parent.post_content.clone() } else { url.clone() }));
    a.insert("post_mime_type".into(), json!(image_type));
    a.insert("guid".into(), json!(url));
    a.insert("context".into(), json!(context));
    if !parent.post_excerpt.trim().is_empty() {
        a.insert("post_excerpt".into(), json!(parent.post_excerpt));
    }
    let alt = to_php_string(&rf_models::meta::get_post_meta(ctx, parent.id, "_wp_attachment_image_alt", true)?);
    if !alt.trim().is_empty() {
        a.insert("meta_input".into(), json!({"_wp_attachment_image_alt": alt.replace('\\', "\\\\").replace('\'', "\\'").replace('"', "\\\"")}));
    }
    a.insert("post_parent".into(), json!(parent_attachment_id));
    Ok(a)
}
