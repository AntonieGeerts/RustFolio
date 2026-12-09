//! Image size helpers from wp-includes/media.php: `image_resize_dimensions()`,
//! `wp_get_image_encode_quality()`, `image_hwstring()`, `wp_image_matches_ratio()`,
//! `wp_fuzzy_number_match()`, `wp_expand_dimensions()`, `wp_get_additional_image_sizes()`,
//! `set_post_thumbnail_size()`, `remove_image_size()`, `image_make_intermediate_size()`,
//! `image_constrain_size_for_editor()` (with `$content_width`), `_wp_get_image_size_from_meta()`.
//!
//! The size registry itself (`add_image_size()`, `get_intermediate_image_sizes()`,
//! `wp_get_registered_image_subsizes()`) lives in rf-models' `attachments` module.

use crate::php;
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_models::attachments::{AdditionalImageSizes, ImageSize, wp_constrain_dimensions};

pub use rf_models::attachments::{
    add_image_size, get_intermediate_image_sizes, has_image_size, wp_get_registered_image_subsizes,
};

/// `wp_fuzzy_number_match( $expected, $actual, $precision = 1 )`.
pub fn wp_fuzzy_number_match(expected: f64, actual: f64, precision: f64) -> bool {
    (expected - actual).abs() <= precision
}

/// `image_hwstring( $width, $height )`.
pub fn image_hwstring(width: i64, height: i64) -> String {
    let mut out = String::new();
    if width != 0 {
        out.push_str(&format!("width=\"{width}\" "));
    }
    if height != 0 {
        out.push_str(&format!("height=\"{height}\" "));
    }
    out
}

/// `wp_get_additional_image_sizes()` — name → `{width, height, crop}`.
pub fn wp_get_additional_image_sizes(ctx: &Ctx) -> rf_core::Map<String, Value> {
    let mut out = Map::new();
    if let Some(r) = ctx.reg::<AdditionalImageSizes>() {
        for (name, (w, h, crop)) in &r.sizes {
            out.insert(name.clone(), json!({"width": w, "height": h, "crop": crop}));
        }
    }
    out
}

/// `set_post_thumbnail_size( $width, $height, $crop )` (boot time).
pub fn set_post_thumbnail_size(b: &mut AppBuilder, width: i64, height: i64, crop: Value) {
    add_image_size(b, "post-thumbnail", width, height, crop);
}

/// `remove_image_size( $name )` (boot time).
pub fn remove_image_size(b: &mut AppBuilder, name: &str) -> bool {
    b.registry::<AdditionalImageSizes>().sizes.shift_remove(name).is_some()
}

/// `wp_image_matches_ratio( $source_width, $source_height, $target_width, $target_height )`.
pub fn wp_image_matches_ratio(ctx: &Ctx, sw: i64, sh: i64, tw: i64, th: i64) -> bool {
    let (constrained, expected) = if sw > tw {
        (wp_constrain_dimensions(ctx, sw, sh, tw, 0), (tw, th))
    } else {
        (wp_constrain_dimensions(ctx, tw, th, sw, 0), (sw, sh))
    };
    wp_fuzzy_number_match(constrained.0 as f64, expected.0 as f64, 1.0)
        && wp_fuzzy_number_match(constrained.1 as f64, expected.1 as f64, 1.0)
}

/// `wp_expand_dimensions( $example_width, $example_height, $max_width, $max_height )`.
pub fn wp_expand_dimensions(ctx: &Ctx, ew: i64, eh: i64, max_w: i64, max_h: i64) -> (i64, i64) {
    wp_constrain_dimensions(ctx, ew * 1_000_000, eh * 1_000_000, max_w, max_h)
}

/// The `$crop` argument of `image_resize_dimensions()`: `false`/`true` or `[x, y]`.
#[derive(Debug, Clone, PartialEq)]
pub enum Crop {
    No,
    Center,
    /// `array( $x, $y )` (`left|center|right`, `top|center|bottom`).
    Pos(String, String),
}

impl Crop {
    /// From a PHP value (`bool` or 2-element array).
    pub fn from_value(v: &Value) -> Crop {
        match v {
            Value::Array(a) if a.len() == 2 => Crop::Pos(php::string(&a[0]), php::string(&a[1])),
            Value::Object(m) if m.len() == 2 => {
                let mut it = m.values();
                Crop::Pos(php::string(it.next().unwrap_or(&Value::Null)), php::string(it.next().unwrap_or(&Value::Null)))
            }
            other if truthy(other) => Crop::Center,
            _ => Crop::No,
        }
    }
    pub fn is_crop(&self) -> bool {
        !matches!(self, Crop::No)
    }
    pub fn to_value(&self) -> Value {
        match self {
            Crop::No => json!(false),
            Crop::Center => json!(true),
            Crop::Pos(x, y) => json!([x, y]),
        }
    }
}

/// `image_resize_dimensions( $orig_w, $orig_h, $dest_w, $dest_h, $crop )` →
/// `[dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h]`, `None` for `false`.
pub fn image_resize_dimensions(ctx: &Ctx, orig_w: i64, orig_h: i64, dest_w: i64, dest_h: i64, crop: &Crop) -> Option<[i64; 8]> {
    if orig_w <= 0 || orig_h <= 0 {
        return None;
    }
    if dest_w <= 0 && dest_h <= 0 {
        return None;
    }
    let out = apply_filters(
        ctx,
        "image_resize_dimensions",
        Value::Null,
        &[json!(orig_w), json!(orig_h), json!(dest_w), json!(dest_h), crop.to_value()],
    );
    if !out.is_null() {
        let a = out.as_array()?;
        if a.len() < 8 {
            return None;
        }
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
    let (new_w, new_h, crop_w, crop_h, s_x, s_y);
    if crop.is_crop() {
        let aspect = orig_w as f64 / orig_h as f64;
        let mut nw = dest_w.min(orig_w);
        let mut nh = dest_h.min(orig_h);
        if nw == 0 {
            nw = php::round(nh as f64 * aspect) as i64;
        }
        if nh == 0 {
            nh = php::round(nw as f64 / aspect) as i64;
        }
        let size_ratio = (nw as f64 / orig_w as f64).max(nh as f64 / orig_h as f64);
        let cw = php::round(nw as f64 / size_ratio);
        let ch = php::round(nh as f64 / size_ratio);
        let (x, y) = match crop {
            Crop::Pos(x, y) => (x.as_str(), y.as_str()),
            _ => ("center", "center"),
        };
        s_x = match x {
            "left" => 0.0,
            "right" => orig_w as f64 - cw,
            _ => ((orig_w as f64 - cw) / 2.0).floor(),
        };
        s_y = match y {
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
        let proceed = truthy(&apply_filters(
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

/// `wp_get_image_encode_quality( $mime_type, $size, $default_quality )`.
pub fn wp_get_image_encode_quality(ctx: &Ctx, mime_type: &str, size: &Value, default_quality: Option<i64>) -> i64 {
    let default = default_quality.unwrap_or(if mime_type == "image/webp" { 86 } else { 82 });
    let mut q = apply_filters(ctx, "wp_editor_set_quality", json!(default), &[json!(mime_type), size.clone()]);
    if mime_type == "image/jpeg" {
        q = apply_filters(ctx, "jpeg_quality", q, &[json!("image_resize")]);
    }
    let mut quality = if php::is_numeric(&q) { value_intval(&q) } else { default };
    if !(0..=100).contains(&quality) {
        quality = default;
    }
    if quality == 0 {
        quality = 1;
    }
    quality
}

/// `image_constrain_size_for_editor( $width, $height, $size, $context )` honouring
/// `$content_width` (through [`crate::bridges::content_width`]) and the admin context.
pub fn image_constrain_size_for_editor(ctx: &Ctx, width: i64, height: i64, size: &ImageSize, context: Option<&str>) -> (i64, i64) {
    let context = context.map(str::to_string).unwrap_or_else(|| if ctx.is_admin() { "edit".into() } else { "display".into() });
    let opt = |n: &str| rf_core::options::get_option_i64(ctx, n);
    let cw = crate::bridges::content_width(ctx);
    let additional = wp_get_additional_image_sizes(ctx);
    let (mut mw, mut mh) = match size {
        ImageSize::Dims(w, h) => (*w, *h),
        ImageSize::Named(n) => match n.as_str() {
            "thumb" | "thumbnail" => {
                let (w, h) = (opt("thumbnail_size_w"), opt("thumbnail_size_h"));
                if w == 0 && h == 0 { (128, 96) } else { (w, h) }
            }
            "medium" => (opt("medium_size_w"), opt("medium_size_h")),
            "medium_large" => {
                let mut w = opt("medium_large_size_w");
                if cw > 0 {
                    w = w.min(cw);
                }
                (w, opt("medium_large_size_h"))
            }
            "large" => {
                let mut w = opt("large_size_w");
                if cw > 0 {
                    w = w.min(cw);
                }
                (w, opt("large_size_h"))
            }
            other => match additional.get(other) {
                Some(s) => {
                    let mut w = s.get("width").map(value_intval).unwrap_or(0);
                    if cw > 0 && context == "edit" {
                        w = w.min(cw);
                    }
                    (w, s.get("height").map(value_intval).unwrap_or(0))
                }
                None => (width, height),
            },
        },
    };
    let sv = size_to_value(size);
    let v = apply_filters(ctx, "editor_max_image_size", json!([mw, mh]), &[sv, json!(context)]);
    if let Some(a) = v.as_array().filter(|a| a.len() >= 2) {
        mw = value_intval(&a[0]);
        mh = value_intval(&a[1]);
    }
    wp_constrain_dimensions(ctx, width, height, mw, mh)
}

/// The PHP value of a `$size` argument.
pub fn size_to_value(size: &ImageSize) -> Value {
    match size {
        ImageSize::Named(n) => json!(n),
        ImageSize::Dims(w, h) => json!([w, h]),
    }
}

/// A `$size` argument from a PHP value (`'thumbnail'` or `array( w, h )`).
pub fn size_from_value(v: &Value) -> ImageSize {
    match v {
        Value::Array(a) => ImageSize::Dims(a.first().map(value_intval).unwrap_or(0), a.get(1).map(value_intval).unwrap_or(0)),
        Value::Object(m) => {
            let mut it = m.values();
            ImageSize::Dims(it.next().map(value_intval).unwrap_or(0), it.next().map(value_intval).unwrap_or(0))
        }
        other => ImageSize::Named(php::string(other)),
    }
}

/// `implode( 'x', $size )` / the size name — used in class names.
pub fn size_class(size: &ImageSize) -> String {
    match size {
        ImageSize::Named(n) => n.clone(),
        ImageSize::Dims(w, h) => format!("{w}x{h}"),
    }
}

/// `_wp_get_image_size_from_meta( $size_name, $image_meta )`.
pub fn _wp_get_image_size_from_meta(size_name: &str, image_meta: &Map<String, Value>) -> Option<(i64, i64)> {
    if size_name == "full" {
        return Some((
            image_meta.get("width").map(value_intval).unwrap_or(0).max(0),
            image_meta.get("height").map(value_intval).unwrap_or(0).max(0),
        ));
    }
    let s = image_meta.get("sizes")?.get(size_name)?;
    if !truthy(s) {
        return None;
    }
    Some((s.get("width").map(value_intval).unwrap_or(0).abs(), s.get("height").map(value_intval).unwrap_or(0).abs()))
}

/// `image_make_intermediate_size( $file, $width, $height, $crop )` → the saved size data
/// (`file`, `width`, `height`, `mime-type`, `filesize`), `None` for `false`.
pub fn image_make_intermediate_size(ctx: &Ctx, file: &str, width: i64, height: i64, crop: &Crop) -> Option<Map<String, Value>> {
    if width == 0 && height == 0 {
        return None;
    }
    let mut editor = crate::editor::wp_get_image_editor(ctx, file, &Map::new()).ok()?;
    editor.resize(ctx, width, height, crop).ok()?;
    let saved = editor.save(ctx, None, None).ok()?;
    let mut m = saved.to_map();
    m.shift_remove("path");
    Some(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_dimensions() {
        let app = rf_core::testing::offline_app();
        let ctx = Ctx::cli(app);
        assert_eq!(image_resize_dimensions(&ctx, 1200, 800, 150, 150, &Crop::Center), Some([0, 0, 200, 0, 150, 150, 800, 800]));
        assert_eq!(image_resize_dimensions(&ctx, 1200, 800, 300, 300, &Crop::No), Some([0, 0, 0, 0, 300, 200, 1200, 800]));
        assert_eq!(image_resize_dimensions(&ctx, 1200, 800, 768, 0, &Crop::No), Some([0, 0, 0, 0, 768, 512, 1200, 800]));
        assert_eq!(image_resize_dimensions(&ctx, 1200, 800, 2048, 2048, &Crop::No), None);
        assert_eq!(
            image_resize_dimensions(&ctx, 1200, 800, 150, 150, &Crop::Pos("left".into(), "top".into())),
            Some([0, 0, 0, 0, 150, 150, 800, 800])
        );
        assert_eq!(image_hwstring(10, 0), "width=\"10\" ");
    }
}
