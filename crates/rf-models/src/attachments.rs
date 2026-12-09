//! Attachments — ports of the attachment parts of wp-includes/post.php, functions.php and
//! media.php: `wp_upload_dir()`, `_wp_upload_dir()`, `wp_get_upload_dir()`,
//! `get_attached_file()`, `update_attached_file()`, `_wp_relative_upload_path()`,
//! `wp_get_attachment_metadata()`, `wp_update_attachment_metadata()`,
//! `wp_get_attachment_url()`, `wp_get_attachment_caption()`, `wp_attachment_is()`,
//! `wp_attachment_is_image()`, `wp_insert_attachment()`, `wp_delete_attachment()`,
//! `wp_delete_attachment_files()`, `image_downsize()`, `image_get_intermediate_size()`,
//! `wp_get_attachment_image_src()`, `wp_get_attachment_image_url()`,
//! `image_constrain_size_for_editor()`, `wp_constrain_dimensions()`,
//! `wp_get_registered_image_subsizes()`, and post thumbnails
//! (`get_post_thumbnail_id()`, `has_post_thumbnail()`, `set_post_thumbnail()`,
//! `delete_post_thumbnail()`).
//! OWNER: content agent.

use crate::meta::{delete_metadata, delete_metadata_by_mid, delete_post_meta, get_post_meta, update_post_meta};
use crate::posts::formatting::wp_basename;
use crate::posts::{clean_post_cache_for, get_object_taxonomies, get_post};
use crate::types::Post;
use indexmap::IndexMap;
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_i64, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, WpError, json};

// ---------------------------------------------------------------------------------------
// Upload directory
// ---------------------------------------------------------------------------------------

/// The array returned by `wp_upload_dir()`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UploadDir {
    pub path: String,
    pub url: String,
    pub subdir: String,
    pub basedir: String,
    pub baseurl: String,
    /// `false` in PHP when `None`.
    pub error: Option<String>,
}

impl UploadDir {
    /// As the PHP array.
    pub fn to_value(&self) -> Value {
        json!({
            "path": self.path, "url": self.url, "subdir": self.subdir, "basedir": self.basedir,
            "baseurl": self.baseurl, "error": self.error.clone().map(Value::String).unwrap_or(Value::Bool(false)),
        })
    }
    /// From the PHP array (e.g. an `upload_dir` filter result).
    pub fn from_value(v: &Value) -> UploadDir {
        let s = |k: &str| v.get(k).map(to_php_string).unwrap_or_default();
        UploadDir {
            path: s("path"),
            url: s("url"),
            subdir: s("subdir"),
            basedir: s("basedir"),
            baseurl: s("baseurl"),
            error: v.get("error").filter(|e| truthy(e)).map(to_php_string),
        }
    }
}

/// `ABSPATH` (the web root, with a trailing slash).
pub fn abspath(ctx: &Ctx) -> String {
    rf_core::util::trailingslashit(&ctx.cfg().web_root.to_string_lossy())
}

/// `path_is_absolute( $path )`.
pub fn path_is_absolute(path: &str) -> bool {
    static WIN: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[a-zA-Z]:\\").unwrap());
    if wp_is_stream(path) && (std::path::Path::new(path).is_dir() || std::path::Path::new(path).is_file()) {
        return true;
    }
    if path.is_empty() || path.starts_with('.') {
        return false;
    }
    WIN.is_match(path) || path.starts_with('/') || path.starts_with('\\')
}

fn wp_is_stream(path: &str) -> bool {
    path.find("://").is_some_and(|i| i > 0)
}

/// `path_join( $base, $path )`.
pub fn path_join(base: &str, path: &str) -> String {
    if path_is_absolute(path) {
        return path.to_string();
    }
    format!("{}/{}", base.trim_end_matches('/'), path)
}

/// PHP `dirname()` for '/'-separated paths.
pub fn php_dirname(path: &str) -> String {
    let p = path.trim_end_matches('/');
    if p.is_empty() {
        return if path.starts_with('/') { "/".into() } else { ".".into() };
    }
    match p.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = p[..i].trim_end_matches('/');
            if d.is_empty() { "/".into() } else { d.to_string() }
        }
    }
}

/// `_wp_upload_dir( $time )` (single site; `UPLOADS` honoured).
pub fn _wp_upload_dir(ctx: &Ctx, time: Option<&str>) -> UploadDir {
    let siteurl = rf_core::options::get_option_str(ctx, "siteurl");
    let upload_path = rf_core::options::get_option_str(ctx, "upload_path").trim().to_string();
    let abs = abspath(ctx);
    let content_dir = ctx.cfg().content_dir().to_string_lossy().into_owned();
    let mut dir = if upload_path.is_empty() || upload_path == "0" || upload_path == "wp-content/uploads" {
        format!("{content_dir}/uploads")
    } else if !upload_path.starts_with(&abs) {
        path_join(&abs, &upload_path)
    } else {
        upload_path.clone()
    };
    let mut url = rf_core::options::get_option_str(ctx, "upload_url_path");
    if url.is_empty() || url == "0" {
        url = if upload_path.is_empty() || upload_path == "0" || upload_path == "wp-content/uploads" || upload_path == dir {
            format!("{}/uploads", rf_core::links::content_url(ctx, ""))
        } else {
            format!("{}{upload_path}", rf_core::util::trailingslashit(&siteurl))
        };
    }
    if let Some(up) = ctx.cfg().constant("UPLOADS") {
        dir = format!("{abs}{up}");
        url = format!("{}{up}", rf_core::util::trailingslashit(&siteurl));
    }
    let basedir = dir.clone();
    let baseurl = url.clone();
    let mut subdir = String::new();
    if rf_core::options::get_option_bool(ctx, "uploads_use_yearmonth_folders") {
        let t = match time {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => crate::posts::time::current_time_mysql(ctx, false),
        };
        let y = t.get(0..4).unwrap_or("");
        let m = t.get(5..7).unwrap_or("");
        subdir = format!("/{y}/{m}");
    }
    UploadDir { path: format!("{dir}{subdir}"), url: format!("{url}{subdir}"), subdir, basedir, baseurl, error: None }
}

/// `wp_upload_dir( $time, $create_dir )`.
pub fn wp_upload_dir(ctx: &Ctx, time: Option<&str>, create_dir: bool) -> UploadDir {
    let raw = _wp_upload_dir(ctx, time);
    let mut uploads = if rf_core::hooks::has_filter(ctx, "upload_dir") {
        UploadDir::from_value(&apply_filters(ctx, "upload_dir", raw.to_value(), &[]))
    } else {
        raw
    };
    if create_dir && std::fs::create_dir_all(&uploads.path).is_err() {
        let abs = abspath(ctx);
        let error_path = if uploads.basedir.starts_with(&abs) {
            format!("{}{}", uploads.basedir.replacen(&abs, "", 1), uploads.subdir)
        } else {
            format!("{}{}", wp_basename(&uploads.basedir), uploads.subdir)
        };
        uploads.error = Some(format!(
            "Unable to create directory {}. Is its parent directory writable by the server?",
            crate::posts::formatting::htmlspecialchars(&error_path)
        ));
    }
    uploads
}

/// `wp_get_upload_dir()` — `wp_upload_dir( null, false )`.
pub fn wp_get_upload_dir(ctx: &Ctx) -> UploadDir {
    wp_upload_dir(ctx, None, false)
}

// ---------------------------------------------------------------------------------------
// Attached file / metadata / url
// ---------------------------------------------------------------------------------------

/// `get_attached_file( $attachment_id, $unfiltered )` — `None` for an empty/false result.
pub fn get_attached_file(ctx: &Ctx, attachment_id: u64, unfiltered: bool) -> RfResult<Option<String>> {
    let mut file = to_php_string(&get_post_meta(ctx, attachment_id, "_wp_attached_file", true)?);
    static WIN: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^.:\\").unwrap());
    if !file.is_empty() && file != "0" && !file.starts_with('/') && !WIN.is_match(&file) {
        let uploads = wp_get_upload_dir(ctx);
        if uploads.error.is_none() {
            file = format!("{}/{file}", uploads.basedir);
        }
    }
    if !unfiltered {
        file = apply_filters_str(ctx, "get_attached_file", file, &[json!(attachment_id)]);
    }
    Ok(if file.is_empty() { None } else { Some(file) })
}

/// `_wp_relative_upload_path( $path )`.
pub fn _wp_relative_upload_path(ctx: &Ctx, path: &str) -> String {
    let uploads = wp_get_upload_dir(ctx);
    let mut new_path = path.to_string();
    if !uploads.basedir.is_empty() && new_path.starts_with(&uploads.basedir) {
        new_path = new_path.replace(&uploads.basedir, "").trim_start_matches('/').to_string();
    }
    apply_filters_str(ctx, "_wp_relative_upload_path", new_path, &[json!(path)])
}

/// `update_attached_file( $attachment_id, $file )`.
pub fn update_attached_file(ctx: &Ctx, attachment_id: u64, file: &str) -> RfResult<bool> {
    if get_post(ctx, attachment_id)?.is_none() {
        return Ok(false);
    }
    let file = apply_filters_str(ctx, "update_attached_file", file, &[json!(attachment_id)]);
    let file = _wp_relative_upload_path(ctx, &file);
    if !file.is_empty() && file != "0" {
        update_post_meta(ctx, attachment_id, "_wp_attached_file", json!(file), &json!(""))
    } else {
        delete_post_meta(ctx, attachment_id, "_wp_attached_file", &json!(""))
    }
}

/// `wp_get_attachment_metadata( $attachment_id, $unfiltered )` — `None` for `false`.
pub fn wp_get_attachment_metadata(ctx: &Ctx, attachment_id: u64, unfiltered: bool) -> RfResult<Option<Map<String, Value>>> {
    if attachment_id == 0 {
        return Ok(None);
    }
    let data = get_post_meta(ctx, attachment_id, "_wp_attachment_metadata", true)?;
    let Some(m) = data.as_object().filter(|m| !m.is_empty()).cloned() else { return Ok(None) };
    if unfiltered {
        return Ok(Some(m));
    }
    let v = apply_filters(ctx, "wp_get_attachment_metadata", Value::Object(m), &[json!(attachment_id)]);
    let Value::Object(mut m) = v else { return Ok(None) };
    if m.get("sizes").is_some_and(|s| !s.is_object() && !s.is_array()) {
        m.insert("sizes".into(), json!({}));
    }
    Ok(Some(m))
}

/// `wp_update_attachment_metadata( $attachment_id, $data )`.
pub fn wp_update_attachment_metadata(ctx: &Ctx, attachment_id: u64, data: Value) -> RfResult<bool> {
    let Some(post) = get_post(ctx, attachment_id)? else { return Ok(false) };
    let data = apply_filters(ctx, "wp_update_attachment_metadata", data, &[json!(post.id)]);
    if truthy(&data) && !(data.is_object() && data.as_object().is_some_and(Map::is_empty)) {
        update_post_meta(ctx, post.id, "_wp_attachment_metadata", data, &json!(""))
    } else {
        delete_post_meta(ctx, post.id, "_wp_attachment_metadata", &json!(""))
    }
}

/// `_wp_get_attachment_relative_path( $file )`.
pub fn _wp_get_attachment_relative_path(file: &str) -> String {
    let dirname = php_dirname(file);
    if dirname == "." {
        return String::new();
    }
    if let Some(i) = dirname.find("wp-content/uploads") {
        return dirname[i + 18..].trim_start_matches('/').to_string();
    }
    dirname
}

/// `wp_get_attachment_url( $attachment_id )` — `None` for `false`.
pub fn wp_get_attachment_url(ctx: &Ctx, attachment_id: u64) -> RfResult<Option<String>> {
    let Some(post) = get_post(ctx, attachment_id)? else { return Ok(None) };
    if post.post_type != "attachment" {
        return Ok(None);
    }
    let mut url = String::new();
    let file = to_php_string(&get_post_meta(ctx, post.id, "_wp_attached_file", true)?);
    if !file.is_empty() && file != "0" {
        let uploads = wp_get_upload_dir(ctx);
        if uploads.error.is_none() {
            if file.starts_with(&uploads.basedir) {
                url = file.replace(&uploads.basedir, &uploads.baseurl);
            } else if file.contains("wp-content/uploads") {
                url = format!(
                    "{}{}",
                    rf_core::util::trailingslashit(&format!("{}/{}", uploads.baseurl, _wp_get_attachment_relative_path(&file))),
                    wp_basename(&file)
                );
            } else {
                url = format!("{}/{file}", uploads.baseurl);
            }
        }
    }
    if url.is_empty() {
        url = crate::posts::get_post_field_str(ctx, "guid", post.id, "raw")?;
        url = apply_filters_str(ctx, "get_the_guid", url, &[json!(post.id)]);
    }
    if rf_core::links::is_ssl(ctx) {
        url = rf_core::links::set_url_scheme(ctx, &url, None);
    }
    let url = apply_filters_str(ctx, "wp_get_attachment_url", url, &[json!(post.id)]);
    Ok(if url.is_empty() { None } else { Some(url) })
}

/// `wp_get_attachment_caption( $post_id )` — `None` for `false`.
pub fn wp_get_attachment_caption(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    let Some(post) = get_post(ctx, post_id)?.filter(|p| p.post_type == "attachment") else { return Ok(None) };
    Ok(Some(apply_filters_str(ctx, "wp_get_attachment_caption", post.post_excerpt, &[json!(post.id)])))
}

/// `wp_get_audio_extensions()`.
pub fn wp_get_audio_extensions(ctx: &Ctx) -> Vec<String> {
    let v = apply_filters(ctx, "wp_audio_extensions", json!(["mp3", "ogg", "flac", "m4a", "wav"]), &[]);
    v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()
}

/// `wp_get_video_extensions()`.
pub fn wp_get_video_extensions(ctx: &Ctx) -> Vec<String> {
    let v = apply_filters(ctx, "wp_video_extensions", json!(["mp4", "m4v", "webm", "ogv", "flv"]), &[]);
    v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()
}

/// `wp_attachment_is( $type, $post )`.
pub fn wp_attachment_is(ctx: &Ctx, ty: &str, post_id: u64) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    let Some(file) = get_attached_file(ctx, post.id, false)? else { return Ok(false) };
    if post.post_mime_type.starts_with(&format!("{ty}/")) {
        return Ok(true);
    }
    let (Some(ext), _) = crate::posts::counts::wp_check_filetype(ctx, &file, None) else { return Ok(false) };
    if post.post_mime_type != "import" {
        return Ok(ty == ext);
    }
    Ok(match ty {
        "image" => ["jpg", "jpeg", "jpe", "gif", "png", "webp", "avif", "heic"].contains(&ext.as_str()),
        "audio" => wp_get_audio_extensions(ctx).contains(&ext),
        "video" => wp_get_video_extensions(ctx).contains(&ext),
        _ => ty == ext,
    })
}

/// `wp_attachment_is_image( $post )`.
pub fn wp_attachment_is_image(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    wp_attachment_is(ctx, "image", post_id)
}

// ---------------------------------------------------------------------------------------
// Insert / delete
// ---------------------------------------------------------------------------------------

/// `wp_insert_attachment( $args, $file, $parent_post_id, true, $fire_after_hooks )`.
pub fn wp_insert_attachment(
    ctx: &Ctx,
    args: &Value,
    file: Option<&str>,
    parent_post_id: u64,
    fire_after_hooks: bool,
) -> RfResult<Result<u64, WpError>> {
    let defaults = json!({"file": file.map(Value::from).unwrap_or(Value::Bool(false)), "post_parent": 0});
    let mut data = rf_core::util::wp_parse_args(args, &defaults);
    if parent_post_id != 0 {
        data["post_parent"] = json!(parent_post_id);
    }
    data["post_type"] = json!("attachment");
    crate::posts::wp_insert_post(ctx, &data, fire_after_hooks)
}

/// `MEDIA_TRASH` (default false).
fn media_trash(ctx: &Ctx) -> bool {
    ctx.cfg().constant_bool("MEDIA_TRASH", false)
}

/// `wp_delete_file( $file )`.
pub fn wp_delete_file(ctx: &Ctx, file: &str) -> bool {
    let delete = apply_filters_str(ctx, "wp_delete_file", file, &[]);
    !delete.is_empty() && std::fs::remove_file(&delete).is_ok()
}

/// `wp_delete_file_from_directory( $file, $directory )`.
pub fn wp_delete_file_from_directory(ctx: &Ctx, file: &str, directory: &str) -> bool {
    let (Ok(rf), Ok(rd)) = (std::fs::canonicalize(file), std::fs::canonicalize(directory)) else { return false };
    let rf = rf.to_string_lossy().into_owned();
    let rd = rf_core::util::trailingslashit(&rd.to_string_lossy());
    if !rf.starts_with(&rd) {
        return false;
    }
    wp_delete_file(ctx, file)
}

/// `wp_delete_attachment_files( $post_id, $meta, $backup_sizes, $file )`.
pub fn wp_delete_attachment_files(
    ctx: &Ctx,
    post_id: u64,
    meta: &Map<String, Value>,
    backup_sizes: &Value,
    file: &str,
) -> RfResult<bool> {
    let uploads = wp_get_upload_dir(ctx);
    let base = wp_basename(file);
    let mut deleted = true;
    let mut intermediate_dir: Option<String> = None;
    let dir_of_file = || path_join(&uploads.basedir, &php_dirname(file));
    if let Some(thumb) = meta.get("thumb").filter(|t| truthy(t)).map(to_php_string) {
        let db = ctx.db();
        let like = format!("%{}%", rf_core::db::esc_like(&thumb));
        let other = db.get_row(
            &format!("SELECT meta_id FROM {} WHERE meta_key = '_wp_attachment_metadata' AND meta_value LIKE ? AND post_id <> ?", db.postmeta()),
            (like, post_id),
        )?;
        if other.is_none() {
            let thumbfile = file.replace(&base, &thumb);
            if !thumbfile.is_empty() {
                let thumbfile = path_join(&uploads.basedir, &thumbfile);
                if !wp_delete_file_from_directory(ctx, &thumbfile, &dir_of_file()) {
                    deleted = false;
                }
            }
        }
    }
    if let Some(Value::Object(sizes)) = meta.get("sizes") {
        let dir = dir_of_file();
        for info in sizes.values() {
            let f = info.get("file").map(to_php_string).unwrap_or_default();
            let inter = file.replace(&base, &f);
            if !inter.is_empty() && !wp_delete_file_from_directory(ctx, &path_join(&uploads.basedir, &inter), &dir) {
                deleted = false;
            }
        }
        intermediate_dir = Some(dir);
    }
    for key in ["original_image", "source_image", "animated_video", "animated_video_poster"] {
        let Some(name) = meta.get(key).filter(|v| v.is_string() && truthy(v)).map(to_php_string) else { continue };
        let dir = intermediate_dir.get_or_insert_with(dir_of_file).clone();
        let f = file.replace(&base, &name);
        if !f.is_empty() && !wp_delete_file_from_directory(ctx, &path_join(&uploads.basedir, &f), &dir) {
            deleted = false;
        }
    }
    let backups: Vec<Value> = match backup_sizes {
        Value::Object(m) => m.values().cloned().collect(),
        Value::Array(a) => a.clone(),
        _ => Vec::new(),
    };
    if !backups.is_empty() || backup_sizes.is_object() {
        let mfile = meta.get("file").map(to_php_string).unwrap_or_default();
        let del_dir = path_join(&uploads.basedir, &php_dirname(&mfile));
        for size in backups {
            let f = path_join(&php_dirname(&mfile), &size.get("file").map(to_php_string).unwrap_or_default());
            if !f.is_empty() && !wp_delete_file_from_directory(ctx, &path_join(&uploads.basedir, &f), &del_dir) {
                deleted = false;
            }
        }
    }
    if !wp_delete_file_from_directory(ctx, file, &uploads.basedir) {
        deleted = false;
    }
    Ok(deleted)
}

/// `wp_delete_attachment( $post_id, $force_delete )`.
pub fn wp_delete_attachment(ctx: &Ctx, post_id: u64, force_delete: bool) -> RfResult<Option<Post>> {
    let db = ctx.db();
    let posts = db.posts();
    if db.get_row(&format!("SELECT * FROM {posts} WHERE ID = ?"), (post_id,))?.is_none() {
        return Ok(None);
    }
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    if post.post_type != "attachment" {
        return Ok(None);
    }
    if !force_delete && crate::posts::delete::empty_trash_days(ctx) != 0 && media_trash(ctx) && post.post_status != "trash" {
        return crate::posts::wp_trash_post(ctx, post_id);
    }
    let pv = post.to_value();
    let check = apply_filters(ctx, "pre_delete_attachment", Value::Null, &[pv.clone(), json!(force_delete)]);
    if !check.is_null() {
        return Ok(if truthy(&check) { Some(crate::posts::post_from_value(&check).unwrap_or(post)) } else { None });
    }
    delete_post_meta(ctx, post_id, "_wp_trash_meta_status", &json!(""))?;
    delete_post_meta(ctx, post_id, "_wp_trash_meta_time", &json!(""))?;
    let meta = wp_get_attachment_metadata(ctx, post_id, false)?.unwrap_or_default();
    let backup_sizes = get_post_meta(ctx, post.id, "_wp_attachment_backup_sizes", true)?;
    let file = get_attached_file(ctx, post_id, false)?.unwrap_or_default();
    do_action(ctx, "delete_attachment", &[json!(post_id), pv.clone()]);
    crate::posts::terms_bridge::delete_object_term_relationships(ctx, post_id, &["category".into(), "post_tag".into()])?;
    crate::posts::terms_bridge::delete_object_term_relationships(ctx, post_id, &get_object_taxonomies(ctx, &post.post_type))?;
    delete_metadata(ctx, "post", 0, "_thumbnail_id", &json!(post_id), true)?;
    let comment_ids = db.get_col(
        &format!("SELECT comment_ID FROM {} WHERE comment_post_ID = ? ORDER BY comment_ID DESC", db.comments()),
        (post_id,),
    )?;
    for cid in comment_ids {
        let cid = rf_core::php::intval(&cid) as u64;
        let mids = db.get_col(&format!("SELECT meta_id FROM {} WHERE comment_id = ?", db.commentmeta()), (cid,))?;
        do_action(ctx, "delete_comment", &[json!(cid), Value::Null]);
        for mid in mids {
            delete_metadata_by_mid(ctx, "comment", rf_core::php::intval(&mid) as u64)?;
        }
        db.delete(&db.comments(), &[("comment_ID", DbValue::from(cid))])?;
        do_action(ctx, "deleted_comment", &[json!(cid), Value::Null]);
    }
    let mids = db.get_col(&format!("SELECT meta_id FROM {} WHERE post_id = ? ", db.postmeta()), (post_id,))?;
    for mid in mids {
        delete_metadata_by_mid(ctx, "post", rf_core::php::intval(&mid) as u64)?;
    }
    do_action(ctx, "delete_post", &[json!(post_id), pv.clone()]);
    if db.delete(&posts, &[("ID", DbValue::from(post_id))])? == 0 {
        return Ok(None);
    }
    do_action(ctx, "deleted_post", &[json!(post_id), pv]);
    if !file.is_empty() {
        wp_delete_attachment_files(ctx, post_id, &meta, &backup_sizes, &file)?;
    }
    clean_post_cache_for(ctx, &post);
    Ok(Some(post))
}

// ---------------------------------------------------------------------------------------
// Image sizes
// ---------------------------------------------------------------------------------------

/// `$_wp_additional_image_sizes` (`add_image_size()`), name → (width, height, crop).
#[derive(Debug, Clone, Default)]
pub struct AdditionalImageSizes {
    pub sizes: IndexMap<String, (i64, i64, Value)>,
}

/// `add_image_size( $name, $width, $height, $crop )` at boot.
pub fn add_image_size(b: &mut AppBuilder, name: &str, width: i64, height: i64, crop: Value) {
    b.registry::<AdditionalImageSizes>().sizes.insert(name.to_string(), (width.max(0), height.max(0), crop));
}

/// `has_image_size( $name )`.
pub fn has_image_size(ctx: &Ctx, name: &str) -> bool {
    ctx.reg::<AdditionalImageSizes>().is_some_and(|r| r.sizes.contains_key(name))
}

fn additional_sizes(ctx: &Ctx) -> IndexMap<String, (i64, i64, Value)> {
    ctx.reg::<AdditionalImageSizes>().map(|r| r.sizes.clone()).unwrap_or_default()
}

/// A requested image size: a registered name (`thumbnail`, `full` ...) or `[width, height]`.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageSize {
    Named(String),
    Dims(i64, i64),
}

impl ImageSize {
    fn to_value(&self) -> Value {
        match self {
            ImageSize::Named(n) => json!(n),
            ImageSize::Dims(w, h) => json!([w, h]),
        }
    }
}

/// `get_intermediate_image_sizes()`.
pub fn get_intermediate_image_sizes(ctx: &Ctx) -> Vec<String> {
    let mut s: Vec<String> = ["thumbnail", "medium", "medium_large", "large"].iter().map(|s| s.to_string()).collect();
    s.extend(additional_sizes(ctx).keys().cloned());
    let v = apply_filters(ctx, "intermediate_image_sizes", json!(s), &[]);
    v.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default()
}

/// `wp_get_registered_image_subsizes()` — name → `{width, height, crop}`.
pub fn wp_get_registered_image_subsizes(ctx: &Ctx) -> IndexMap<String, Value> {
    let add = additional_sizes(ctx);
    let mut out = IndexMap::new();
    for name in get_intermediate_image_sizes(ctx) {
        let (w, h, crop) = match add.get(&name) {
            Some((w, h, c)) => (*w, *h, c.clone()),
            None => (
                rf_core::options::get_option_i64(ctx, &format!("{name}_size_w")),
                rf_core::options::get_option_i64(ctx, &format!("{name}_size_h")),
                rf_core::options::get_option(ctx, &format!("{name}_crop")),
            ),
        };
        if w == 0 && h == 0 {
            continue;
        }
        let crop = if crop.as_array().is_some_and(|a| !a.is_empty()) { crop } else { json!(truthy(&crop)) };
        out.insert(name, json!({"width": w, "height": h, "crop": crop}));
    }
    out
}

fn php_round(x: f64) -> i64 {
    x.round() as i64
}

/// `wp_constrain_dimensions( $current_width, $current_height, $max_width, $max_height )`.
pub fn wp_constrain_dimensions(ctx: &Ctx, cw: i64, ch: i64, max_w: i64, max_h: i64) -> (i64, i64) {
    if max_w == 0 && max_h == 0 {
        return (cw, ch);
    }
    let (mut wr, mut hr) = (1.0f64, 1.0f64);
    let (mut did_w, mut did_h) = (false, false);
    if max_w > 0 && cw > 0 && cw > max_w {
        wr = max_w as f64 / cw as f64;
        did_w = true;
    }
    if max_h > 0 && ch > 0 && ch > max_h {
        hr = max_h as f64 / ch as f64;
        did_h = true;
    }
    let smaller = wr.min(hr);
    let larger = wr.max(hr);
    let ratio = if php_round(cw as f64 * larger) > max_w || php_round(ch as f64 * larger) > max_h { smaller } else { larger };
    let mut w = php_round(cw as f64 * ratio).max(1);
    let mut h = php_round(ch as f64 * ratio).max(1);
    if did_w && w == max_w - 1 {
        w = max_w;
    }
    if did_h && h == max_h - 1 {
        h = max_h;
    }
    let v = apply_filters(
        ctx,
        "wp_constrain_dimensions",
        json!([w, h]),
        &[json!(cw), json!(ch), json!(max_w), json!(max_h)],
    );
    match v.as_array() {
        Some(a) if a.len() >= 2 => (value_intval(&a[0]), value_intval(&a[1])),
        _ => (w, h),
    }
}

/// `image_constrain_size_for_editor( $width, $height, $size, $context )`. `context`
/// defaults to `edit` in wp-admin and `display` elsewhere; the global `$content_width`
/// comes from `posts::ContentBridges::content_width` (see
/// [`image_constrain_size_for_editor_cw`] to pass it explicitly).
pub fn image_constrain_size_for_editor(ctx: &Ctx, width: i64, height: i64, size: &ImageSize, context: Option<&str>) -> (i64, i64) {
    let cw = crate::posts::insert::content_width(ctx);
    image_constrain_size_for_editor_cw(ctx, width, height, size, context, cw)
}

/// [`image_constrain_size_for_editor`] with an explicit `$content_width` (0 = unset).
pub fn image_constrain_size_for_editor_cw(
    ctx: &Ctx,
    width: i64,
    height: i64,
    size: &ImageSize,
    context: Option<&str>,
    content_width: i64,
) -> (i64, i64) {
    let context = match context {
        Some(c) if !c.is_empty() => c,
        _ => {
            if ctx.is_admin() {
                "edit"
            } else {
                "display"
            }
        }
    };
    let opt = |n: &str| rf_core::options::get_option_i64(ctx, n);
    let (mut mw, mut mh) = match size {
        ImageSize::Dims(w, h) => (*w, *h),
        ImageSize::Named(n) => match n.as_str() {
            "thumb" | "thumbnail" => {
                let (w, h) = (opt("thumbnail_size_w"), opt("thumbnail_size_h"));
                if w == 0 && h == 0 { (128, 96) } else { (w, h) }
            }
            "medium" => (opt("medium_size_w"), opt("medium_size_h")),
            "medium_large" => {
                let (mut w, h) = (opt("medium_large_size_w"), opt("medium_large_size_h"));
                if content_width > 0 {
                    w = w.min(content_width);
                }
                (w, h)
            }
            "large" => {
                let (mut w, h) = (opt("large_size_w"), opt("large_size_h"));
                if content_width > 0 {
                    w = w.min(content_width);
                }
                (w, h)
            }
            other => match additional_sizes(ctx).get(other) {
                Some((w, h, _)) => {
                    let mut w = *w;
                    if content_width > 0 && context == "edit" {
                        w = w.min(content_width);
                    }
                    (w, *h)
                }
                None => (width, height),
            },
        },
    };
    let v = apply_filters(ctx, "editor_max_image_size", json!([mw, mh]), &[size.to_value(), json!(context)]);
    if let Some(a) = v.as_array().filter(|a| a.len() >= 2) {
        mw = value_intval(&a[0]);
        mh = value_intval(&a[1]);
    }
    wp_constrain_dimensions(ctx, width, height, mw, mh)
}

/// `wp_fuzzy_number_match( $expected, $actual, $precision )`.
pub fn wp_fuzzy_number_match(expected: f64, actual: f64, precision: f64) -> bool {
    (expected - actual).abs() <= precision
}

/// `image_resize_dimensions( $orig_w, $orig_h, $dest_w, $dest_h, $crop )` →
/// `[dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h]`, `None` for `false`.
/// `crop`: `false`, `true` (center) or `["left"|"center"|"right", "top"|"center"|"bottom"]`.
/// A non-null `image_resize_dimensions` filter result is returned as is (`Err(value)`
/// when it is not an 8-element array).
pub fn image_resize_dimensions(
    ctx: &Ctx,
    orig_w: i64,
    orig_h: i64,
    dest_w: i64,
    dest_h: i64,
    crop: &Value,
) -> Option<[i64; 8]> {
    if orig_w <= 0 || orig_h <= 0 || (dest_w <= 0 && dest_h <= 0) {
        return None;
    }
    let out = apply_filters(
        ctx,
        "image_resize_dimensions",
        Value::Null,
        &[json!(orig_w), json!(orig_h), json!(dest_w), json!(dest_h), crop.clone()],
    );
    if !out.is_null() {
        let a = out.as_array().filter(|a| a.len() >= 8)?;
        let mut r = [0i64; 8];
        for (i, v) in a.iter().take(8).enumerate() {
            r[i] = value_intval(v);
        }
        return Some(r);
    }
    if dest_h == 0 {
        if orig_w < dest_w {
            return None;
        }
    } else if dest_w == 0 {
        if orig_h < dest_h {
            return None;
        }
    } else if orig_w < dest_w && orig_h < dest_h {
        return None;
    }
    let (new_w, new_h, crop_w, crop_h, s_x, s_y): (i64, i64, f64, f64, f64, f64);
    if rf_core::php::truthy(crop) {
        let aspect = orig_w as f64 / orig_h as f64;
        let mut nw = dest_w.min(orig_w);
        let mut nh = dest_h.min(orig_h);
        if nw == 0 {
            nw = (nh as f64 * aspect).round() as i64;
        }
        if nh == 0 {
            nh = (nw as f64 / aspect).round() as i64;
        }
        let ratio = (nw as f64 / orig_w as f64).max(nh as f64 / orig_h as f64);
        let cw = (nw as f64 / ratio).round();
        let ch = (nh as f64 / ratio).round();
        let (x, y) = match crop.as_array().filter(|a| a.len() == 2) {
            Some(a) => (to_php_string(&a[0]), to_php_string(&a[1])),
            None => ("center".to_string(), "center".to_string()),
        };
        s_x = match x.as_str() {
            "left" => 0.0,
            "right" => orig_w as f64 - cw,
            _ => ((orig_w as f64 - cw) / 2.0).floor(),
        };
        s_y = match y.as_str() {
            "top" => 0.0,
            "bottom" => orig_h as f64 - ch,
            _ => ((orig_h as f64 - ch) / 2.0).floor(),
        };
        new_w = nw;
        new_h = nh;
        crop_w = cw;
        crop_h = ch;
    } else {
        crop_w = orig_w as f64;
        crop_h = orig_h as f64;
        s_x = 0.0;
        s_y = 0.0;
        let (w, h) = wp_constrain_dimensions(ctx, orig_w, orig_h, dest_w, dest_h);
        new_w = w;
        new_h = h;
    }
    if wp_fuzzy_number_match(new_w as f64, orig_w as f64, 1.0) && wp_fuzzy_number_match(new_h as f64, orig_h as f64, 1.0) {
        let proceed = rf_core::php::truthy(&apply_filters(
            ctx,
            "wp_image_resize_identical_dimensions",
            json!(false),
            &[json!(orig_w), json!(orig_h)],
        ));
        if !proceed {
            return None;
        }
    }
    Some([0, 0, s_x as i64, s_y as i64, new_w, new_h, crop_w as i64, crop_h as i64])
}

/// `wp_get_original_image_path( $attachment_id, $unfiltered )` — `None` for non-images.
pub fn wp_get_original_image_path(ctx: &Ctx, attachment_id: u64, unfiltered: bool) -> RfResult<Option<String>> {
    if !wp_attachment_is_image(ctx, attachment_id)? {
        return Ok(None);
    }
    let meta = wp_get_attachment_metadata(ctx, attachment_id, false)?;
    let file = get_attached_file(ctx, attachment_id, unfiltered)?.unwrap_or_default();
    let original = match meta.as_ref().and_then(|m| m.get("original_image")).filter(|v| rf_core::php::truthy(v)) {
        Some(o) => {
            let o = to_php_string(o);
            if o.starts_with('/') || o.starts_with('\\') || (o.len() > 2 && o.as_bytes()[1] == b':') {
                o
            } else {
                // path_join( dirname( $image_file ), $original_image )
                let dir = php_dirname(&file);
                format!("{}/{o}", dir.trim_end_matches('/'))
            }
        }
        None => file,
    };
    Ok(Some(to_php_string(&apply_filters(ctx, "wp_get_original_image_path", json!(original), &[json!(attachment_id)]))))
}


fn wp_image_matches_ratio(ctx: &Ctx, sw: i64, sh: i64, tw: i64, th: i64) -> bool {
    let (constrained, expected) = if sw > tw {
        (wp_constrain_dimensions(ctx, sw, sh, tw, 0), (tw, th))
    } else {
        (wp_constrain_dimensions(ctx, tw, th, sw, 0), (sw, sh))
    };
    (constrained.0 - expected.0).abs() <= 1 && (constrained.1 - expected.1).abs() <= 1
}

/// `image_get_intermediate_size( $post_id, $size )` — the size data (`file`, `width`,
/// `height`, `mime-type`, `path`, `url`), `None` for `false`.
pub fn image_get_intermediate_size(ctx: &Ctx, post_id: u64, size: &ImageSize) -> RfResult<Option<Map<String, Value>>> {
    let Some(mut imagedata) = wp_get_attachment_metadata(ctx, post_id, false)? else { return Ok(None) };
    let sizes = imagedata.get("sizes").and_then(Value::as_object).cloned().unwrap_or_default();
    if sizes.is_empty() || matches!(size, ImageSize::Named(n) if n.is_empty()) {
        return Ok(None);
    }
    let iv = |m: &Map<String, Value>, k: &str| m.get(k).map(value_intval).unwrap_or(0);
    let mut data: Map<String, Value> = Map::new();
    match size {
        ImageSize::Dims(w, h) => {
            if !imagedata.contains_key("file")
                && let Some(full) = sizes.get("full").and_then(Value::as_object) {
                    imagedata.insert("height".into(), json!(iv(full, "height")));
                    imagedata.insert("width".into(), json!(iv(full, "width")));
                }
            let mut candidates: std::collections::BTreeMap<i64, Map<String, Value>> = Default::default();
            for d in sizes.values().filter_map(Value::as_object) {
                let (dw, dh) = (iv(d, "width"), iv(d, "height"));
                if dw == *w && dh == *h {
                    candidates.insert(dw * dh, d.clone());
                    break;
                }
                if dw >= *w && dh >= *h {
                    let same = if *w == 0 || *h == 0 {
                        wp_image_matches_ratio(ctx, dw, dh, iv(&imagedata, "width"), iv(&imagedata, "height"))
                    } else {
                        wp_image_matches_ratio(ctx, dw, dh, *w, *h)
                    };
                    if same {
                        candidates.insert(dw * dh, d.clone());
                    }
                }
            }
            if let Some((_, d)) = candidates.into_iter().next() {
                data = d;
            } else if let Some(t) = sizes.get("thumbnail").and_then(Value::as_object).filter(|t| {
                *w <= iv(t, "width") && *h <= iv(t, "width")
            }) {
                data = t.clone();
            } else {
                return Ok(None);
            }
            let (cw, chh) = image_constrain_size_for_editor(ctx, iv(&data, "width"), iv(&data, "height"), size, None);
            data.insert("width".into(), json!(cw));
            data.insert("height".into(), json!(chh));
        }
        ImageSize::Named(n) => {
            if let Some(d) = sizes.get(n).and_then(Value::as_object).filter(|d| !d.is_empty()) {
                data = d.clone();
            }
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    let file = data.get("file").map(to_php_string).unwrap_or_default();
    let ifile = imagedata.get("file").map(to_php_string).unwrap_or_default();
    if !data.get("path").is_some_and(truthy) && !file.is_empty() && !ifile.is_empty() {
        let file_url = wp_get_attachment_url(ctx, post_id)?.unwrap_or_default();
        data.insert("path".into(), json!(path_join(&php_dirname(&ifile), &file)));
        data.insert("url".into(), json!(path_join(&php_dirname(&file_url), &file)));
    }
    let v = apply_filters(ctx, "image_get_intermediate_size", Value::Object(data), &[json!(post_id), size.to_value()]);
    Ok(v.as_object().cloned())
}

/// An image source: `[url, width, height, is_intermediate]`.
pub type ImageSrc = (String, i64, i64, bool);

fn image_src_from_value(v: &Value) -> Option<ImageSrc> {
    let a = v.as_array()?;
    let url = a.first()?.as_str()?.to_string();
    Some((
        url,
        a.get(1).map(value_intval).unwrap_or(0),
        a.get(2).map(value_intval).unwrap_or(0),
        a.get(3).is_some_and(truthy),
    ))
}

/// `image_downsize( $id, $size )` — `None` for `false`. (The legacy `$meta['thumb']`
/// fallback, which needs `getimagesize()`, is not ported.)
pub fn image_downsize(ctx: &Ctx, id: u64, size: &ImageSize) -> RfResult<Option<ImageSrc>> {
    let is_image = wp_attachment_is_image(ctx, id)?;
    let out = apply_filters(ctx, "image_downsize", Value::Bool(false), &[json!(id), size.to_value()]);
    if truthy(&out) {
        return Ok(image_src_from_value(&out));
    }
    let mut img_url = wp_get_attachment_url(ctx, id)?.unwrap_or_default();
    let meta = wp_get_attachment_metadata(ctx, id, false)?.unwrap_or_default();
    let (mut width, mut height) = (0i64, 0i64);
    let mut is_intermediate = false;
    let mut basename = wp_basename(&img_url);
    if !is_image {
        let full = meta.get("sizes").and_then(|s| s.get("full")).and_then(Value::as_object).cloned();
        match full {
            Some(f) if !f.is_empty() => {
                let file = f.get("file").map(to_php_string).unwrap_or_default();
                img_url = img_url.replace(&basename, &file);
                basename = file;
                width = f.get("width").map(value_intval).unwrap_or(0);
                height = f.get("height").map(value_intval).unwrap_or(0);
            }
            _ => return Ok(None),
        }
    }
    if let Some(inter) = image_get_intermediate_size(ctx, id, size)? {
        img_url = img_url.replace(&basename, &inter.get("file").map(to_php_string).unwrap_or_default());
        width = inter.get("width").map(value_intval).unwrap_or(0);
        height = inter.get("height").map(value_intval).unwrap_or(0);
        is_intermediate = true;
    }
    if width == 0 && height == 0 && meta.contains_key("width") && meta.contains_key("height") {
        width = value_intval(&meta["width"]);
        height = value_intval(&meta["height"]);
    }
    if img_url.is_empty() {
        return Ok(None);
    }
    let (w, h) = image_constrain_size_for_editor(ctx, width, height, size, None);
    Ok(Some((img_url, w, h, is_intermediate)))
}

/// `wp_get_attachment_image_src( $attachment_id, $size, false )` — `None` for `false`.
pub fn wp_get_attachment_image_src(ctx: &Ctx, attachment_id: u64, size: &ImageSize) -> RfResult<Option<ImageSrc>> {
    wp_get_attachment_image_src_icon(ctx, attachment_id, size, false)
}

/// `wp_get_attachment_image_src( $attachment_id, $size, $icon )` — with `$icon`, a
/// non-image attachment falls back to its `wp_mime_type_icon()` (`.svg` icons are
/// reported as 48x64; raster icon dimensions are read from the PNG/GIF header).
pub fn wp_get_attachment_image_src_icon(
    ctx: &Ctx,
    attachment_id: u64,
    size: &ImageSize,
    icon: bool,
) -> RfResult<Option<ImageSrc>> {
    let mut image = image_downsize(ctx, attachment_id, size)?;
    if image.is_none()
        && icon
        && let Some(src) = wp_mime_type_icon(ctx, &attachment_id.to_string(), ".svg")?
    {
        let icon_dir = apply_filters_str(ctx, "icon_dir", default_icon_dir(ctx), &[]);
        let src_file = format!("{icon_dir}/{}", wp_basename(&src));
        let (width, height) = if src_file.to_ascii_lowercase().ends_with(".svg") {
            (48, 64)
        } else {
            raster_image_size(&src_file).unwrap_or((0, 0))
        };
        if !src.is_empty() && width != 0 && height != 0 {
            image = Some((src, width, height, false));
        }
    }
    let v = match &image {
        Some((u, w, h, i)) => json!([u, w, h, i]),
        None => Value::Bool(false),
    };
    let source = apply_filters(ctx, "wp_get_attachment_image_src", v, &[json!(attachment_id), size.to_value(), json!(icon)]);
    Ok(image_src_from_value(&source))
}

/// `ABSPATH . WPINC . '/images/media'` — the unfiltered icon directory.
fn default_icon_dir(ctx: &Ctx) -> String {
    format!("{}wp-includes/images/media", abspath(ctx))
}

/// Width/height of a PNG or GIF file from its header (the icon formats WordPress
/// ships); `None` when unreadable or another format.
fn raster_image_size(path: &str) -> Option<(i64, i64)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((i64::from(w), i64::from(h)));
    }
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]);
        let h = u16::from_le_bytes([bytes[8], bytes[9]]);
        return Some((i64::from(w), i64::from(h)));
    }
    None
}

/// `wp_mime_type_icon( $mime, $preferred_ext )`. `mime` is a MIME type or, when
/// numeric, an attachment ID (as in PHP). `None` when the (filtered) result is falsy.
/// Like PHP, the scanned icon list is cached per request under `icon_files` regardless
/// of `$preferred_ext`, and per-MIME results under `mime_type_icon_{$mime}`.
pub fn wp_mime_type_icon(ctx: &Ctx, mime: &str, preferred_ext: &str) -> RfResult<Option<String>> {
    let numeric = rf_core::php::is_numeric(mime);
    let mut icon: Value = Value::Null;
    if !numeric && let Some(v) = ctx.cache.borrow_mut().get(&format!("mime_type_icon_{mime}"), "default") {
        icon = v;
    }
    let mut preferred_ext = preferred_ext.to_string();
    if !preferred_ext.is_empty() && !preferred_ext.starts_with('.') {
        preferred_ext = format!(".{}", preferred_ext.to_lowercase());
    }
    let mut post_id: u64 = 0;
    // The MIME value passed to the filter: an `int` 0 when the ID matched no post.
    let mut mime_v: Value = json!(mime);
    if !truthy(&icon) {
        let mut post_mimes: Vec<String> = Vec::new();
        let mut mime_s = mime.to_string();
        if numeric {
            let id = rf_core::php::intval(mime.trim());
            match if id > 0 { get_post(ctx, id as u64)? } else { None } {
                Some(post) => {
                    post_id = post.id;
                    let file = get_attached_file(ctx, post_id, false)?.unwrap_or_default();
                    static EXT: once_cell::sync::Lazy<regex::Regex> =
                        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?s)\A.+?\.([^.]+)\z").unwrap());
                    let ext = EXT.captures(&file).map(|c| c[1].to_string()).unwrap_or(file);
                    if !ext.is_empty() {
                        post_mimes.push(ext.clone());
                        if let Some(t) = crate::posts::wp_ext2type(ctx, &ext) {
                            post_mimes.push(t);
                        }
                    }
                    mime_s = post.post_mime_type.clone();
                    mime_v = json!(mime_s);
                }
                None => {
                    mime_s = String::new();
                    mime_v = json!(0);
                }
            }
        } else {
            post_mimes.push(mime_s.clone());
        }

        let cached = ctx.cache.borrow_mut().get("icon_files", "default");
        let icon_files: Vec<(String, String)> = match cached.as_ref().and_then(Value::as_object) {
            Some(m) => m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect(),
            None => {
                let files = scan_icon_dirs(ctx, &preferred_ext);
                let obj: Map<String, Value> = files.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                ctx.cache.borrow_mut().add("icon_files", Value::Object(obj), "default");
                files
            }
        };

        // Icon basename minus extension = MIME wildcard.
        let mut types: IndexMap<String, String> = IndexMap::new();
        for (file, uri) in &icon_files {
            let base = wp_basename(file);
            let key = base.split('.').next().unwrap_or("").to_string();
            types.insert(key, uri.clone());
        }
        if !mime_s.is_empty() && mime_s != "0" {
            // PHP: substr( $mime, 0, strpos( $mime, '/' ) ) — `false` acts as 0, and
            // `false + 1` as 1.
            let slash = mime_s.find('/');
            post_mimes.push(mime_s[..slash.unwrap_or(0)].to_string());
            post_mimes.push(mime_s.get(slash.map_or(1, |p| p + 1)..).unwrap_or("").to_string());
            post_mimes.push(mime_s.replace('/', "_"));
        }
        let keys: Vec<&str> = types.keys().map(String::as_str).collect();
        let reals: Vec<&str> = post_mimes.iter().map(String::as_str).collect();
        let mut matches = crate::posts::wp_match_mime_types(&keys, &reals);
        matches.insert("default".into(), vec!["default".into()]);
        'outer: for wilds in matches.values() {
            for wild in wilds {
                if let Some(uri) = types.get(wild) {
                    icon = json!(uri);
                    if !numeric {
                        ctx.cache.borrow_mut().add(&format!("mime_type_icon_{mime_s}"), icon.clone(), "default");
                    }
                    break 'outer;
                }
            }
        }
    }
    let out = apply_filters(ctx, "wp_mime_type_icon", icon, &[mime_v, json!(post_id)]);
    Ok(if truthy(&out) { Some(to_php_string(&out)) } else { None })
}

/// The `icon_dir` / `icon_dir_uri` / `icon_dirs` scan of `wp_mime_type_icon()`:
/// `(absolute path, URI)` of the icons with `preferred_ext`, or of all icons when none
/// has it. Sub-directories are walked breadth-first; entries are sorted by name
/// (PHP uses `readdir()` order, which is filesystem-dependent).
fn scan_icon_dirs(ctx: &Ctx, preferred_ext: &str) -> Vec<(String, String)> {
    let icon_dir = apply_filters_str(ctx, "icon_dir", default_icon_dir(ctx), &[]);
    let icon_dir_uri = apply_filters_str(ctx, "icon_dir_uri", rf_core::links::includes_url(ctx, "images/media"), &[]);
    let mut seed = Map::new();
    seed.insert(icon_dir, json!(icon_dir_uri));
    let dirs_v = apply_filters(ctx, "icon_dirs", Value::Object(seed), &[]);
    let mut dirs: IndexMap<String, String> = match dirs_v.as_object() {
        Some(m) => m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect(),
        None => IndexMap::new(),
    };
    let (mut preferred, mut all) = (Vec::new(), Vec::new());
    while let Some((dir, uri)) = dirs.shift_remove_index(0) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for file in names {
            let file = wp_basename(&file);
            if file.starts_with('.') {
                continue;
            }
            let lower = file.to_lowercase();
            let ext = if lower.len() >= 4 { &lower[lower.len() - 4..] } else { lower.as_str() };
            if ![".svg", ".png", ".gif", ".jpg"].contains(&ext) {
                if std::path::Path::new(&format!("{dir}/{file}")).is_dir() {
                    dirs.insert(format!("{dir}/{file}"), format!("{uri}/{file}"));
                }
                continue;
            }
            let entry = (format!("{dir}/{file}"), format!("{uri}/{file}"));
            if ext == preferred_ext {
                preferred.push(entry.clone());
            }
            all.push(entry);
        }
    }
    if preferred.is_empty() { all } else { preferred }
}

/// `wp_get_attachment_image_url( $attachment_id, $size )` — `None` for `false`.
pub fn wp_get_attachment_image_url(ctx: &Ctx, attachment_id: u64, size: &ImageSize) -> RfResult<Option<String>> {
    Ok(wp_get_attachment_image_src(ctx, attachment_id, size)?.map(|i| i.0))
}

/// `get_site_icon_url( $size, $url )` (general-template.php, single site): the `site_icon`
/// attachment at `full` (`$size >= 512`) or `array( $size, $size )`, forced to https on SSL
/// requests, through the `get_site_icon_url` filter. The one implementation shared by the
/// login, admin bar, embed and REST code.
pub fn get_site_icon_url(ctx: &Ctx, size: i64, url: &str) -> String {
    let mut url = url.to_string();
    let site_icon_id = value_intval(&rf_core::options::get_option(ctx, "site_icon"));
    if site_icon_id > 0 {
        let size_data = if size >= 512 { ImageSize::Named("full".into()) } else { ImageSize::Dims(size, size) };
        match wp_get_attachment_image_url(ctx, site_icon_id as u64, &size_data) {
            Ok(Some(attachment_url)) if !attachment_url.is_empty() => {
                url = if rf_core::links::is_ssl(ctx) {
                    rf_core::links::set_url_scheme(ctx, &attachment_url, Some("https"))
                } else {
                    attachment_url
                };
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("get_site_icon_url: wp_get_attachment_image_url({site_icon_id}): {e}"),
        }
    }
    apply_filters_str(ctx, "get_site_icon_url", url, &[json!(size), json!(0)])
}

// ---------------------------------------------------------------------------------------
// Post thumbnails
// ---------------------------------------------------------------------------------------

/// `get_post_thumbnail_id( $post )` — `None` for `false` (no post).
pub fn get_post_thumbnail_id(ctx: &Ctx, post_id: u64) -> RfResult<Option<i64>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    let id = value_intval(&get_post_meta(ctx, post.id, "_thumbnail_id", true)?);
    Ok(Some(apply_filters_i64(ctx, "post_thumbnail_id", id, &[post.to_value()])))
}

/// `has_post_thumbnail( $post )`.
pub fn has_post_thumbnail(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let tid = get_post_thumbnail_id(ctx, post_id)?;
    let has = tid.is_some_and(|t| t != 0);
    let pv = get_post(ctx, post_id)?.map(|p| p.to_value()).unwrap_or(Value::Null);
    let tidv = tid.map(|t| json!(t)).unwrap_or(Value::Bool(false));
    Ok(apply_filters_bool(ctx, "has_post_thumbnail", has, &[pv, tidv]))
}

/// `set_post_thumbnail( $post, $thumbnail_id )`.
pub fn set_post_thumbnail(ctx: &Ctx, post_id: u64, thumbnail_id: u64) -> RfResult<bool> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(false) };
    if thumbnail_id == 0 || get_post(ctx, thumbnail_id)?.is_none() {
        return Ok(false);
    }
    if wp_get_attachment_image_src(ctx, thumbnail_id, &ImageSize::Named("thumbnail".into()))?.is_some() {
        update_post_meta(ctx, post.id, "_thumbnail_id", json!(thumbnail_id), &json!(""))
    } else {
        delete_post_meta(ctx, post.id, "_thumbnail_id", &json!(""))
    }
}

/// `delete_post_thumbnail( $post )`.
pub fn delete_post_thumbnail(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    match get_post(ctx, post_id)? {
        Some(p) => delete_post_meta(ctx, p.id, "_thumbnail_id", &json!("")),
        None => Ok(false),
    }
}

/// Boot defaults: `_wp_add_additional_image_sizes()` (1536x1536, 2048x2048).
pub(crate) fn register_default_hooks(b: &mut AppBuilder) {
    add_image_size(b, "1536x1536", 1536, 1536, json!(false));
    add_image_size(b, "2048x2048", 2048, 2048, json!(false));
}
