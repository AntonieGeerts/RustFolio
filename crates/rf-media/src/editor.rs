//! `WP_Image_Editor` (wp-includes/class-wp-image-editor.php) and an `image`-crate based
//! implementation of `WP_Image_Editor_GD` (class-wp-image-editor-gd.php), plus
//! `wp_get_image_editor()`, `wp_image_editor_supports()`, `_wp_image_editor_choose()`
//! and `wp_get_image_editor_output_format()` from media.php.
//!
//! The editor reproduces GD's geometry exactly (resize/crop dimensions come from
//! `image_resize_dimensions()`, `imagerotate()` bounding boxes, flips) and its file naming
//! and metadata (`get_output_format()`, `generate_filename()`, `-WxH` suffixes, `filesize`).
//! Pixels are resampled with the `image` crate, so encoded bytes (and therefore
//! `filesize`) differ from PHP's GD output. Encoders: JPEG (quality), PNG, GIF, WebP
//! (lossless only — the `image` crate has no lossy WebP encoder). AVIF and HEIC are not
//! supported (`supports_mime_type()` is false for them).
//!
//! Implementations are chosen through the `wp_image_editors` filter (default
//! `['WP_Image_Editor_Imagick', 'WP_Image_Editor_GD']`); only names present in
//! [`ImageEditorRegistry`] can be selected (by default `WP_Image_Editor_GD`).

use crate::bridges::with_state;
use crate::imagesize::{wp_get_image_mime, wp_get_webp_info, wp_getimagesize};
use crate::php;
use crate::sizes::{Crop, image_resize_dimensions};
use image::{DynamicImage, GenericImageView, ImageEncoder, Rgba, RgbaImage};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, WpError, json};
use rf_l10n::__;
use std::sync::Arc;

/// `IMG_WEBP_LOSSLESS`.
pub const IMG_WEBP_LOSSLESS: i64 = 101;

/// A registered editor implementation (`WP_Image_Editor` subclass): its static `test()`
/// and `supports_mime_type()` plus the method names it implements.
#[derive(Clone)]
pub struct EditorImpl {
    pub test: Arc<dyn Fn(&Map<String, Value>) -> bool + Send + Sync>,
    pub supports_mime_type: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    pub methods: Vec<String>,
}

/// Editor implementations by class name.
#[derive(Clone)]
pub struct ImageEditorRegistry {
    pub editors: IndexMap<String, EditorImpl>,
}

impl Default for ImageEditorRegistry {
    fn default() -> Self {
        let mut editors = IndexMap::new();
        editors.insert(
            "WP_Image_Editor_GD".to_string(),
            EditorImpl {
                test: Arc::new(|_| true),
                supports_mime_type: Arc::new(gd_supports_mime_type),
                methods: [
                    "__destruct", "test", "supports_mime_type", "load", "update_size", "resize", "_resize", "multi_resize",
                    "make_subsize", "crop", "rotate", "flip", "save", "_save", "set_quality", "stream", "make_image",
                    "__construct", "get_size", "get_quality", "get_default_quality", "get_output_format", "generate_filename",
                    "get_suffix", "maybe_exif_rotate", "get_mime_type", "get_extension",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            },
        );
        ImageEditorRegistry { editors }
    }
}

/// `WP_Image_Editor_GD::supports_mime_type()` for the `image` crate codecs.
pub fn gd_supports_mime_type(mime: &str) -> bool {
    matches!(mime, "image/jpeg" | "image/png" | "image/gif" | "image/webp")
}

/// The array returned by `WP_Image_Editor::save()` / `make_subsize()`.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedImage {
    pub path: String,
    pub file: String,
    pub width: i64,
    pub height: i64,
    pub mime_type: String,
    pub filesize: i64,
}

impl SavedImage {
    /// The PHP array (`path`, `file`, `width`, `height`, `mime-type`, `filesize`).
    pub fn to_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("path".into(), json!(self.path));
        m.insert("file".into(), json!(self.file));
        m.insert("width".into(), json!(self.width));
        m.insert("height".into(), json!(self.height));
        m.insert("mime-type".into(), json!(self.mime_type));
        m.insert("filesize".into(), json!(self.filesize));
        m
    }
    /// The size meta array (without `path`), as stored in `sizes`.
    pub fn to_size_meta(&self) -> Map<String, Value> {
        let mut m = self.to_map();
        m.shift_remove("path");
        m
    }
}

/// `WP_Image_Editor` / `WP_Image_Editor_GD` instance.
#[derive(Clone)]
pub struct ImageEditor {
    /// The implementation class name.
    pub implementation: String,
    pub file: String,
    pub size: Option<(i64, i64)>,
    pub mime_type: String,
    pub output_mime_type: Option<String>,
    pub default_mime_type: String,
    /// `false` = 0.
    pub quality: i64,
    pub default_quality: i64,
    image: Option<RgbaImage>,
}

fn err(code: &str, msg: String) -> WpError {
    WpError::new(code, msg)
}

fn err_data(code: &str, msg: String, data: &str) -> WpError {
    WpError::with_data(code, msg, json!(data))
}

impl ImageEditor {
    /// `new WP_Image_Editor_GD( $file )`.
    pub fn new(file: &str) -> ImageEditor {
        ImageEditor {
            implementation: "WP_Image_Editor_GD".into(),
            file: file.to_string(),
            size: None,
            mime_type: String::new(),
            output_mime_type: None,
            default_mime_type: "image/jpeg".into(),
            quality: 0,
            default_quality: 82,
            image: None,
        }
    }

    /// The decoded image (RGBA, like a GD truecolor image with alpha saving enabled).
    pub fn image(&self) -> Option<&RgbaImage> {
        self.image.as_ref()
    }

    /// Replace the in-memory image (e.g. `image_editor_save_pre` style manipulations).
    pub fn set_image(&mut self, img: RgbaImage) {
        self.size = Some((i64::from(img.width()), i64::from(img.height())));
        self.image = Some(img);
    }

    /// `load()`.
    pub fn load(&mut self, ctx: &Ctx) -> Result<(), WpError> {
        if self.image.is_some() {
            return Ok(());
        }
        let is_url = self.file.starts_with("http://") || self.file.starts_with("https://");
        if !std::path::Path::new(&self.file).is_file() && !is_url {
            return Err(err_data("error_loading_image", __(ctx, "File does not exist?", "default"), &self.file));
        }
        let contents = if is_url { fetch_url(&self.file) } else { std::fs::read(&self.file).ok() };
        let Some(contents) = contents.filter(|c| !c.is_empty()) else {
            return Err(err_data("error_loading_image", __(ctx, "File does not exist?", "default"), &self.file));
        };
        let decoded = if !is_url && wp_get_image_mime(&self.file).as_deref() == Some("image/webp") {
            image::load_from_memory_with_format(&contents, image::ImageFormat::WebP).ok()
        } else {
            decode_like_gd(&contents)
        };
        let Some(img) = decoded else {
            return Err(err_data("invalid_image", __(ctx, "File is not an image.", "default"), &self.file));
        };
        let size = if is_url {
            crate::imagesize::getimagesize_bytes(&contents, None)
        } else {
            wp_getimagesize(ctx, &self.file, None)
        };
        let Some(size) = size else {
            return Err(err_data("invalid_image", __(ctx, "Could not read image size.", "default"), &self.file));
        };
        self.image = Some(img.to_rgba8());
        self.update_size(Some(size.width), Some(size.height));
        self.mime_type = size.mime.clone();
        self.set_quality(ctx, None, None)
    }

    /// `update_size( $width, $height )` (GD: falls back to the image's dimensions).
    fn update_size(&mut self, width: Option<i64>, height: Option<i64>) {
        let (iw, ih) = self.image.as_ref().map(|i| (i64::from(i.width()), i64::from(i.height()))).unwrap_or((0, 0));
        let w = width.filter(|w| *w != 0).unwrap_or(iw);
        let h = height.filter(|h| *h != 0).unwrap_or(ih);
        self.size = Some((w, h));
    }

    /// `get_size()` → `(width, height)`.
    pub fn get_size(&self) -> Option<(i64, i64)> {
        self.size
    }

    /// `get_size()` as the PHP array.
    pub fn get_size_value(&self) -> Value {
        match self.size {
            Some((w, h)) => json!({"width": w, "height": h}),
            None => Value::Null,
        }
    }

    /// `get_quality()`.
    pub fn get_quality(&mut self, ctx: &Ctx) -> i64 {
        if self.quality == 0 {
            let _ = self.set_quality(ctx, None, None);
        }
        self.quality
    }

    /// `get_default_quality( $mime_type )`.
    pub fn get_default_quality(&self, mime_type: &str) -> i64 {
        match mime_type {
            "image/webp" => 86,
            _ => self.default_quality,
        }
    }

    fn base_set_quality(&mut self, ctx: &Ctx, quality: Option<i64>, dims: Option<Value>) -> Result<(), WpError> {
        let mime = self.output_mime_type.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| self.mime_type.clone());
        let default = self.get_default_quality(&mime);
        let mut q = match quality {
            Some(q) => q,
            None => {
                let dims = dims.filter(truthy).unwrap_or_else(|| self.get_size_value());
                let mut v = apply_filters(ctx, "wp_editor_set_quality", json!(default), &[json!(mime), dims]);
                if mime == "image/jpeg" {
                    v = apply_filters(ctx, "jpeg_quality", v, &[json!("image_resize")]);
                }
                let mut q = value_intval(&v);
                if !(0..=100).contains(&q) {
                    q = default;
                }
                q
            }
        };
        if q == 0 {
            q = 1;
        }
        if (1..=100).contains(&q) || q == IMG_WEBP_LOSSLESS && quality == Some(IMG_WEBP_LOSSLESS) {
            self.quality = q;
            Ok(())
        } else {
            Err(err("invalid_image_quality", __(ctx, "Attempted to set image quality outside of the range [1,100].", "default")))
        }
    }

    /// `set_quality( $quality, $dims )` (GD: lossless WebP sources keep `IMG_WEBP_LOSSLESS`).
    pub fn set_quality(&mut self, ctx: &Ctx, quality: Option<i64>, dims: Option<Value>) -> Result<(), WpError> {
        self.base_set_quality(ctx, quality, dims)?;
        let mut q = self.quality;
        if self.mime_type == "image/webp" && wp_get_webp_info(&self.file).kind.as_deref() == Some("lossless") {
            q = IMG_WEBP_LOSSLESS;
        }
        self.quality = q;
        Ok(())
    }

    /// `get_output_format( $filename, $mime_type )` → `(filename, extension, mime_type)`.
    pub fn get_output_format(&mut self, ctx: &Ctx, filename: Option<&str>, mime_type: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
        let mut new_ext: Option<String> = None;
        let mut mime_type: Option<String> = mime_type.filter(|m| !m.is_empty()).map(str::to_string);
        if let Some(m) = &mime_type {
            new_ext = get_extension(ctx, m);
        }
        let (file_ext, file_mime) = match filename.filter(|f| !f.is_empty()) {
            Some(f) => {
                let ext = php::strtolower(&php::pathinfo_extension(f));
                let m = get_mime_type(ctx, &ext);
                (ext, m)
            }
            None => (php::strtolower(&php::pathinfo_extension(&self.file)), Some(self.mime_type.clone()).filter(|m| !m.is_empty())),
        };
        if mime_type.is_none() || file_mime == mime_type {
            mime_type = file_mime.clone();
            new_ext = Some(file_ext.clone()).filter(|e| !e.is_empty());
        }
        let output_format = wp_get_image_editor_output_format(ctx, filename.unwrap_or(""), mime_type.as_deref().unwrap_or(""));
        if let Some(m) = &mime_type
            && let Some(out) = output_format.get(m)
            && self.supports_mime_type(ctx, out)
        {
            mime_type = Some(out.clone());
            new_ext = get_extension(ctx, out);
        }
        if !mime_type.as_deref().is_some_and(|m| self.supports_mime_type(ctx, m)) {
            let m = apply_filters_str(ctx, "image_editor_default_mime_type", self.default_mime_type.clone(), &[]);
            new_ext = get_extension(ctx, &m);
            mime_type = Some(m);
        }
        let mut filename = filename.filter(|f| !f.is_empty()).map(str::to_string);
        if let (Some(f), Some(ext)) = (&filename, &new_ext) {
            let dir = php::pathinfo_dirname(f);
            let old_ext = php::pathinfo_extension(f);
            filename = Some(format!("{}{}.{ext}", rf_core::util::trailingslashit(&dir), php::wp_basename(f, &format!(".{old_ext}"))));
        }
        if let Some(m) = mime_type.as_deref().filter(|m| *m != self.mime_type) {
            if Some(m) != self.output_mime_type.as_deref() {
                self.output_mime_type = Some(m.to_string());
            }
            let _ = self.set_quality(ctx, None, None);
        } else if self.output_mime_type.as_deref().is_some_and(|m| !m.is_empty()) {
            self.output_mime_type = None;
            let _ = self.set_quality(ctx, None, None);
        }
        (filename, new_ext, mime_type)
    }

    /// `supports_mime_type()` of this editor's implementation.
    pub fn supports_mime_type(&self, ctx: &Ctx, mime: &str) -> bool {
        match ctx.reg::<ImageEditorRegistry>().and_then(|r| r.editors.get(&self.implementation)) {
            Some(i) => (i.supports_mime_type)(mime),
            None => gd_supports_mime_type(mime),
        }
    }

    /// `generate_filename( $suffix, $dest_path, $extension )`. `suffix`: `None` = null
    /// (use `get_suffix()`), `Some("")` = no suffix.
    pub fn generate_filename(&self, suffix: Option<&str>, dest_path: Option<&str>, extension: Option<&str>) -> String {
        let suffix = match suffix {
            Some(s) if !s.is_empty() => format!("-{s}"),
            Some(_) => String::new(),
            None => format!("-{}", self.get_suffix().unwrap_or_default()),
        };
        let mut dir = php::pathinfo_dirname(&self.file);
        let ext = php::pathinfo_extension(&self.file);
        let name = php::wp_basename(&self.file, &format!(".{ext}"));
        let new_ext = php::strtolower(extension.filter(|e| !e.is_empty()).unwrap_or(&ext));
        if let Some(dp) = dest_path {
            if !crate::upload::wp_is_stream(dp) {
                if let Ok(real) = std::fs::canonicalize(dp) {
                    dir = real.to_string_lossy().into_owned();
                }
            } else {
                dir = dp.to_string();
            }
        }
        format!("{}{name}{suffix}.{new_ext}", rf_core::util::trailingslashit(&dir))
    }

    /// `get_suffix()` — `WxH`, `None` for `false`.
    pub fn get_suffix(&self) -> Option<String> {
        self.size.map(|(w, h)| format!("{w}x{h}"))
    }

    /// `resize( $max_w, $max_h, $crop )`.
    pub fn resize(&mut self, ctx: &Ctx, max_w: i64, max_h: i64, crop: &Crop) -> Result<(), WpError> {
        if self.size == Some((max_w, max_h)) {
            return Ok(());
        }
        let resized = self._resize(ctx, max_w, max_h, crop)?;
        self.image = Some(resized);
        Ok(())
    }

    fn _resize(&mut self, ctx: &Ctx, max_w: i64, max_h: i64, crop: &Crop) -> Result<RgbaImage, WpError> {
        let (w, h) = self.size.unwrap_or((0, 0));
        let Some([dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h]) = image_resize_dimensions(ctx, w, h, max_w, max_h, crop) else {
            return Err(err_data("error_getting_dimensions", __(ctx, "Could not calculate resized image dimensions", "default"), &self.file));
        };
        let _ = self.set_quality(ctx, None, Some(json!({"width": dst_w, "height": dst_h})));
        let Some(src) = self.image.as_ref() else {
            return Err(err_data("image_resize_error", __(ctx, "Image resize failed.", "default"), &self.file));
        };
        let out = copy_resampled(src, dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h);
        self.update_size(Some(dst_w), Some(dst_h));
        Ok(out)
    }

    /// `multi_resize( $sizes )` — size name → size meta for the sizes that could be made.
    pub fn multi_resize(&mut self, ctx: &Ctx, sizes: &Map<String, Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for (name, data) in sizes {
            if let Ok(meta) = self.make_subsize(ctx, data) {
                out.insert(name.clone(), Value::Object(meta.to_size_meta()));
            }
        }
        out
    }

    /// `make_subsize( $size_data )` (the returned data has no `path`; see
    /// [`SavedImage::to_size_meta`]).
    pub fn make_subsize(&mut self, ctx: &Ctx, size_data: &Value) -> Result<SavedImage, WpError> {
        let w = size_data.get("width").filter(|v| !v.is_null());
        let h = size_data.get("height").filter(|v| !v.is_null());
        if w.is_none() && h.is_none() {
            return Err(err("image_subsize_create_error", __(ctx, "Cannot resize the image. Both width and height are not set.", "default")));
        }
        let orig = self.size;
        let crop = Crop::from_value(size_data.get("crop").unwrap_or(&Value::Bool(false)));
        let resized = self._resize(ctx, w.map(value_intval).unwrap_or(0), h.map(value_intval).unwrap_or(0), &crop);
        let saved = match resized {
            Err(e) => Err(e),
            Ok(img) => self._save(ctx, &img, None, None),
        };
        self.size = orig;
        saved
    }

    /// `crop( $src_x, $src_y, $src_w, $src_h, $dst_w, $dst_h, $src_abs )`.
    #[allow(clippy::too_many_arguments)]
    pub fn crop(
        &mut self,
        ctx: &Ctx,
        src_x: f64,
        src_y: f64,
        src_w: f64,
        src_h: f64,
        dst_w: Option<f64>,
        dst_h: Option<f64>,
        src_abs: bool,
    ) -> Result<(), WpError> {
        let dst_w = dst_w.filter(|v| *v != 0.0).unwrap_or(src_w);
        let dst_h = dst_h.filter(|v| *v != 0.0).unwrap_or(src_h);
        for v in [src_w, src_h, dst_w, dst_h] {
            if (v as i64) <= 0 {
                return Err(err_data("image_crop_error", __(ctx, "Image crop failed.", "default"), &self.file));
            }
        }
        let (mut sw, mut sh) = (src_w, src_h);
        if src_abs {
            sw -= src_x;
            sh -= src_y;
        }
        let Some(src) = self.image.as_ref() else {
            return Err(err_data("image_crop_error", __(ctx, "Image crop failed.", "default"), &self.file));
        };
        let out = copy_resampled(src, 0, 0, src_x as i64, src_y as i64, dst_w as i64, dst_h as i64, sw as i64, sh as i64);
        self.image = Some(out);
        self.update_size(None, None);
        Ok(())
    }

    /// `rotate( $angle )` — counter-clockwise degrees, transparent white background.
    pub fn rotate(&mut self, ctx: &Ctx, angle: f64) -> Result<(), WpError> {
        let Some(src) = self.image.as_ref() else {
            return Err(err_data("image_rotate_error", __(ctx, "Image rotate failed.", "default"), &self.file));
        };
        self.image = Some(gd_rotate(src, angle));
        self.update_size(None, None);
        Ok(())
    }

    /// `flip( $horz, $vert )` — `$horz` flips top/bottom, `$vert` left/right (GD's
    /// `imagecopyresampled()` negative-size semantics).
    pub fn flip(&mut self, ctx: &Ctx, horz: bool, vert: bool) -> Result<(), WpError> {
        let Some(img) = self.image.as_mut() else {
            return Err(err_data("image_flip_error", __(ctx, "Image flip failed.", "default"), &self.file));
        };
        if horz {
            image::imageops::flip_vertical_in_place(img);
        }
        if vert {
            image::imageops::flip_horizontal_in_place(img);
        }
        Ok(())
    }

    /// `maybe_exif_rotate()` → `Ok(true)` when rotated, `Ok(false)` when not needed.
    pub fn maybe_exif_rotate(&mut self, ctx: &Ctx) -> Result<bool, WpError> {
        let mut orientation: Value = Value::Null;
        if self.mime_type == "image/jpeg"
            && let Some(o) = crate::exif::exif_orientation(&self.file)
        {
            orientation = json!(o);
        }
        let orientation = apply_filters(ctx, "wp_image_maybe_exif_rotate", orientation, &[json!(self.file)]);
        let o = value_intval(&orientation);
        if !truthy(&orientation) || o == 1 {
            return Ok(false);
        }
        match o {
            2 => self.flip(ctx, false, true)?,
            3 => self.flip(ctx, true, true)?,
            4 => self.flip(ctx, true, false)?,
            5 => {
                self.rotate(ctx, 90.0)?;
                self.flip(ctx, true, false)?;
            }
            6 => self.rotate(ctx, 270.0)?,
            7 => {
                self.rotate(ctx, 90.0)?;
                self.flip(ctx, false, true)?;
            }
            8 => self.rotate(ctx, 90.0)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `save( $destfilename, $mime_type )`.
    pub fn save(&mut self, ctx: &Ctx, destfilename: Option<&str>, mime_type: Option<&str>) -> Result<SavedImage, WpError> {
        let Some(img) = self.image.clone() else {
            return Err(err("image_save_error", __(ctx, "Image Editor Save Failed", "default")));
        };
        let saved = self._save(ctx, &img, destfilename, mime_type)?;
        self.file = saved.path.clone();
        self.mime_type = saved.mime_type.clone();
        Ok(saved)
    }

    fn _save(&mut self, ctx: &Ctx, img: &RgbaImage, filename: Option<&str>, mime_type: Option<&str>) -> Result<SavedImage, WpError> {
        let (filename, extension, mime_type) = self.get_output_format(ctx, filename, mime_type);
        let filename = match filename {
            Some(f) => f,
            None => self.generate_filename(None, None, extension.as_deref()),
        };
        let mime_type = mime_type.unwrap_or_default();
        let _progressive = truthy(&apply_filters(ctx, "image_save_progressive", json!(false), &[json!(mime_type)]));
        let quality = self.get_quality(ctx);
        let fail = || err("image_save_error", __(ctx, "Image Editor Save Failed", "default"));
        if !matches!(mime_type.as_str(), "image/gif" | "image/png" | "image/jpeg" | "image/webp") {
            return Err(fail());
        }
        let bytes = encode(img, &mime_type, quality).ok_or_else(fail)?;
        if !crate::upload::wp_is_stream(&filename) {
            crate::upload::wp_mkdir_p(&php::dirname(&filename));
        }
        std::fs::write(&filename, &bytes).map_err(|_| fail())?;
        crate::upload::chmod_like_parent(&filename);
        let file = apply_filters_str(ctx, "image_make_intermediate_size", filename.clone(), &[]);
        let (w, h) = self.size.unwrap_or((0, 0));
        Ok(SavedImage {
            path: filename.clone(),
            file: php::wp_basename(&file, ""),
            width: w,
            height: h,
            mime_type,
            filesize: crate::upload::wp_filesize(ctx, &filename),
        })
    }

    /// `stream( $mime_type )` → `(Content-Type, bytes)`.
    pub fn stream(&mut self, ctx: &Ctx, mime_type: Option<&str>) -> Option<(String, Vec<u8>)> {
        let (_, _, mime) = self.get_output_format(ctx, None, mime_type);
        let img = self.image.clone()?;
        let quality = self.get_quality(ctx);
        let mime = match mime.as_deref() {
            Some(m @ ("image/png" | "image/gif" | "image/webp")) => m.to_string(),
            _ => "image/jpeg".to_string(),
        };
        let bytes = encode(&img, &mime, quality)?;
        Some((mime, bytes))
    }
}

/// `WP_Image_Editor::get_mime_type( $extension )`.
pub fn get_mime_type(ctx: &Ctx, extension: &str) -> Option<String> {
    if extension.is_empty() {
        return None;
    }
    let re = regex::RegexBuilder::new(&regex::escape(extension)).case_insensitive(true).build().ok()?;
    let mimes = crate::mime::wp_get_mime_types(ctx);
    mimes.iter().find(|(exts, _)| re.is_match(exts)).map(|(_, m)| m.clone())
}

/// `WP_Image_Editor::get_extension( $mime_type )`.
pub fn get_extension(ctx: &Ctx, mime_type: &str) -> Option<String> {
    if mime_type.is_empty() {
        return None;
    }
    crate::mime::wp_get_default_extension_for_mime_type(ctx, mime_type)
}

fn fetch_url(url: &str) -> Option<Vec<u8>> {
    let resp = ureq::get(url).call().ok()?;
    let mut body = resp.into_body();
    body.read_to_vec().ok()
}

/// `imagecreatefromstring()`: the formats GD reads.
fn decode_like_gd(data: &[u8]) -> Option<DynamicImage> {
    let fmt = image::guess_format(data).ok()?;
    match fmt {
        image::ImageFormat::Jpeg
        | image::ImageFormat::Png
        | image::ImageFormat::Gif
        | image::ImageFormat::WebP
        | image::ImageFormat::Bmp => image::load_from_memory_with_format(data, fmt).ok(),
        _ => None,
    }
}

/// `imagecopyresampled( $dst, $src, dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h )`
/// into a new transparent `dst_w`×`dst_h` canvas.
#[allow(clippy::too_many_arguments)]
fn copy_resampled(src: &RgbaImage, dst_x: i64, dst_y: i64, src_x: i64, src_y: i64, dst_w: i64, dst_h: i64, src_w: i64, src_h: i64) -> RgbaImage {
    let dw = dst_w.max(1) as u32;
    let dh = dst_h.max(1) as u32;
    let mut dst = RgbaImage::from_pixel(dw, dh, Rgba([0, 0, 0, 0]));
    let (iw, ih) = (i64::from(src.width()), i64::from(src.height()));
    let sx = src_x.clamp(0, iw.saturating_sub(1).max(0));
    let sy = src_y.clamp(0, ih.saturating_sub(1).max(0));
    let sw = src_w.min(iw - sx).max(1);
    let sh = src_h.min(ih - sy).max(1);
    let region = src.view(sx as u32, sy as u32, sw as u32, sh as u32).to_image();
    let resized = if (sw, sh) == (dst_w, dst_h) {
        region
    } else {
        image::imageops::resize(&region, dw, dh, image::imageops::FilterType::Triangle)
    };
    image::imageops::overlay(&mut dst, &resized, dst_x, dst_y);
    dst
}

/// GD's `imagerotate()` (counter-clockwise, transparent white fill, bilinear), with GD's
/// special cases for 90/180/270 and its bounding box rounding.
pub fn gd_rotate(src: &RgbaImage, angle: f64) -> RgbaImage {
    let rounded = ((angle * 100.0).floor() as i64) % 36000;
    match rounded {
        0 => return src.clone(),
        9000 => return image::imageops::rotate270(src),
        18000 => return image::imageops::rotate180(src),
        27000 => return image::imageops::rotate90(src),
        _ => {}
    }
    let rad = angle.to_radians();
    let (sin, cos) = rad.sin_cos();
    let (w, h) = (f64::from(src.width()), f64::from(src.height()));
    // Transform corners with the CCW rotation used by gdAffineRotate (y axis down).
    let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let tx: Vec<(f64, f64)> = corners.iter().map(|&(x, y)| (x * cos + y * sin, -x * sin + y * cos)).collect();
    let min_x = tx.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let max_x = tx.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = tx.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_y = tx.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let nw = ((max_x - min_x) - 1e-9).ceil().max(1.0) as u32;
    let nh = ((max_y - min_y) - 1e-9).ceil().max(1.0) as u32;
    let bg = Rgba([255, 255, 255, 0]);
    let mut out = RgbaImage::from_pixel(nw, nh, bg);
    for oy in 0..nh {
        for ox in 0..nw {
            // Inverse transform of the destination pixel centre.
            let dx = f64::from(ox) + 0.5 + min_x;
            let dy = f64::from(oy) + 0.5 + min_y;
            let sx = dx * cos - dy * sin;
            let sy = dx * sin + dy * cos;
            if let Some(p) = bilinear(src, sx - 0.5, sy - 0.5) {
                out.put_pixel(ox, oy, p);
            }
        }
    }
    out
}

fn bilinear(src: &RgbaImage, x: f64, y: f64) -> Option<Rgba<u8>> {
    let (w, h) = (src.width() as i64, src.height() as i64);
    if x < -0.5 || y < -0.5 || x > w as f64 - 0.5 || y > h as f64 - 0.5 {
        return None;
    }
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let px = |xx: i64, yy: i64| -> [f64; 4] {
        let p = src.get_pixel(xx.clamp(0, w - 1) as u32, yy.clamp(0, h - 1) as u32);
        [f64::from(p[0]), f64::from(p[1]), f64::from(p[2]), f64::from(p[3])]
    };
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    let mut o = [0u8; 4];
    for i in 0..4 {
        let top = a[i] * (1.0 - fx) + b[i] * fx;
        let bot = c[i] * (1.0 - fx) + d[i] * fx;
        o[i] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
    }
    Some(Rgba(o))
}

/// Encode like `imagejpeg()` / `imagepng()` / `imagegif()` / `imagewebp()`.
pub fn encode(img: &RgbaImage, mime: &str, quality: i64) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let (w, h) = (img.width(), img.height());
    match mime {
        "image/jpeg" => {
            let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            let q = quality.clamp(1, 100) as u8;
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q)
                .write_image(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8)
                .ok()?;
        }
        "image/png" => {
            let opaque = img.pixels().all(|p| p[3] == 255);
            if opaque {
                let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
                image::codecs::png::PngEncoder::new(&mut out).write_image(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8).ok()?;
            } else {
                image::codecs::png::PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).ok()?;
            }
        }
        "image/gif" => {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            let frame = image::Frame::new(img.clone());
            enc.encode_frame(frame).ok()?;
            drop(enc);
        }
        "image/webp" => {
            image::codecs::webp::WebPEncoder::new_lossless(&mut out)
                .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8)
                .ok()?;
        }
        _ => return None,
    }
    Some(out)
}

/// `wp_get_image_editor_output_format( $filename, $mime_type )` — input mime → output mime.
pub fn wp_get_image_editor_output_format(ctx: &Ctx, filename: &str, mime_type: &str) -> IndexMap<String, String> {
    let default = json!({
        "image/heic": "image/jpeg",
        "image/heif": "image/jpeg",
        "image/heic-sequence": "image/jpeg",
        "image/heif-sequence": "image/jpeg",
    });
    let v = apply_filters(ctx, "image_editor_output_format", default, &[json!(filename), json!(mime_type)]);
    v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default()
}

/// `_wp_image_editor_choose( $args )` → the implementation class name, `None` for `false`.
pub fn _wp_image_editor_choose(ctx: &Ctx, args: &Map<String, Value>) -> Option<String> {
    let implementations = apply_filters(ctx, "wp_image_editors", json!(["WP_Image_Editor_Imagick", "WP_Image_Editor_GD"]), &[]);
    let impls: Vec<String> = implementations.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
    let key = rf_core::util::md5_hex(rf_core::php::serialize(&json!([Value::Object(args.clone()), impls])).as_bytes());
    if let Some(c) = with_state(ctx, |s| s.editor_choice.get(&key).cloned()) {
        return c;
    }
    let reg = ctx.reg::<ImageEditorRegistry>().cloned().unwrap_or_default();
    let mut editor: Option<String> = None;
    let mime = args.get("mime_type").map(to_php_string);
    let out_mime = args.get("output_mime_type").map(to_php_string);
    for name in &impls {
        let Some(imp) = reg.editors.get(name) else { continue };
        if !(imp.test)(args) {
            continue;
        }
        if let Some(m) = &mime
            && !(imp.supports_mime_type)(m)
        {
            continue;
        }
        if let Some(Value::Array(methods)) = args.get("methods")
            && methods.iter().any(|m| !imp.methods.iter().any(|x| x.eq_ignore_ascii_case(&to_php_string(m))))
        {
            continue;
        }
        if let (Some(m), Some(o)) = (&mime, &out_mime)
            && m != o
            && !(imp.supports_mime_type)(o)
        {
            editor = Some(name.clone());
            continue;
        }
        editor = Some(name.clone());
        break;
    }
    with_state(ctx, |s| s.editor_choice.insert(key, editor.clone()));
    editor
}

/// `wp_image_editor_supports( $args )`.
pub fn wp_image_editor_supports(ctx: &Ctx, args: &Map<String, Value>) -> bool {
    _wp_image_editor_choose(ctx, args).is_some()
}

/// `wp_get_image_editor( $path, $args )` — a loaded editor or the `WP_Error`.
pub fn wp_get_image_editor(ctx: &Ctx, path: &str, args: &Map<String, Value>) -> Result<ImageEditor, WpError> {
    let mut args = args.clone();
    args.insert("path".into(), json!(path));
    if !args.contains_key("mime_type") {
        let (_, ty) = crate::mime::wp_check_filetype(ctx, path, None);
        if let Some(t) = ty {
            args.insert("mime_type".into(), json!(t));
        }
    }
    if let Some(m) = args.get("mime_type").map(to_php_string) {
        let of = wp_get_image_editor_output_format(ctx, path, &m);
        if let Some(o) = of.get(&m) {
            args.insert("output_mime_type".into(), json!(o));
        }
    }
    match _wp_image_editor_choose(ctx, &args) {
        Some(implementation) => {
            let mut e = ImageEditor::new(path);
            e.implementation = implementation;
            e.load(ctx)?;
            Ok(e)
        }
        None => Err(WpError::new("image_no_editor", __(ctx, "No editor could be selected.", "default"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_bbox_matches_gd() {
        let img = RgbaImage::new(100, 50);
        for (a, w, h) in [(30.0, 112, 94), (45.0, 107, 107), (90.0, 50, 100), (10.0, 108, 67), (1.5, 102, 53), (135.0, 107, 107), (200.0, 112, 82)] {
            let r = gd_rotate(&img, a);
            assert_eq!((r.width(), r.height()), (w, h), "angle {a}");
        }
        let img = RgbaImage::new(1200, 801);
        for (a, w, h) in [(45.0, 1415, 1415), (30.0, 1440, 1294), (7.0, 1289, 942)] {
            let r = gd_rotate(&img, a);
            assert_eq!((r.width(), r.height()), (w, h), "angle {a}");
        }
    }
}
