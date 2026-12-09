//! Upload handling: wp-admin/includes/file.php (`_wp_handle_upload()`,
//! `wp_handle_upload()`, `wp_handle_sideload()`), wp-includes/functions.php
//! (`wp_unique_filename()`, `wp_check_filetype_and_ext()`, `wp_upload_bits()`,
//! `wp_mkdir_p()`, `wp_filesize()`, `wp_is_stream()`), media.php `wp_max_upload_size()`
//! and wp-admin/includes/media.php `media_handle_upload()` / `media_handle_sideload()`.

use crate::mime::{get_allowed_mime_types, wp_check_filetype, wp_get_default_extension_for_mime_type, wp_get_image_mime};
use crate::php::{self, sprintf};
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_l10n::__;
use rf_models::attachments::{UploadDir, abspath, wp_get_upload_dir, wp_upload_dir};
use std::sync::Arc;

/// PHP's `upload_max_filesize` / `post_max_size` ini values (bytes). The defaults match the
/// reference PHP install (2M / 8M).
#[derive(Debug, Clone, Copy)]
pub struct UploadLimits {
    pub upload_max_filesize: i64,
    pub post_max_size: i64,
}

impl Default for UploadLimits {
    fn default() -> Self {
        UploadLimits { upload_max_filesize: 2 * 1024 * 1024, post_max_size: 8 * 1024 * 1024 }
    }
}

/// `wp_convert_hr_to_bytes( $value )` (`2M` → 2097152).
pub fn wp_convert_hr_to_bytes(value: &str) -> i64 {
    let v = value.trim().to_lowercase();
    let mut bytes = rf_core::php::intval(&v);
    if v.contains('g') {
        bytes = bytes.saturating_mul(1024 * 1024 * 1024);
    } else if v.contains('m') {
        bytes = bytes.saturating_mul(1024 * 1024);
    } else if v.contains('k') {
        bytes = bytes.saturating_mul(1024);
    }
    bytes
}

/// `wp_max_upload_size()`.
pub fn wp_max_upload_size(ctx: &Ctx) -> i64 {
    let l = ctx.reg::<UploadLimits>().copied().unwrap_or_default();
    let v = apply_filters(ctx, "upload_size_limit", json!(l.upload_max_filesize.min(l.post_max_size)), &[json!(l.upload_max_filesize), json!(l.post_max_size)]);
    value_intval(&v)
}

/// `wp_is_stream( $path )` against PHP's default stream wrappers.
pub fn wp_is_stream(path: &str) -> bool {
    match path.find("://") {
        Some(i) => matches!(&path[..i], "https" | "ftps" | "compress.zlib" | "php" | "file" | "glob" | "data" | "http" | "ftp" | "phar"),
        None => false,
    }
}

#[cfg(unix)]
fn mode_of(path: &str) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).ok().map(|m| m.permissions().mode())
}

#[cfg(unix)]
fn chmod(path: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn mode_of(_: &str) -> Option<u32> {
    None
}

#[cfg(not(unix))]
fn chmod(_: &str, _: u32) {}

/// "Set correct file permissions": `stat( dirname( $file ) )['mode'] & 0000666`.
pub fn chmod_like_parent(file: &str) {
    if let Some(m) = mode_of(&php::dirname(file)) {
        chmod(file, m & 0o666);
    }
}

/// `wp_mkdir_p( $target )`.
pub fn wp_mkdir_p(target: &str) -> bool {
    let mut t = target.to_string();
    let mut wrapper = None;
    if wp_is_stream(&t)
        && let Some((w, rest)) = t.clone().split_once("://")
    {
        wrapper = Some(w.to_string());
        t = rest.to_string();
    }
    t = t.replace("//", "/");
    if let Some(w) = wrapper {
        t = format!("{w}://{t}");
    }
    let mut t = t.trim_end_matches('/').to_string();
    if t.is_empty() {
        t = "/".into();
    }
    let p = std::path::Path::new(&t);
    if p.exists() {
        return p.is_dir();
    }
    if t.contains("../") {
        return false;
    }
    let mut parent = php::dirname(&t);
    while parent != "." && !std::path::Path::new(&parent).is_dir() && php::dirname(&parent) != parent {
        parent = php::dirname(&parent);
    }
    let perms = mode_of(&parent).map(|m| m & 0o7777).unwrap_or(0o777);
    if std::fs::create_dir_all(&t).is_ok() {
        // Re-apply the parent's permission bits (the umask may have removed some).
        let rest = t.get(parent.len() + 1..).unwrap_or("");
        let parts: Vec<&str> = rest.split('/').collect();
        for i in 1..=parts.len() {
            chmod(&format!("{parent}/{}", parts[..i].join("/")), perms);
        }
        return true;
    }
    false
}

/// `wp_filesize( $path )`.
pub fn wp_filesize(ctx: &Ctx, path: &str) -> i64 {
    let pre = apply_filters(ctx, "pre_wp_filesize", Value::Null, &[json!(path)]);
    let pre_num = match &pre {
        Value::Number(_) => Some(value_intval(&pre)),
        Value::String(s) if rf_core::php::is_numeric(s) => Some(value_intval(&pre)),
        _ => None,
    };
    if let Some(n) = pre_num
        && n >= 0
    {
        return n;
    }
    let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    let v = apply_filters(ctx, "wp_filesize", json!(size), &[json!(path)]);
    let n = match &v {
        Value::Number(_) => value_intval(&v),
        Value::String(s) if rf_core::php::is_numeric(s) => value_intval(&v),
        _ => 0,
    };
    n.max(0)
}

/// `$unique_filename_callback( $dir, $name, $ext )`.
pub type UniqueFilenameCallback = Arc<dyn Fn(&Ctx, &str, &str, &str) -> String + Send + Sync>;

fn scandir(dir: &str) -> Option<Vec<String>> {
    let mut v: Vec<String> = std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.push(".".into());
    v.push("..".into());
    v.sort();
    Some(v)
}

/// `wp_unique_filename( $dir, $filename, $unique_filename_callback )`.
pub fn wp_unique_filename(ctx: &Ctx, dir: &str, filename: &str, callback: Option<&UniqueFilenameCallback>) -> String {
    let mut filename = rf_formatting::sanitize::sanitize_file_name(ctx, filename);
    let mut number = String::new();
    let mut alt_filenames: IndexMap<String, String> = IndexMap::new();
    let mut ext = php::pathinfo_extension(&filename);
    let mut name = php::basename(&filename);
    if !ext.is_empty() {
        ext = format!(".{ext}");
    }
    if name == ext {
        name.clear();
    }
    if let Some(cb) = callback {
        filename = cb(ctx, dir, &name, &ext);
    } else {
        let fname = php::pathinfo_filename(&filename);
        static SUBSIZE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-(?:\d+x\d+|scaled|rotated)$").unwrap());
        if !fname.is_empty() && fname != "0" && SUBSIZE.is_match(&fname) {
            number = "1".into();
            filename = filename.replace(&format!("{fname}{ext}"), &format!("{fname}-{number}{ext}"));
        }
        let (_, mime_type) = wp_check_filetype(ctx, &filename, None);
        let mime_type = mime_type.unwrap_or_default();
        let is_image = !mime_type.is_empty() && mime_type.starts_with("image/");
        let upload_dir = wp_get_upload_dir(ctx);
        let mut lc_filename: Option<String> = None;
        let lc_ext = ext.to_lowercase();
        let _dir = rf_core::util::trailingslashit(dir);
        if !ext.is_empty() && lc_ext != ext {
            lc_filename = Some(replace_suffix(&filename, &ext, &lc_ext));
        }
        let exists = |f: &str| std::path::Path::new(&format!("{_dir}{f}")).exists();
        while exists(&filename) || lc_filename.as_deref().is_some_and(exists) {
            let new_number = (rf_core::php::intval(&number) + 1).to_string();
            if let Some(lc) = &lc_filename {
                lc_filename = Some(php::str_replace2(lc, &[&format!("-{number}{lc_ext}"), &format!("{number}{lc_ext}")], &format!("-{new_number}{lc_ext}")));
            }
            if format!("{number}{ext}").is_empty() {
                filename = format!("{filename}-{new_number}");
            } else {
                filename = php::str_replace2(&filename, &[&format!("-{number}{ext}"), &format!("{number}{ext}")], &format!("-{new_number}{ext}"));
            }
            number = new_number;
        }
        if let Some(lc) = lc_filename {
            filename = lc;
        }
        let mut files: Vec<String> = Vec::new();
        let mut count = 10000usize;
        if !name.is_empty() && !ext.is_empty() && std::path::Path::new(dir).is_dir() && dir.contains(&upload_dir.basedir) {
            let pre = apply_filters(ctx, "pre_wp_unique_filename_file_list", Value::Null, &[json!(dir), json!(filename)]);
            files = match pre {
                Value::Null => scandir(dir).unwrap_or_default(),
                Value::Array(a) => a.iter().map(to_php_string).collect(),
                Value::Object(o) => o.values().map(to_php_string).collect(),
                _ => Vec::new(),
            };
            files.retain(|f| f != "." && f != "..");
            if !files.is_empty() {
                count = files.len();
                let mut i = 0;
                while i <= count && _wp_check_existing_file_names(&filename, &files) {
                    let new_number = (rf_core::php::intval(&number) + 1).to_string();
                    filename = php::str_replace2(&filename, &[&format!("-{number}{lc_ext}"), &format!("{number}{lc_ext}")], &format!("-{new_number}{lc_ext}"));
                    number = new_number;
                    i += 1;
                }
            }
        }
        if is_image {
            let output_formats = crate::editor::wp_get_image_editor_output_format(ctx, &format!("{_dir}{filename}"), &mime_type);
            let mut alt_types: Vec<String> = Vec::new();
            if let Some(alt_mime) = output_formats.get(&mime_type).filter(|m| !m.is_empty()) {
                alt_types = output_formats.iter().filter(|(_, v)| *v == &mime_type || *v == alt_mime).map(|(k, _)| k.clone()).collect();
                alt_types.push(alt_mime.clone());
            } else if !output_formats.is_empty() {
                alt_types = output_formats.iter().filter(|(_, v)| *v == &mime_type).map(|(k, _)| k.clone()).collect();
            }
            let mut seen = Vec::new();
            for t in alt_types {
                if t != mime_type && !seen.contains(&t) {
                    seen.push(t);
                }
            }
            for alt_type in seen {
                let Some(alt_ext) = wp_get_default_extension_for_mime_type(ctx, &alt_type) else { continue };
                let alt_ext = format!(".{alt_ext}");
                let alt_filename = replace_suffix(&filename, &lc_ext, &alt_ext);
                alt_filenames.insert(alt_ext, alt_filename);
            }
            if !alt_filenames.is_empty() {
                alt_filenames.insert(lc_ext.clone(), filename.clone());
                let mut i = 0;
                while i <= count && _wp_check_alternate_file_names(&alt_filenames.values().cloned().collect::<Vec<_>>(), &_dir, &files) {
                    let new_number = (rf_core::php::intval(&number) + 1).to_string();
                    for (aext, af) in alt_filenames.iter_mut() {
                        *af = php::str_replace2(af, &[&format!("-{number}{aext}"), &format!("{number}{aext}")], &format!("-{new_number}{aext}"));
                    }
                    filename = php::str_replace2(&filename, &[&format!("-{number}{lc_ext}"), &format!("{number}{lc_ext}")], &format!("-{new_number}{lc_ext}"));
                    number = new_number;
                    i += 1;
                }
            }
        }
    }
    let number_v = if number.is_empty() { json!("") } else { json!(rf_core::php::intval(&number)) };
    let v = apply_filters(
        ctx,
        "wp_unique_filename",
        json!(filename),
        &[json!(ext), json!(dir), Value::Null, json!(alt_filenames), number_v],
    );
    to_php_string(&v)
}

/// `preg_replace( '|' . preg_quote( $from ) . '$|', $to, $subject )`.
fn replace_suffix(subject: &str, from: &str, to: &str) -> String {
    if !from.is_empty() && subject.ends_with(from) {
        format!("{}{to}", &subject[..subject.len() - from.len()])
    } else if from.is_empty() {
        format!("{subject}{to}")
    } else {
        subject.to_string()
    }
}

/// `_wp_check_alternate_file_names( $filenames, $dir, $files )`.
pub fn _wp_check_alternate_file_names(filenames: &[String], dir: &str, files: &[String]) -> bool {
    filenames
        .iter()
        .any(|f| std::path::Path::new(&format!("{dir}{f}")).exists() || (!files.is_empty() && _wp_check_existing_file_names(f, files)))
}

/// `_wp_check_existing_file_names( $filename, $files )`.
pub fn _wp_check_existing_file_names(filename: &str, files: &[String]) -> bool {
    let fname = php::pathinfo_filename(filename);
    let mut ext = php::pathinfo_extension(filename);
    if fname.is_empty() || fname == "0" {
        return false;
    }
    if !ext.is_empty() {
        ext = format!(".{ext}");
    }
    let Ok(re) = regex::Regex::new(&format!(r"(?i)^{}-(?:\d+x\d+|scaled|rotated){}$", regex::escape(&fname), regex::escape(&ext))) else {
        return false;
    };
    files.iter().any(|f| re.is_match(f))
}

/// Result of `wp_check_filetype_and_ext()` (`None` = `false`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FiletypeAndExt {
    pub ext: Option<String>,
    pub type_: Option<String>,
    pub proper_filename: Option<String>,
}

impl FiletypeAndExt {
    /// The PHP array.
    pub fn to_value(&self) -> Value {
        let f = |o: &Option<String>| o.clone().map(Value::from).unwrap_or(Value::Bool(false));
        json!({"ext": f(&self.ext), "type": f(&self.type_), "proper_filename": f(&self.proper_filename)})
    }
    fn from_value(v: &Value) -> FiletypeAndExt {
        let g = |k: &str| v.get(k).filter(|x| truthy(x)).map(to_php_string);
        FiletypeAndExt { ext: g("ext"), type_: g("type"), proper_filename: g("proper_filename") }
    }
}

/// `wp_check_filetype_and_ext( $file, $filename, $mimes )`.
pub fn wp_check_filetype_and_ext(ctx: &Ctx, file: &str, filename: &str, mimes: Option<&IndexMap<String, String>>) -> FiletypeAndExt {
    let mut proper_filename: Option<String> = None;
    let (mut ext, mut ty) = wp_check_filetype(ctx, filename, mimes);
    let mimes_v = mimes.map(|m| json!(m)).unwrap_or(Value::Null);
    if !std::path::Path::new(file).exists() {
        let r = FiletypeAndExt { ext, type_: ty, proper_filename };
        return FiletypeAndExt::from_value(&apply_filters(ctx, "wp_check_filetype_and_ext", r.to_value(), &[json!(file), json!(filename), mimes_v, json!(false)]));
    }
    let mut real_mime: Option<String> = None;
    if ty.as_deref().is_some_and(|t| t.starts_with("image/")) {
        real_mime = wp_get_image_mime(file);
        let heic_exts = ["heif", "heics", "heifs"];
        if let Some(rm) = real_mime.clone()
            && (Some(rm.as_str()) != ty.as_deref() || ext.as_deref().is_some_and(|e| heic_exts.contains(&e)))
        {
            let mime_to_ext = apply_filters(
                ctx,
                "getimagesize_mimes_to_exts",
                json!({
                    "image/jpeg": "jpg", "image/png": "png", "image/gif": "gif", "image/bmp": "bmp", "image/tiff": "tif",
                    "image/webp": "webp", "image/avif": "avif", "image/heic": "heic", "image/heif": "heic",
                    "image/heic-sequence": "heic", "image/heif-sequence": "heic",
                }),
                &[],
            );
            match mime_to_ext.get(&rm).filter(|v| truthy(v)) {
                Some(new_ext) => {
                    let mut parts: Vec<&str> = filename.split('.').collect();
                    parts.pop();
                    let ne = to_php_string(new_ext);
                    parts.push(&ne);
                    let new_filename = parts.join(".");
                    if new_filename != filename {
                        proper_filename = Some(new_filename.clone());
                    }
                    (ext, ty) = wp_check_filetype(ctx, &new_filename, mimes);
                }
                None => real_mime = None,
            }
        }
    }
    if let Some(t) = ty.clone()
        && real_mime.is_none()
    {
        let mut rm = crate::finfo::finfo_file(file).unwrap_or_default();
        for g in [
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ] {
            if rm.matches(g).count() == 2 {
                rm = g.to_string();
            }
        }
        let major = |s: &str| s.split('/').next().unwrap_or("").to_string();
        let nonspecific = ["application/octet-stream", "application/encrypted", "application/CDFV2-encrypted", "application/zip"];
        let ok = if nonspecific.contains(&rm.as_str()) {
            ["application", "video", "audio"].contains(&major(&t).as_str())
        } else if rm.starts_with("video/") || rm.starts_with("audio/") {
            major(&rm) == major(&t)
        } else if rm == "text/plain" {
            ["text/plain", "text/csv", "application/csv", "text/richtext", "text/tsv", "text/vtt"].contains(&t.as_str())
        } else if rm == "application/csv" {
            ["text/csv", "text/plain", "application/csv"].contains(&t.as_str())
        } else if rm == "text/rtf" {
            ["text/rtf", "text/plain", "application/rtf"].contains(&t.as_str())
        } else {
            t == rm
        };
        if !ok {
            ty = None;
            ext = None;
        }
        real_mime = Some(rm);
    }
    if let Some(t) = &ty {
        let allowed = get_allowed_mime_types(ctx, None);
        if !allowed.values().any(|m| m == t) {
            ty = None;
            ext = None;
        }
    }
    let r = FiletypeAndExt { ext, type_: ty, proper_filename };
    let rm = real_mime.map(Value::from).unwrap_or(Value::Bool(false));
    FiletypeAndExt::from_value(&apply_filters(ctx, "wp_check_filetype_and_ext", r.to_value(), &[json!(file), json!(filename), mimes_v, rm]))
}

/// An entry of `$_FILES` (or a sideload `$file_array`).
#[derive(Debug, Clone, Default)]
pub struct FileUpload {
    pub name: String,
    /// The client supplied `type`.
    pub type_: String,
    pub tmp_name: String,
    /// `UPLOAD_ERR_*` code, or a string error set by a `*_prefilter`.
    pub error: Value,
    pub size: i64,
    /// Whether `tmp_name` is a genuine HTTP upload (`is_uploaded_file()`).
    pub is_uploaded: bool,
}

impl FileUpload {
    /// The PHP array.
    pub fn to_value(&self) -> Value {
        json!({"name": self.name, "type": self.type_, "tmp_name": self.tmp_name, "error": self.error, "size": self.size})
    }
    fn update_from(&mut self, v: &Value) {
        if let Some(s) = v.get("name") {
            self.name = to_php_string(s);
        }
        if let Some(s) = v.get("type") {
            self.type_ = to_php_string(s);
        }
        if let Some(s) = v.get("tmp_name") {
            self.tmp_name = to_php_string(s);
        }
        if let Some(s) = v.get("error") {
            self.error = s.clone();
        }
        if let Some(s) = v.get("size") {
            self.size = value_intval(s);
        }
    }

    /// Build the `$_FILES[ $field ]` entry from the request: the data is written to a temp
    /// file (like PHP's upload_tmp_dir). Files larger than `upload_max_filesize` get error 1.
    pub fn from_request(ctx: &Ctx, field: &str) -> Option<FileUpload> {
        let req = &ctx.req;
        let f = req.files.iter().find(|f| f.field == field)?;
        let limits = ctx.reg::<UploadLimits>().copied().unwrap_or_default();
        if f.data.len() as i64 > limits.upload_max_filesize {
            return Some(FileUpload { name: f.name.clone(), type_: String::new(), tmp_name: String::new(), error: json!(1), size: 0, is_uploaded: false });
        }
        if f.name.is_empty() && f.data.is_empty() {
            return Some(FileUpload { error: json!(4), ..Default::default() });
        }
        let tmp = std::env::temp_dir().join(format!("php{}", php::uniqid("")));
        std::fs::write(&tmp, &f.data).ok()?;
        Some(FileUpload {
            name: f.name.clone(),
            type_: f.content_type.clone(),
            tmp_name: tmp.to_string_lossy().into_owned(),
            error: json!(0),
            size: f.data.len() as i64,
            is_uploaded: true,
        })
    }
}

/// `$overrides` for `_wp_handle_upload()`.
#[derive(Clone)]
pub struct UploadOverrides {
    pub test_form: bool,
    pub test_size: bool,
    pub test_type: bool,
    pub mimes: Option<IndexMap<String, String>>,
    pub action: Option<String>,
    pub upload_error_strings: Option<Vec<String>>,
    pub unique_filename_callback: Option<UniqueFilenameCallback>,
}

impl Default for UploadOverrides {
    fn default() -> Self {
        UploadOverrides { test_form: true, test_size: true, test_type: true, mimes: None, action: None, upload_error_strings: None, unique_filename_callback: None }
    }
}

impl UploadOverrides {
    /// `array( 'test_form' => false )`.
    pub fn no_form_test() -> Self {
        UploadOverrides { test_form: false, ..Default::default() }
    }
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("test_form".into(), json!(self.test_form));
        m.insert("test_size".into(), json!(self.test_size));
        m.insert("test_type".into(), json!(self.test_type));
        if let Some(mm) = &self.mimes {
            m.insert("mimes".into(), json!(mm));
        }
        if let Some(a) = &self.action {
            m.insert("action".into(), json!(a));
        }
        Value::Object(m)
    }
    fn update_from(&mut self, v: &Value) {
        let b = |k: &str, d: bool| v.get(k).map(truthy).unwrap_or(d);
        self.test_form = b("test_form", self.test_form);
        self.test_size = b("test_size", self.test_size);
        self.test_type = b("test_type", self.test_type);
        if let Some(Value::Object(m)) = v.get("mimes") {
            self.mimes = Some(m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect());
        }
    }
}

/// `_wp_handle_upload( &$file, $overrides, $time, $action )` → the filtered PHP array:
/// `{file, url, type}` on success or `{error}`.
pub fn _wp_handle_upload(ctx: &Ctx, file: &mut FileUpload, overrides: &UploadOverrides, time: Option<&str>, action: &str) -> Value {
    let error = |m: String| json!({"error": m});
    let fv = apply_filters(ctx, &format!("{action}_prefilter"), file.to_value(), &[]);
    file.update_from(&fv);
    let mut overrides = overrides.clone();
    let ov = apply_filters(ctx, &format!("{action}_overrides"), overrides.to_value(), &[file.to_value()]);
    overrides.update_from(&ov);
    if let Value::String(s) = &file.error
        && !s.is_empty()
        && !rf_core::php::is_numeric(s)
    {
        return error(s.clone());
    }
    let upload_error_strings = overrides.upload_error_strings.clone().unwrap_or_else(|| {
        vec![
            String::new(),
            sprintf(&__(ctx, "The uploaded file exceeds the %1$s directive in %2$s.", "default"), &["upload_max_filesize", "php.ini"]),
            sprintf(&__(ctx, "The uploaded file exceeds the %s directive that was specified in the HTML form.", "default"), &["MAX_FILE_SIZE"]),
            __(ctx, "The uploaded file was only partially uploaded.", "default"),
            __(ctx, "No file was uploaded.", "default"),
            String::new(),
            __(ctx, "Missing a temporary folder.", "default"),
            __(ctx, "Failed to write file to disk.", "default"),
            __(ctx, "File upload stopped by extension.", "default"),
        ]
    });
    if overrides.test_form {
        let posted = ctx.req.post.get("action").map(to_php_string);
        if posted.as_deref() != Some(action) {
            return error(__(ctx, "Invalid form submission.", "default"));
        }
    }
    let code = value_intval(&file.error);
    if code > 0 {
        return error(upload_error_strings.get(code as usize).cloned().unwrap_or_default());
    }
    let exists = std::path::Path::new(&file.tmp_name).is_file();
    let test_uploaded = if action == "wp_handle_upload" { file.is_uploaded && exists } else { exists };
    if !test_uploaded {
        return error(__(ctx, "Specified file failed upload test.", "default"));
    }
    let size = if action == "wp_handle_upload" { file.size } else { std::fs::metadata(&file.tmp_name).map(|m| m.len() as i64).unwrap_or(0) };
    if overrides.test_size && size <= 0 {
        return error(sprintf(
            &__(ctx, "File is empty. Please upload something more substantial. This error could also be caused by uploads being disabled in your %1$s file or by %2$s being defined as smaller than %3$s in %1$s.", "default"),
            &["php.ini", "post_max_size", "upload_max_filesize"],
        ));
    }
    
    let ty: String = if overrides.test_type {
        let ft = wp_check_filetype_and_ext(ctx, &file.tmp_name, &file.name, overrides.mimes.as_ref());
        if let Some(p) = ft.proper_filename.clone().filter(|p| !p.is_empty()) {
            file.name = p;
        }
        let ext = ft.ext.unwrap_or_default();
        let t = ft.type_.unwrap_or_default();
        if (t.is_empty() || ext.is_empty()) && !rf_models::capabilities::current_user_can(ctx, "unfiltered_upload", &[]) {
            return error(__(ctx, "Sorry, you are not allowed to upload this file type.", "default"));
        }
        if t.is_empty() { file.type_.clone() } else { t }
    } else {
        String::new()
    };
    let uploads = wp_upload_dir(ctx, time, true);
    if let Some(e) = &uploads.error {
        return error(e.clone());
    }
    let filename = wp_unique_filename(ctx, &uploads.path, &file.name, overrides.unique_filename_callback.as_ref());
    let new_file = format!("{}/{filename}", uploads.path);
    let pre = apply_filters(ctx, "pre_move_uploaded_file", Value::Null, &[file.to_value(), json!(new_file), json!(ty)]);
    if pre.is_null() {
        let moved = if action == "wp_handle_upload" {
            std::fs::rename(&file.tmp_name, &new_file).is_ok()
                || (std::fs::copy(&file.tmp_name, &new_file).is_ok() && std::fs::remove_file(&file.tmp_name).is_ok())
        } else {
            let ok = std::fs::copy(&file.tmp_name, &new_file).is_ok();
            let _ = std::fs::remove_file(&file.tmp_name);
            ok
        };
        if !moved {
            return error(sprintf(&__(ctx, "The uploaded file could not be moved to %s.", "default"), &[&error_path(ctx, &uploads, false)]));
        }
    }
    chmod_like_parent(&new_file);
    let url = format!("{}/{filename}", uploads.url);
    apply_filters(
        ctx,
        "wp_handle_upload",
        json!({"file": new_file, "url": url, "type": ty}),
        &[json!(if action == "wp_handle_sideload" { "sideload" } else { "upload" })],
    )
}

fn error_path(ctx: &Ctx, uploads: &UploadDir, wp_base: bool) -> String {
    let abs = abspath(ctx);
    if uploads.basedir.starts_with(&abs) {
        format!("{}{}", uploads.basedir.replace(&abs, ""), uploads.subdir)
    } else if wp_base {
        format!("{}{}", php::wp_basename(&uploads.basedir, ""), uploads.subdir)
    } else {
        format!("{}{}", php::basename(&uploads.basedir), uploads.subdir)
    }
}

/// `wp_handle_upload( &$file, $overrides, $time )`.
pub fn wp_handle_upload(ctx: &Ctx, file: &mut FileUpload, overrides: &UploadOverrides, time: Option<&str>) -> Value {
    let action = overrides.action.clone().unwrap_or_else(|| "wp_handle_upload".into());
    _wp_handle_upload(ctx, file, overrides, time, &action)
}

/// `wp_handle_sideload( &$file, $overrides, $time )`.
pub fn wp_handle_sideload(ctx: &Ctx, file: &mut FileUpload, overrides: &UploadOverrides, time: Option<&str>) -> Value {
    let action = overrides.action.clone().unwrap_or_else(|| "wp_handle_sideload".into());
    _wp_handle_upload(ctx, file, overrides, time, &action)
}

/// `wp_upload_bits( $name, null, $bits, $time )` → the PHP array (`file`, `url`, `type`,
/// `error` on success; `error` (+ upload dir keys) on failure).
pub fn wp_upload_bits(ctx: &Ctx, name: &str, bits: &[u8], time: Option<&str>) -> Value {
    if name.is_empty() {
        return json!({"error": __(ctx, "Empty filename", "default")});
    }
    let (ext, ty) = wp_check_filetype(ctx, name, None);
    if ext.is_none() && !rf_models::capabilities::current_user_can(ctx, "unfiltered_upload", &[]) {
        return json!({"error": __(ctx, "Sorry, you are not allowed to upload this file type.", "default")});
    }
    let upload = wp_upload_dir(ctx, time, true);
    if upload.error.is_some() {
        return upload.to_value();
    }
    let ube = apply_filters(ctx, "wp_upload_bits", json!({"name": name, "bits": php::bytes_to_string(bits), "time": time}), &[]);
    if !ube.is_object() && !ube.is_array() {
        let mut v = upload.to_value();
        v["error"] = ube;
        return v;
    }
    let filename = wp_unique_filename(ctx, &upload.path, name, None);
    let new_file = format!("{}/{filename}", upload.path);
    if !wp_mkdir_p(&php::dirname(&new_file)) {
        let msg = sprintf(&__(ctx, "Unable to create directory %s. Is its parent directory writable by the server?", "default"), &[&error_path(ctx, &upload, true)]);
        return json!({"error": msg});
    }
    if std::fs::write(&new_file, bits).is_err() {
        return json!({"error": sprintf(&__(ctx, "Could not write file %s", "default"), &[&new_file])});
    }
    chmod_like_parent(&new_file);
    let url = format!("{}/{filename}", upload.url);
    apply_filters(
        ctx,
        "wp_handle_upload",
        json!({"file": new_file, "url": url, "type": ty.map(Value::from).unwrap_or(Value::Bool(false)), "error": false}),
        &[json!("sideload")],
    )
}

fn sanitize_text_field(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_text_field(ctx, s)
}

/// Title/content/excerpt/alt defaults derived from the uploaded file (shared by
/// `media_handle_upload()` and `media_handle_sideload()`).
fn audio_content(ctx: &Ctx, title: &mut String, meta: &Map<String, Value>) -> String {
    let g = |k: &str| meta.get(k).filter(|v| truthy(v)).map(to_php_string);
    let mut content = String::new();
    if let Some(t) = g("title") {
        *title = t;
    }
    if !title.is_empty() && title != "0" {
        match (g("album"), g("artist")) {
            (Some(al), Some(ar)) => content.push_str(&sprintf(&__(ctx, "\"%1$s\" from %2$s by %3$s.", "default"), &[title, &al, &ar])),
            (Some(al), None) => content.push_str(&sprintf(&__(ctx, "\"%1$s\" from %2$s.", "default"), &[title, &al])),
            (None, Some(ar)) => content.push_str(&sprintf(&__(ctx, "\"%1$s\" by %2$s.", "default"), &[title, &ar])),
            (None, None) => content.push_str(&sprintf(&__(ctx, "\"%s\".", "default"), &[title])),
        }
    } else if let Some(al) = g("album") {
        match g("artist") {
            Some(ar) => content.push_str(&sprintf(&__(ctx, "%1$s by %2$s.", "default"), &[&al, &ar])),
            None => content.push_str(&format!("{al}.")),
        }
    } else if let Some(ar) = g("artist") {
        content.push_str(&format!("{ar}."));
    }
    if let Some(y) = g("year") {
        content.push(' ');
        content.push_str(&sprintf(&__(ctx, "Released: %d.", "default"), &[&y]));
    }
    if let Some(tn) = g("track_number") {
        let parts: Vec<&str> = tn.split('/').collect();
        if rf_core::php::is_numeric(parts[0]) {
            let n0 = rf_l10n::number::number_format_i18n(ctx, rf_core::php::floatval(parts[0]), 0);
            if let Some(p1) = parts.get(1).filter(|p| rf_core::php::is_numeric(p)) {
                let n1 = rf_l10n::number::number_format_i18n(ctx, rf_core::php::floatval(p1), 0);
                content.push(' ');
                content.push_str(&sprintf(&__(ctx, "Track %1$s of %2$s.", "default"), &[&n0, &n1]));
            } else {
                content.push(' ');
                content.push_str(&sprintf(&__(ctx, "Track %s.", "default"), &[&n0]));
            }
        }
    }
    if let Some(gn) = g("genre") {
        content.push(' ');
        content.push_str(&sprintf(&__(ctx, "Genre: %s.", "default"), &[&gn]));
    }
    content
}

fn image_title_caption_alt(ctx: &Ctx, file: &str) -> (Option<String>, Option<String>, Option<String>) {
    let Some(meta) = crate::exif::wp_read_image_metadata(ctx, file) else { return (None, None, None) };
    let g = |k: &str| meta.get(k).map(to_php_string).unwrap_or_default();
    let title = g("title");
    let title = (!title.trim().is_empty()
        && !rf_core::php::is_numeric(&rf_formatting::sanitize::sanitize_title(ctx, &title, "", "save")))
    .then_some(title);
    let caption = Some(g("caption")).filter(|c| !c.trim().is_empty());
    let alt = Some(g("alt")).filter(|c| !c.trim().is_empty());
    (title, caption, alt)
}

fn post_date_time(ctx: &Ctx, post_id: u64, skip_pages: bool) -> RfResult<Option<String>> {
    if let Some(p) = rf_models::posts::get_post(ctx, post_id)? {
        if skip_pages && p.post_type == "page" {
            return Ok(None);
        }
        if rf_core::php::intval(p.post_date.get(..4).unwrap_or("0")) > 0 {
            return Ok(Some(p.post_date.clone()));
        }
    }
    Ok(None)
}

fn insert_attachment_and_meta(ctx: &Ctx, attachment: Value, file: &str, post_id: u64, alt: Option<String>, upload_header: bool) -> RfResult<Result<u64, WpError>> {
    let id = rf_models::attachments::wp_insert_attachment(ctx, &attachment, Some(file), post_id, true)?;
    if let Some(alt) = alt
        && let Ok(id) = &id
    {
        rf_models::meta::update_post_meta(ctx, *id, "_wp_attachment_image_alt", json!(sanitize_text_field(ctx, &alt)), &Value::Null)?;
    }
    if let Ok(id) = &id {
        if upload_header {
            ctx.header("X-WP-Upload-Attachment-ID", &id.to_string());
        }
        let meta = crate::admin_image::wp_generate_attachment_metadata(ctx, *id, file)?;
        rf_models::attachments::wp_update_attachment_metadata(ctx, *id, Value::Object(meta))?;
    }
    Ok(id)
}

/// `media_handle_upload( $file_id, $post_id, $post_data, $overrides )` — the uploaded
/// file is taken from `file` (the `$_FILES[ $file_id ]` entry).
pub fn media_handle_upload(ctx: &Ctx, file: &mut FileUpload, post_id: u64, post_data: &Map<String, Value>, overrides: &UploadOverrides) -> RfResult<Result<u64, WpError>> {
    let time = match post_date_time(ctx, post_id, true)? {
        Some(t) => t,
        None => rf_l10n::date::current_time(ctx, "mysql", false),
    };
    let orig_name = file.name.clone();
    let res = wp_handle_upload(ctx, file, overrides, Some(&time));
    if let Some(e) = res.get("error") {
        return Ok(Err(WpError::new("upload_error", to_php_string(e))));
    }
    let ext = php::pathinfo_extension(&orig_name);
    let name = php::wp_basename(&orig_name, &format!(".{ext}"));
    let url = res.get("url").map(to_php_string).unwrap_or_default();
    let ty = res.get("type").map(to_php_string).unwrap_or_default();
    let path = res.get("file").map(to_php_string).unwrap_or_default();
    let mut title = sanitize_text_field(ctx, &name);
    let mut content = String::new();
    let mut excerpt = String::new();
    let mut alt = None;
    if ty.starts_with("audio") {
        let meta = crate::admin_image::wp_read_audio_metadata(ctx, &path).unwrap_or_default();
        content = audio_content(ctx, &mut title, &meta);
    } else if ty.starts_with("image/") {
        let (t, c, a) = image_title_caption_alt(ctx, &path);
        if let Some(t) = t {
            title = t;
        }
        if let Some(c) = c {
            excerpt = c;
        }
        alt = a;
    }
    let mut attachment = json!({
        "post_mime_type": ty, "guid": url, "post_parent": post_id, "post_title": title,
        "post_content": content, "post_excerpt": excerpt,
    });
    for (k, v) in post_data {
        attachment[k.as_str()] = v.clone();
    }
    if let Some(o) = attachment.as_object_mut() {
        o.shift_remove("ID");
    }
    insert_attachment_and_meta(ctx, attachment, &path, post_id, alt, true)
}

/// `media_handle_sideload( $file_array, $post_id, $desc, $post_data )`.
pub fn media_handle_sideload(ctx: &Ctx, file: &mut FileUpload, post_id: u64, desc: Option<&str>, post_data: &Map<String, Value>) -> RfResult<Result<u64, WpError>> {
    let overrides = UploadOverrides::no_form_test();
    let pd = post_data.get("post_date").map(to_php_string).filter(|d| rf_core::php::intval(d.get(..4).unwrap_or("0")) > 0);
    let time = match pd {
        Some(t) => t,
        None => match post_date_time(ctx, post_id, false)? {
            Some(t) => t,
            None => rf_l10n::date::current_time(ctx, "mysql", false),
        },
    };
    let res = wp_handle_sideload(ctx, file, &overrides, Some(&time));
    if let Some(e) = res.get("error") {
        return Ok(Err(WpError::new("upload_error", to_php_string(e))));
    }
    let url = res.get("url").map(to_php_string).unwrap_or_default();
    let ty = res.get("type").map(to_php_string).unwrap_or_default();
    let path = res.get("file").map(to_php_string).unwrap_or_default();
    let base = php::wp_basename(&path, "");
    let mut title = match base.rfind('.') {
        Some(i) if i + 1 < base.len() => base[..i].to_string(),
        _ => base.clone(),
    };
    let mut content = String::new();
    let (t, c, alt) = image_title_caption_alt(ctx, &path);
    if let Some(t) = t {
        title = t;
    }
    if let Some(c) = c {
        content = c;
    }
    if let Some(d) = desc {
        title = d.to_string();
    }
    let mut attachment = json!({"post_mime_type": ty, "guid": url, "post_parent": post_id, "post_title": title, "post_content": content});
    for (k, v) in post_data {
        attachment[k.as_str()] = v.clone();
    }
    if let Some(o) = attachment.as_object_mut() {
        o.shift_remove("ID");
    }
    insert_attachment_and_meta(ctx, attachment, &path, post_id, alt, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hr_bytes() {
        assert_eq!(wp_convert_hr_to_bytes("2M"), 2097152);
        assert_eq!(wp_convert_hr_to_bytes("8m"), 8388608);
        assert_eq!(wp_convert_hr_to_bytes("1G"), 1073741824);
        assert_eq!(wp_convert_hr_to_bytes("512"), 512);
        assert!(!wp_is_stream("/var/x"));
        assert!(wp_is_stream("php://memory"));
        assert!(!wp_is_stream("s3://bucket"));
        assert!(_wp_check_existing_file_names("photo.jpg", &["photo-150x150.jpg".into()]));
        assert!(!_wp_check_existing_file_names("photo.jpg", &["photo2-150x150.jpg".into()]));
    }
}
