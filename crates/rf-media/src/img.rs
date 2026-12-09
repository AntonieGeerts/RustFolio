//! `<img>` markup from wp-includes/media.php: `get_image_tag()`,
//! `wp_get_attachment_image()`, srcset/sizes (`wp_calculate_image_srcset()`,
//! `wp_calculate_image_sizes()`, `wp_get_attachment_image_srcset()`,
//! `wp_get_attachment_image_sizes()`, `wp_image_add_srcset_and_sizes()`,
//! `wp_image_file_matches_image_meta()`, `wp_image_src_get_dimensions()`), content filtering
//! (`wp_filter_content_tags()`, `wp_img_tag_add_*()`, `wp_iframe_tag_add_loading_attr()`),
//! and the loading-optimization heuristics (`wp_get_loading_optimization_attributes()`,
//! `wp_omit_loading_attr_threshold()`, `wp_increase_content_media_count()`,
//! `wp_maybe_add_fetchpriority_high_attr()`, `wp_high_priority_element_flag()`,
//! `wp_lazy_loading_enabled()`), plus `wp_add_crossorigin_attributes()` and the
//! client-side media processing helpers.

use crate::bridges::{loop_state, with_state};
use crate::php;
use crate::sizes::{_wp_get_image_size_from_meta, image_hwstring, size_class, size_to_value, wp_image_matches_ratio};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, did_action, doing_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_formatting::escape::{esc_attr, esc_url};
use rf_models::attachments::{
    _wp_get_attachment_relative_path, ImageSize, image_downsize, wp_get_attachment_image_src, wp_get_attachment_image_src_icon,
    wp_get_attachment_metadata, wp_get_upload_dir,
};

fn re(p: &str) -> Regex {
    Regex::new(p).expect("static regex")
}

/// `get_image_tag( $id, $alt, $title, $align, $size )`.
pub fn get_image_tag(ctx: &Ctx, id: u64, alt: &str, title: &str, align: &str, size: &ImageSize) -> RfResult<String> {
    let (src, w, h) = match image_downsize(ctx, id, size)? {
        Some((s, w, h, _)) => (s, w, h),
        None => (String::new(), 0, 0),
    };
    let hwstring = image_hwstring(w, h);
    let title_attr = if title.is_empty() || title == "0" { String::new() } else { format!("title=\"{}\" ", esc_attr(ctx, title)) };
    let class = format!("align{} size-{} wp-image-{id}", esc_attr(ctx, align), esc_attr(ctx, &size_class(size)));
    let class = to_php_string(&apply_filters(ctx, "get_image_tag_class", json!(class), &[json!(id), json!(align), size_to_value(size)]));
    let html = format!("<img src=\"{}\" alt=\"{}\" {title_attr}{hwstring}class=\"{class}\" />", esc_url(ctx, &src), esc_attr(ctx, alt));
    Ok(to_php_string(&apply_filters(
        ctx,
        "get_image_tag",
        json!(html),
        &[json!(id), json!(alt), json!(title_attr), json!(align), size_to_value(size)],
    )))
}

fn is_numeric_v(v: Option<&Value>) -> bool {
    v.is_some_and(php::is_numeric)
}

fn absint_v(v: &Value) -> i64 {
    value_intval(v).abs()
}

/// `wp_get_attachment_image( $attachment_id, $size, $icon, $attr )`. `attr`: an
/// array (object) or a query string.
pub fn wp_get_attachment_image(ctx: &Ctx, attachment_id: u64, size: &ImageSize, icon: bool, attr: &Value) -> RfResult<String> {
    let mut html = String::new();
    let mut attr_out = attr.clone();
    if let Some((src, width, height, _)) = wp_get_attachment_image_src_icon(ctx, attachment_id, size, icon)? {
        let attachment = rf_models::posts::get_post(ctx, attachment_id)?;
        let sc = size_class(size);
        let alt_meta = to_php_string(&rf_models::meta::get_post_meta(ctx, attachment_id, "_wp_attachment_image_alt", true)?);
        let mut default_attr = Map::new();
        default_attr.insert("src".into(), json!(src));
        default_attr.insert("class".into(), json!(format!("attachment-{sc} size-{sc}")));
        default_attr.insert("alt".into(), json!(rf_formatting::phpfn::strip_tags(&alt_meta).trim()));
        let context = apply_filters(ctx, "wp_get_attachment_image_context", json!("wp_get_attachment_image"), &[]);
        let context = to_php_string(&context);
        let mut a = match rf_core::util::wp_parse_args(attr, &Value::Object(default_attr)) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if !is_numeric_v(a.get("width")) {
            a.insert("width".into(), json!(width));
        }
        if !is_numeric_v(a.get("height")) {
            a.insert("height".into(), json!(height));
        }
        let opt = wp_get_loading_optimization_attributes(ctx, "img", &Value::Object(a.clone()), &context);
        if let Value::Object(o) = opt {
            for (k, v) in o {
                a.insert(k, v);
            }
        }
        let dec_ok = a.get("decoding").is_some_and(|d| truthy(d) && matches!(d.as_str(), Some("async" | "sync" | "auto")));
        if !dec_ok {
            a.shift_remove("decoding");
        }
        if a.get("loading").is_some_and(|l| !l.is_null() && !truthy(l)) {
            a.shift_remove("loading");
        }
        if a.get("fetchpriority").is_some_and(|l| !l.is_null() && !truthy(l)) {
            a.shift_remove("fetchpriority");
        }
        if !a.get("srcset").is_some_and(truthy)
            && let Some(meta) = wp_get_attachment_metadata(ctx, attachment_id, false)?
        {
            let meta_v = Value::Object(meta);
            let sa = (width.abs(), height.abs());
            let srcset = wp_calculate_image_srcset(ctx, sa, &src, &meta_v, attachment_id);
            let sizes = wp_calculate_image_sizes(ctx, &ImageSize::Dims(sa.0, sa.1), Some(&src), Some(&meta_v), attachment_id);
            if let Some(srcset) = srcset
                && (sizes.is_some() || a.get("sizes").is_some_and(truthy))
            {
                a.insert("srcset".into(), json!(srcset));
                if !a.get("sizes").is_some_and(truthy) {
                    a.insert("sizes".into(), sizes.map(Value::from).unwrap_or(Value::Bool(false)));
                }
            }
        }
        let add_auto = truthy(&apply_filters(ctx, "wp_img_tag_add_auto_sizes", json!(true), &[]));
        if add_auto
            && a.get("loading").and_then(Value::as_str) == Some("lazy")
            && let Some(s) = a.get("sizes").filter(|s| !s.is_null())
        {
            let s = to_php_string(s);
            if !wp_sizes_attribute_includes_valid_auto(&s) {
                a.insert("sizes".into(), json!(format!("auto, {s}")));
            }
        }
        let post_v = attachment.as_ref().map(|p| p.to_value()).unwrap_or(Value::Null);
        let filtered = apply_filters(ctx, "wp_get_attachment_image_attributes", Value::Object(a), &[post_v, size_to_value(size)]);
        let mut a = filtered.as_object().cloned().unwrap_or_default();
        let mut w = width;
        let mut h = height;
        if let Some(v) = a.get("width").filter(|v| php::is_numeric(v)) {
            w = absint_v(v);
        }
        if let Some(v) = a.get("height").filter(|v| php::is_numeric(v)) {
            h = absint_v(v);
        }
        a.shift_remove("width");
        a.shift_remove("height");
        let hw = image_hwstring(w, h);
        html = format!("<img {hw}").trim_end().to_string();
        for (name, value) in &a {
            html.push_str(&format!(" {name}=\"{}\"", esc_attr(ctx, &to_php_string(value))));
        }
        html.push_str(" />");
        attr_out = Value::Object(a.iter().map(|(k, v)| (k.clone(), json!(esc_attr(ctx, &to_php_string(v))))).collect());
    }
    Ok(to_php_string(&apply_filters(
        ctx,
        "wp_get_attachment_image",
        json!(html),
        &[json!(attachment_id), size_to_value(size), json!(icon), attr_out],
    )))
}

/// `wp_get_attachment_image_srcset( $attachment_id, $size, $image_meta )`.
pub fn wp_get_attachment_image_srcset(ctx: &Ctx, attachment_id: u64, size: &ImageSize, image_meta: Option<&Value>) -> RfResult<Option<String>> {
    let Some((src, w, h, _)) = wp_get_attachment_image_src(ctx, attachment_id, size)? else { return Ok(None) };
    let meta = match image_meta.filter(|m| m.is_object()) {
        Some(m) => m.clone(),
        None => wp_get_attachment_metadata(ctx, attachment_id, false)?.map(Value::Object).unwrap_or(Value::Bool(false)),
    };
    Ok(wp_calculate_image_srcset(ctx, (w.abs(), h.abs()), &src, &meta, attachment_id))
}

/// `wp_get_attachment_image_sizes( $attachment_id, $size, $image_meta )`.
pub fn wp_get_attachment_image_sizes(ctx: &Ctx, attachment_id: u64, size: &ImageSize, image_meta: Option<&Value>) -> RfResult<Option<String>> {
    let Some((src, w, h, _)) = wp_get_attachment_image_src(ctx, attachment_id, size)? else { return Ok(None) };
    let meta = match image_meta.filter(|m| m.is_object()) {
        Some(m) => m.clone(),
        None => wp_get_attachment_metadata(ctx, attachment_id, false)?.map(Value::Object).unwrap_or(Value::Bool(false)),
    };
    Ok(wp_calculate_image_sizes(ctx, &ImageSize::Dims(w.abs(), h.abs()), Some(&src), Some(&meta), attachment_id))
}

fn host_matches(ctx: &Ctx, url: &str) -> bool {
    let Some(p) = rf_formatting::url::parse_url(url) else { return false };
    let mut domain = p.host.clone().unwrap_or_default();
    if let Some(port) = p.port {
        domain.push_str(&format!(":{port}"));
    }
    ctx.req.host == domain
}

/// `wp_calculate_image_srcset( $size_array, $image_src, $image_meta, $attachment_id )`.
pub fn wp_calculate_image_srcset(ctx: &Ctx, size_array: (i64, i64), image_src: &str, image_meta: &Value, attachment_id: u64) -> Option<String> {
    let size_v = json!([size_array.0, size_array.1]);
    let image_meta = apply_filters(ctx, "wp_calculate_image_srcset_meta", image_meta.clone(), &[size_v.clone(), json!(image_src), json!(attachment_id)]);
    let file = image_meta.get("file").map(to_php_string);
    if !image_meta.get("sizes").is_some_and(truthy) || file.as_ref().is_none_or(|f| f.len() < 4) {
        return None;
    }
    let file = file.unwrap_or_default();
    let (image_width, image_height) = size_array;
    if image_width < 1 {
        return None;
    }
    let image_basename = php::wp_basename(&file, "");
    let mut image_sizes: Vec<Value> = match image_meta.get("sizes") {
        Some(Value::Object(m)) => m.values().cloned().collect(),
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let thumb_gif = image_meta.get("sizes").and_then(|s| s.get("thumbnail")).and_then(|t| t.get("mime-type")).and_then(Value::as_str) == Some("image/gif");
    if !thumb_gif {
        image_sizes.push(json!({"width": image_meta.get("width").cloned().unwrap_or(Value::Null), "height": image_meta.get("height").cloned().unwrap_or(Value::Null), "file": image_basename}));
    } else if image_src.contains(&file) {
        return None;
    }
    let mut dirname = _wp_get_attachment_relative_path(&file);
    if !dirname.is_empty() {
        dirname = rf_core::util::trailingslashit(&dirname);
    }
    let upload_dir = wp_get_upload_dir(ctx);
    let mut image_baseurl = format!("{}{dirname}", rf_core::util::trailingslashit(&upload_dir.baseurl));
    if rf_core::links::is_ssl(ctx) && !image_baseurl.starts_with("https") && host_matches(ctx, &image_baseurl) {
        image_baseurl = rf_core::links::set_url_scheme(ctx, &image_baseurl, Some("https"));
    }
    static EDIT: Lazy<Regex> = Lazy::new(|| re(r"-e[0-9]{13}"));
    let src_base = php::wp_basename(image_src, "");
    let edit_hash = EDIT.find(&src_base).map(|m| m.as_str().to_string());
    let max_w = value_intval(&apply_filters(ctx, "max_srcset_image_width", json!(2048), std::slice::from_ref(&size_v)));
    let mut sources: Vec<(i64, Value)> = Vec::new();
    let mut src_matched = false;
    for image in &image_sizes {
        let Some(obj) = image.as_object() else { continue };
        let ifile = obj.get("file").map(to_php_string).unwrap_or_default();
        let iw = obj.get("width").map(value_intval).unwrap_or(0);
        let ih = obj.get("height").map(value_intval).unwrap_or(0);
        let mut is_src = false;
        if !src_matched && image_src.contains(&format!("{dirname}{ifile}")) {
            src_matched = true;
            is_src = true;
        }
        if let Some(h) = &edit_hash
            && ifile.find(h.as_str()).is_none_or(|p| p == 0)
        {
            continue;
        }
        if max_w != 0 && iw > max_w && !is_src {
            continue;
        }
        if wp_image_matches_ratio(ctx, image_width, image_height, iw, ih) {
            let source = json!({"url": format!("{image_baseurl}{ifile}"), "descriptor": "w", "value": obj.get("width").cloned().unwrap_or(json!(iw))});
            if is_src {
                sources.retain(|(k, _)| *k != iw);
                sources.insert(0, (iw, source));
            } else if let Some(e) = sources.iter_mut().find(|(k, _)| *k == iw) {
                e.1 = source;
            } else {
                sources.push((iw, source));
            }
        }
    }
    let mut sources_v = Map::new();
    for (k, v) in &sources {
        sources_v.insert(k.to_string(), v.clone());
    }
    let filtered = apply_filters(ctx, "wp_calculate_image_srcset", Value::Object(sources_v), &[size_v, json!(image_src), image_meta.clone(), json!(attachment_id)]);
    let list: Vec<Value> = match &filtered {
        Value::Object(m) => m.values().cloned().collect(),
        Value::Array(a) => a.clone(),
        _ => return None,
    };
    if !src_matched || list.len() < 2 {
        return None;
    }
    let mut srcset = String::new();
    for s in &list {
        let url = s.get("url").map(to_php_string).unwrap_or_default();
        srcset.push_str(&format!(
            "{} {}{}, ",
            url.replace(' ', "%20"),
            s.get("value").map(to_php_string).unwrap_or_default(),
            s.get("descriptor").map(to_php_string).unwrap_or_default()
        ));
    }
    Some(srcset.trim_end_matches([',', ' ']).to_string())
}

/// `wp_calculate_image_sizes( $size, $image_src, $image_meta, $attachment_id )`.
pub fn wp_calculate_image_sizes(ctx: &Ctx, size: &ImageSize, image_src: Option<&str>, image_meta: Option<&Value>, attachment_id: u64) -> Option<String> {
    let mut width = 0;
    let mut meta = image_meta.cloned().unwrap_or(Value::Null);
    match size {
        ImageSize::Dims(w, _) => width = w.abs(),
        ImageSize::Named(name) => {
            if !truthy(&meta)
                && attachment_id != 0
                && let Ok(Some(m)) = wp_get_attachment_metadata(ctx, attachment_id, false)
            {
                meta = Value::Object(m);
            }
            if let Value::Object(m) = &meta
                && let Some((w, _)) = _wp_get_image_size_from_meta(name, m)
            {
                width = w.abs();
            }
        }
    }
    if width == 0 {
        return None;
    }
    let sizes = format!("(max-width: {width}px) 100vw, {width}px");
    let v = apply_filters(
        ctx,
        "wp_calculate_image_sizes",
        json!(sizes),
        &[size_to_value(size), image_src.map(Value::from).unwrap_or(Value::Null), meta, json!(attachment_id)],
    );
    truthy(&v).then(|| to_php_string(&v))
}

fn ends_with_at(hay: &str, needle: &str) -> bool {
    // strrpos( $hay, $needle ) === strlen( $hay ) - strlen( $needle )
    hay.rfind(needle).is_some_and(|p| hay.len() >= needle.len() && p == hay.len() - needle.len())
}

/// `wp_image_file_matches_image_meta( $image_location, $image_meta, $attachment_id )`.
pub fn wp_image_file_matches_image_meta(ctx: &Ctx, image_location: &str, image_meta: &Value, attachment_id: u64) -> bool {
    let mut matched = false;
    if let Some(file) = image_meta.get("file").map(to_php_string).filter(|f| f.len() > 4) {
        let loc = image_location.split('?').next().unwrap_or("");
        if ends_with_at(loc, &file) {
            matched = true;
        } else {
            let mut dirname = _wp_get_attachment_relative_path(&file);
            if !dirname.is_empty() {
                dirname = rf_core::util::trailingslashit(&dirname);
            }
            if let Some(o) = image_meta.get("original_image").filter(|v| truthy(v))
                && ends_with_at(loc, &format!("{dirname}{}", to_php_string(o))) {
                    matched = true;
                }
            if !matched && let Some(Value::Object(sizes)) = image_meta.get("sizes") {
                for s in sizes.values() {
                    let rp = format!("{dirname}{}", s.get("file").map(to_php_string).unwrap_or_default());
                    if ends_with_at(loc, &rp) {
                        matched = true;
                        break;
                    }
                }
            }
        }
    }
    truthy(&apply_filters(ctx, "wp_image_file_matches_image_meta", json!(matched), &[json!(image_location), image_meta.clone(), json!(attachment_id)]))
}

/// `wp_image_src_get_dimensions( $image_src, $image_meta, $attachment_id )`.
pub fn wp_image_src_get_dimensions(ctx: &Ctx, image_src: &str, image_meta: &Value, attachment_id: u64) -> Option<(i64, i64)> {
    let mut dims: Option<(i64, i64)> = None;
    if let Some(file) = image_meta.get("file").map(to_php_string)
        && image_src.contains(&php::wp_basename(&file, ""))
    {
        dims = Some((image_meta.get("width").map(value_intval).unwrap_or(0), image_meta.get("height").map(value_intval).unwrap_or(0)));
    }
    if dims.is_none()
        && let Some(Value::Object(sizes)) = image_meta.get("sizes")
    {
        let src_filename = php::wp_basename(image_src, "");
        for s in sizes.values() {
            if s.get("file").map(to_php_string).as_deref() == Some(src_filename.as_str()) {
                dims = Some((s.get("width").map(value_intval).unwrap_or(0), s.get("height").map(value_intval).unwrap_or(0)));
                break;
            }
        }
    }
    let v = apply_filters(
        ctx,
        "wp_image_src_get_dimensions",
        dims.map(|(w, h)| json!([w, h])).unwrap_or(Value::Bool(false)),
        &[json!(image_src), image_meta.clone(), json!(attachment_id)],
    );
    match v {
        Value::Array(a) if a.len() >= 2 => Some((value_intval(&a[0]), value_intval(&a[1]))),
        _ => None,
    }
}

/// `wp_image_add_srcset_and_sizes( $image, $image_meta, $attachment_id )`.
pub fn wp_image_add_srcset_and_sizes(ctx: &Ctx, image: &str, image_meta: &Value, attachment_id: u64) -> String {
    if !image_meta.get("sizes").is_some_and(truthy) {
        return image.to_string();
    }
    static SRC: Lazy<Regex> = Lazy::new(|| re(r#"src="([^"]+)""#));
    static EDIT: Lazy<Regex> = Lazy::new(|| re(r"-e[0-9]{13}"));
    static W: Lazy<Regex> = Lazy::new(|| re(r#" width="([0-9]+)""#));
    static H: Lazy<Regex> = Lazy::new(|| re(r#" height="([0-9]+)""#));
    static IMG: Lazy<Regex> = Lazy::new(|| re(r"<img ([^>]+?)[/ ]*>"));
    let src_full = SRC.captures(image).map(|c| c[1].to_string()).unwrap_or_default();
    let image_src = src_full.split('?').next().unwrap_or("").to_string();
    if image_src.is_empty() {
        return image.to_string();
    }
    if let Some(file) = image_meta.get("file").map(to_php_string)
        && let Some(h) = EDIT.find(&file)
        && !php::wp_basename(&image_src, "").contains(h.as_str())
    {
        return image.to_string();
    }
    let width = W.captures(image).map(|c| rf_core::php::intval(&c[1])).unwrap_or(0);
    let height = H.captures(image).map(|c| rf_core::php::intval(&c[1])).unwrap_or(0);
    let size_array = if width != 0 && height != 0 {
        (width, height)
    } else {
        match wp_image_src_get_dimensions(ctx, &image_src, image_meta, attachment_id) {
            Some(s) => s,
            None => return image.to_string(),
        }
    };
    let srcset = wp_calculate_image_srcset(ctx, size_array, &image_src, image_meta, attachment_id);
    let Some(srcset) = srcset else { return image.to_string() };
    let has_sizes = image.find(" sizes=").is_some_and(|p| p > 0);
    let sizes = if has_sizes {
        None
    } else {
        match wp_calculate_image_sizes(ctx, &ImageSize::Dims(size_array.0, size_array.1), Some(&image_src), Some(image_meta), attachment_id) {
            Some(s) => Some(s),
            None => return image.to_string(),
        }
    };
    let mut attr = format!(" srcset=\"{}\"", esc_attr(ctx, &srcset));
    if let Some(s) = sizes {
        attr.push_str(&format!(" sizes=\"{}\"", esc_attr(ctx, &s)));
    }
    IMG.replace_all(image, |c: &regex::Captures| format!("<img {}{attr} />", &c[1])).into_owned()
}

/// `wp_lazy_loading_enabled( $tag_name, $context )`.
pub fn wp_lazy_loading_enabled(ctx: &Ctx, tag_name: &str, context: &str) -> bool {
    let default = tag_name == "img" || tag_name == "iframe";
    truthy(&apply_filters(ctx, "wp_lazy_loading_enabled", json!(default), &[json!(tag_name), json!(context)]))
}

/// `wp_filter_content_tags( $content, $context )` (`None` context = `current_filter()`).
pub fn wp_filter_content_tags(ctx: &Ctx, content: &str, context: Option<&str>) -> String {
    let context = match context {
        Some(c) => c.to_string(),
        None => rf_core::hooks::current_filter(ctx).unwrap_or_default(),
    };
    let add_iframe_loading = wp_lazy_loading_enabled(ctx, "iframe", &context);
    static TAG: Lazy<Regex> = Lazy::new(|| re(r"<(img|iframe)\s[^>]+>"));
    static WPIMG: Lazy<Regex> = Lazy::new(|| re(r"(?i)wp-image-([0-9]+)"));
    let matches: Vec<(String, String)> = TAG.captures_iter(content).map(|c| (c[0].to_string(), c[1].to_string())).collect();
    if matches.is_empty() {
        return content.to_string();
    }
    let mut images: indexmap::IndexMap<String, u64> = indexmap::IndexMap::new();
    let mut iframes: indexmap::IndexMap<String, u64> = indexmap::IndexMap::new();
    for (tag, name) in &matches {
        if name == "img" {
            let id = WPIMG.captures(tag).map(|c| rf_core::php::intval(&c[1]).unsigned_abs()).unwrap_or(0);
            images.insert(tag.clone(), id);
        } else {
            iframes.insert(tag.clone(), 0);
        }
    }
    let mut content = content.to_string();
    for (tag, _) in &matches {
        if let Some(id) = images.get(tag).copied() {
            let mut filtered = tag.clone();
            if id > 0 && !filtered.contains(" width=") && !filtered.contains(" height=") {
                filtered = wp_img_tag_add_width_and_height_attr(ctx, &filtered, &context, id);
            }
            if id > 0 && !filtered.contains(" srcset=") {
                filtered = wp_img_tag_add_srcset_and_sizes_attr(ctx, &filtered, &context, id);
            }
            filtered = wp_img_tag_add_loading_optimization_attrs(ctx, &filtered, &context);
            filtered = wp_img_tag_add_auto_sizes(ctx, &filtered);
            filtered = to_php_string(&apply_filters(ctx, "wp_content_img_tag", json!(filtered), &[json!(context), json!(id)]));
            if &filtered != tag {
                content = content.replace(tag.as_str(), &filtered);
            }
            images.shift_remove(tag);
        }
        if iframes.contains_key(tag) {
            let mut filtered = tag.clone();
            if add_iframe_loading && !filtered.contains(" loading=") {
                filtered = wp_iframe_tag_add_loading_attr(ctx, &filtered, &context);
            }
            if &filtered != tag {
                content = content.replace(tag.as_str(), &filtered);
            }
            iframes.shift_remove(tag);
        }
    }
    content
}

/// `wp_img_tag_add_auto_sizes( $image )`.
pub fn wp_img_tag_add_auto_sizes(ctx: &Ctx, image: &str) -> String {
    if !truthy(&apply_filters(ctx, "wp_img_tag_add_auto_sizes", json!(true), &[])) {
        return image.to_string();
    }
    let mut p = rf_html::TagProcessor::new(image);
    if !p.next_tag("IMG") {
        return image.to_string();
    }
    let s = |v: Option<rf_html::AttributeValue>| match v {
        Some(rf_html::AttributeValue::Str(s)) => Some(s),
        _ => None,
    };
    let Some(loading) = s(p.get_attribute("loading")) else { return image.to_string() };
    if loading.trim_matches([' ', '\t', '\x0c', '\r', '\n']).to_lowercase() != "lazy" {
        return image.to_string();
    }
    match s(p.get_attribute("width")) {
        Some(w) if !w.is_empty() => {}
        _ => return image.to_string(),
    }
    let Some(sizes) = s(p.get_attribute("sizes")) else { return image.to_string() };
    if wp_sizes_attribute_includes_valid_auto(&sizes) {
        return image.to_string();
    }
    p.set_attribute("sizes", format!("auto, {sizes}").as_str());
    p.get_updated_html()
}

/// `wp_sizes_attribute_includes_valid_auto( $sizes_attr )`.
pub fn wp_sizes_attribute_includes_valid_auto(sizes: &str) -> bool {
    let first = sizes.split(',').next().unwrap_or("");
    first.trim_matches([' ', '\t', '\x0c', '\r', '\n']).to_lowercase() == "auto"
}

/// `wp_enqueue_img_auto_sizes_contain_css_fix()` (hooked to `wp_head` at 0). The
/// back-compat `wp_print_auto_sizes_contain_css_fix` action is registered at 1 and
/// removed here.
pub fn wp_enqueue_img_auto_sizes_contain_css_fix(ctx: &Ctx) {
    let Some(prio) = rf_core::hooks::has_filter_id(ctx, "wp_head", "wp_print_auto_sizes_contain_css_fix") else { return };
    rf_core::hooks::remove_filter(ctx, "wp_head", "wp_print_auto_sizes_contain_css_fix", Some(prio));
    if !truthy(&apply_filters(ctx, "wp_img_tag_add_auto_sizes", json!(true), &[])) {
        return;
    }
    let handle = "wp-img-auto-sizes-contain";
    rf_assets::styles::wp_register_style(ctx, handle, "", &[], Value::Bool(false), "all");
    rf_assets::styles::wp_add_inline_style(ctx, handle, "img:is([sizes=auto i],[sizes^=\"auto,\" i]){contain-intrinsic-size:3000px 1500px}");
    rf_assets::styles::with_styles(ctx, (), |s| s.deps.queue.insert(0, handle.to_string()));
}

/// `wp_print_auto_sizes_contain_css_fix()` (deprecated; echoes the inline style).
pub fn wp_print_auto_sizes_contain_css_fix(ctx: &Ctx) {
    if !truthy(&apply_filters(ctx, "wp_img_tag_add_auto_sizes", json!(true), &[])) {
        return;
    }
    ctx.echo("\t<style>img:is([sizes=\"auto\" i], [sizes^=\"auto,\" i]) { contain-intrinsic-size: 3000px 1500px }</style>\n\t");
}

fn opt_attr(v: Option<String>) -> Value {
    v.map(Value::from).unwrap_or(Value::Null)
}

/// `wp_img_tag_add_loading_optimization_attrs( $image, $context )`.
pub fn wp_img_tag_add_loading_optimization_attrs(ctx: &Ctx, image: &str, context: &str) -> String {
    static SRC: Lazy<Regex> = Lazy::new(|| re(r#"(?i) src=["']?([^"']*)"#));
    static W: Lazy<Regex> = Lazy::new(|| re(r#" width=["']([0-9]+)["']"#));
    static H: Lazy<Regex> = Lazy::new(|| re(r#" height=["']([0-9]+)["']"#));
    static L: Lazy<Regex> = Lazy::new(|| re(r#" loading=["']([A-Za-z]+)["']"#));
    static F: Lazy<Regex> = Lazy::new(|| re(r#" fetchpriority=["']([A-Za-z]+)["']"#));
    static D: Lazy<Regex> = Lazy::new(|| re(r#" decoding=["']([A-Za-z]+)["']"#));
    let cap = |r: &Regex| r.captures(image).map(|c| c[1].to_string());
    let src = cap(&SRC);
    let width = cap(&W).map(|w| json!(rf_core::php::intval(&w))).unwrap_or(Value::Null);
    let height = cap(&H).map(|w| json!(rf_core::php::intval(&w))).unwrap_or(Value::Null);
    let loading_val = cap(&L);
    let fetch_val = cap(&F);
    let decoding_val = cap(&D);
    let attr = json!({
        "src": opt_attr(src), "width": width, "height": height, "loading": opt_attr(loading_val.clone()),
        "fetchpriority": opt_attr(fetch_val.clone()), "decoding": opt_attr(decoding_val.clone()),
    });
    let mut opt = wp_get_loading_optimization_attributes(ctx, "img", &attr, context).as_object().cloned().unwrap_or_default();
    let mut image = image.to_string();
    if !image.contains(" src=\"") {
        return image;
    }
    if decoding_val.as_deref().is_none_or(|d| d.is_empty() || d == "0") {
        let f = apply_filters(ctx, "wp_img_tag_add_decoding_attr", opt.get("decoding").cloned().unwrap_or(Value::Bool(false)), &[json!(image), json!(context)]);
        if opt.contains_key("decoding") && !truthy(&f) {
            opt.shift_remove("decoding");
        } else if matches!(f.as_str(), Some("async" | "sync" | "auto")) {
            opt.insert("decoding".into(), f);
        }
        if let Some(d) = opt.get("decoding").filter(|d| truthy(d)) {
            image = image.replacen("<img", &format!("<img decoding=\"{}\"", esc_attr(ctx, &to_php_string(d))), usize::MAX);
        }
    }
    if !image.contains(" width=\"") || !image.contains(" height=\"") {
        return image;
    }
    let enabled = wp_lazy_loading_enabled(ctx, "img", context);
    if loading_val.as_deref().is_none_or(|d| d.is_empty() || d == "0") && enabled {
        let f = apply_filters(ctx, "wp_img_tag_add_loading_attr", opt.get("loading").cloned().unwrap_or(Value::Bool(false)), &[json!(image), json!(context)]);
        if opt.contains_key("loading") && !truthy(&f) {
            opt.shift_remove("loading");
        } else if matches!(f.as_str(), Some("lazy" | "eager")) {
            opt.insert("loading".into(), f);
        }
        if let Some(d) = opt.get("loading").filter(|d| truthy(d)) {
            image = image.replacen("<img", &format!("<img loading=\"{}\"", esc_attr(ctx, &to_php_string(d))), usize::MAX);
        }
    }
    if fetch_val.as_deref().is_none_or(|d| d.is_empty() || d == "0")
        && let Some(d) = opt.get("fetchpriority").filter(|d| truthy(d))
    {
        image = image.replacen("<img", &format!("<img fetchpriority=\"{}\"", esc_attr(ctx, &to_php_string(d))), usize::MAX);
    }
    image
}

/// `wp_img_tag_add_width_and_height_attr( $image, $context, $attachment_id )`.
pub fn wp_img_tag_add_width_and_height_attr(ctx: &Ctx, image: &str, context: &str, attachment_id: u64) -> String {
    static SRC: Lazy<Regex> = Lazy::new(|| re(r#"src="([^"]+)""#));
    static STYLE: Lazy<Regex> = Lazy::new(|| re(r#"style="width:\s*(\d+)px;""#));
    let src = SRC.captures(image).map(|c| c[1].to_string()).unwrap_or_default();
    let image_src = src.split('?').next().unwrap_or("").to_string();
    if image_src.is_empty() {
        return image.to_string();
    }
    let add = apply_filters(ctx, "wp_img_tag_add_width_and_height_attr", json!(true), &[json!(image), json!(context), json!(attachment_id)]);
    if add == Value::Bool(true) {
        let meta = wp_get_attachment_metadata(ctx, attachment_id, false).ok().flatten().map(Value::Object).unwrap_or(Value::Bool(false));
        if let Some((mut w, mut h)) = wp_image_src_get_dimensions(ctx, &image_src, &meta, attachment_id)
            && w != 0
            && h != 0
        {
            let sw = STYLE.captures(image).map(|c| rf_core::php::intval(&c[1])).unwrap_or(0);
            if sw != 0 {
                h = php::round(h as f64 * sw as f64 / w as f64) as i64;
                w = sw;
            }
            let hw = image_hwstring(w, h).trim().to_string();
            return image.replacen("<img", &format!("<img {hw}"), usize::MAX);
        }
    }
    image.to_string()
}

/// `wp_img_tag_add_srcset_and_sizes_attr( $image, $context, $attachment_id )`.
pub fn wp_img_tag_add_srcset_and_sizes_attr(ctx: &Ctx, image: &str, context: &str, attachment_id: u64) -> String {
    let add = apply_filters(ctx, "wp_img_tag_add_srcset_and_sizes_attr", json!(true), &[json!(image), json!(context), json!(attachment_id)]);
    if add == Value::Bool(true) {
        let meta = wp_get_attachment_metadata(ctx, attachment_id, false).ok().flatten().map(Value::Object).unwrap_or(Value::Bool(false));
        return wp_image_add_srcset_and_sizes(ctx, image, &meta, attachment_id);
    }
    image.to_string()
}

/// `wp_iframe_tag_add_loading_attr( $iframe, $context )`.
pub fn wp_iframe_tag_add_loading_attr(ctx: &Ctx, iframe: &str, context: &str) -> String {
    let attr = json!({
        "width": if iframe.contains(" width=\"") { json!(100) } else { Value::Null },
        "height": if iframe.contains(" height=\"") { json!(100) } else { Value::Null },
        "loading": Value::Null,
    });
    let opt = wp_get_loading_optimization_attributes(ctx, "iframe", &attr, context);
    if !iframe.contains(" src=\"") || !iframe.contains(" width=\"") || !iframe.contains(" height=\"") {
        return iframe.to_string();
    }
    let value = opt.get("loading").cloned().unwrap_or(Value::Bool(false));
    let value = apply_filters(ctx, "wp_iframe_tag_add_loading_attr", value, &[json!(iframe), json!(context)]);
    if truthy(&value) {
        let v = match value.as_str() {
            Some(s @ ("lazy" | "eager")) => s.to_string(),
            _ => "lazy".to_string(),
        };
        return iframe.replacen("<iframe", &format!("<iframe loading=\"{}\"", esc_attr(ctx, &v)), usize::MAX);
    }
    iframe.to_string()
}

fn ret_loading(ctx: &Ctx, attrs: Map<String, Value>, tag_name: &str, attr: &Value, context: &str) -> Value {
    apply_filters(ctx, "wp_get_loading_optimization_attributes", Value::Object(attrs), &[json!(tag_name), attr.clone(), json!(context)])
}

fn isset(attr: &Value, k: &str) -> bool {
    attr.get(k).is_some_and(|v| !v.is_null())
}

/// `wp_get_loading_optimization_attributes( $tag_name, $attr, $context )`.
pub fn wp_get_loading_optimization_attributes(ctx: &Ctx, tag_name: &str, attr: &Value, context: &str) -> Value {
    let pre = apply_filters(ctx, "pre_wp_get_loading_optimization_attributes", json!(false), &[json!(tag_name), attr.clone(), json!(context)]);
    if pre.is_object() || pre.is_array() {
        return pre;
    }
    let mut la = Map::new();
    if context == "template" {
        return ret_loading(ctx, la, tag_name, attr, context);
    }
    if tag_name != "img" && tag_name != "iframe" {
        return ret_loading(ctx, la, tag_name, attr, context);
    }
    if (context != "the_content" && doing_filter(ctx, Some("the_content")))
        || (context != "widget_text_content" && doing_filter(ctx, Some("widget_text_content")))
        || (context != "widget_block_content" && doing_filter(ctx, Some("widget_block_content")))
    {
        return ret_loading(ctx, la, tag_name, attr, context);
    }
    if tag_name == "img" {
        la.insert("decoding".into(), attr.get("decoding").filter(|v| !v.is_null()).cloned().unwrap_or(json!("async")));
    }
    if !isset(attr, "width") || !isset(attr, "height") {
        return ret_loading(ctx, la, tag_name, attr, context);
    }
    let mut maybe_in_viewport: Option<bool> = None;
    let mut increase_count = false;
    let mut maybe_increase_count = false;
    if isset(attr, "loading") {
        maybe_in_viewport = Some(attr.get("loading").and_then(Value::as_str) != Some("lazy"));
    }
    let existing = attr.get("fetchpriority").filter(|v| !v.is_null()).map(to_php_string);
    let is_low = existing.as_deref() == Some("low");
    match existing.as_deref() {
        Some("high") => {
            if maybe_in_viewport == Some(false) {
                la.insert("fetchpriority".into(), json!("high"));
            } else {
                maybe_in_viewport = Some(true);
            }
        }
        Some("low") => {
            maybe_in_viewport = Some(false);
            la.insert("fetchpriority".into(), json!("low"));
        }
        Some("auto") => {
            la.insert("fetchpriority".into(), json!("auto"));
        }
        _ => {}
    }
    if maybe_in_viewport.is_none() {
        let forced = apply_filters(ctx, "wp_loading_optimization_force_header_contexts", json!({"template_part_header": true, "get_header_image_tag": true}), &[]);
        let ls = loop_state(ctx);
        if forced.get(context).is_some() {
            maybe_in_viewport = Some(true);
            maybe_increase_count = true;
        } else if !ctx.is_admin() && ls.in_the_loop_main_query {
            let count = wp_increase_content_media_count(ctx, 0);
            increase_count = true;
            maybe_in_viewport = Some(count < wp_omit_loading_attr_threshold(ctx, false));
        } else if ls.before_main_loop && did_action(ctx, "get_header") > 0 && did_action(ctx, "get_footer") == 0 {
            maybe_in_viewport = Some(true);
            maybe_increase_count = true;
        }
    }
    if maybe_in_viewport == Some(true) {
        la = wp_maybe_add_fetchpriority_high_attr(ctx, la, tag_name, attr);
    } else if !is_low && wp_lazy_loading_enabled(ctx, tag_name, context) {
        la.insert("loading".into(), json!("lazy"));
    }
    if existing.as_deref() != Some("auto") {
        if increase_count {
            wp_increase_content_media_count(ctx, 1);
        } else if maybe_increase_count {
            let min = php::floatval(&apply_filters(ctx, "wp_min_priority_img_pixels", json!(50000), &[]));
            if min <= php::floatval(&attr["width"]) * php::floatval(&attr["height"]) {
                wp_increase_content_media_count(ctx, 1);
            }
        }
    }
    ret_loading(ctx, la, tag_name, attr, context)
}

/// `wp_omit_loading_attr_threshold( $force )`.
pub fn wp_omit_loading_attr_threshold(ctx: &Ctx, force: bool) -> i64 {
    if let Some(t) = with_state(ctx, |s| s.omit_threshold)
        && !force
    {
        return t;
    }
    let t = value_intval(&apply_filters(ctx, "wp_omit_loading_attr_threshold", json!(3), &[]));
    with_state(ctx, |s| s.omit_threshold = Some(t));
    t
}

/// `wp_increase_content_media_count( $amount )`.
pub fn wp_increase_content_media_count(ctx: &Ctx, amount: i64) -> i64 {
    with_state(ctx, |s| {
        s.content_media_count += amount;
        s.content_media_count
    })
}

/// `wp_maybe_add_fetchpriority_high_attr( $loading_attrs, $tag_name, $attr )`.
pub fn wp_maybe_add_fetchpriority_high_attr(ctx: &Ctx, mut la: Map<String, Value>, tag_name: &str, attr: &Value) -> Map<String, Value> {
    if tag_name != "img" {
        return la;
    }
    let existing = attr.get("fetchpriority").filter(|v| !v.is_null()).map(to_php_string);
    if let Some(e) = existing.as_deref()
        && e != "auto"
    {
        if e == "high" {
            la.insert("fetchpriority".into(), json!("high"));
            wp_high_priority_element_flag(ctx, Some(false));
        }
        return la;
    }
    if la.get("loading").and_then(Value::as_str) == Some("lazy") {
        return la;
    }
    if !wp_high_priority_element_flag(ctx, None) {
        return la;
    }
    let min = php::floatval(&apply_filters(ctx, "wp_min_priority_img_pixels", json!(50000), &[]));
    if min <= php::floatval(&attr["width"]) * php::floatval(&attr["height"]) {
        if existing.as_deref() != Some("auto") {
            la.insert("fetchpriority".into(), json!("high"));
        }
        wp_high_priority_element_flag(ctx, Some(false));
    }
    la
}

/// `wp_high_priority_element_flag( $value )`.
pub fn wp_high_priority_element_flag(ctx: &Ctx, value: Option<bool>) -> bool {
    with_state(ctx, |s| {
        if let Some(v) = value {
            s.high_priority_element = Some(v);
        }
        s.high_priority_element.unwrap_or(true)
    })
}

/// `_wp_post_thumbnail_class_filter( $attr )`.
pub fn _wp_post_thumbnail_class_filter(attr: Value) -> Value {
    let mut a = attr;
    let c = a.get("class").map(to_php_string).unwrap_or_default();
    a["class"] = json!(format!("{c} wp-post-image"));
    a
}

/// `_wp_post_thumbnail_class_filter_add()`.
pub fn _wp_post_thumbnail_class_filter_add(ctx: &Ctx) {
    rf_core::hooks::add_filter(ctx, "wp_get_attachment_image_attributes", "_wp_post_thumbnail_class_filter", 10, |_, v, _| _wp_post_thumbnail_class_filter(v));
}

/// `_wp_post_thumbnail_class_filter_remove()`.
pub fn _wp_post_thumbnail_class_filter_remove(ctx: &Ctx) {
    rf_core::hooks::remove_filter(ctx, "wp_get_attachment_image_attributes", "_wp_post_thumbnail_class_filter", Some(10));
}

/// `_wp_post_thumbnail_context_filter_add()`.
pub fn _wp_post_thumbnail_context_filter_add(ctx: &Ctx) {
    rf_core::hooks::add_filter(ctx, "wp_get_attachment_image_context", "_wp_post_thumbnail_context_filter", 10, |_, _, _| json!("the_post_thumbnail"));
}

/// `_wp_post_thumbnail_context_filter_remove()`.
pub fn _wp_post_thumbnail_context_filter_remove(ctx: &Ctx) {
    rf_core::hooks::remove_filter(ctx, "wp_get_attachment_image_context", "_wp_post_thumbnail_context_filter", Some(10));
}

/// `wp_is_client_side_media_processing_enabled()`.
pub fn wp_is_client_side_media_processing_enabled(ctx: &Ctx) -> bool {
    let host = ctx.req.host.split(':').next().unwrap_or("").to_lowercase();
    let enabled = rf_core::links::is_ssl(ctx) || host == "localhost" || host.ends_with(".localhost");
    truthy(&apply_filters(ctx, "wp_client_side_media_processing_enabled", json!(enabled), &[]))
}

/// `wp_get_chromium_major_version()`.
pub fn wp_get_chromium_major_version(ctx: &Ctx) -> Option<i64> {
    static CH: Lazy<Regex> = Lazy::new(|| re(r"Chrome/(\d+)"));
    let ua = ctx.req.headers.get("user-agent")?;
    CH.captures(ua).map(|c| rf_core::php::intval(&c[1]))
}

/// `wp_set_client_side_media_processing_flag()` (`admin_init`).
pub fn wp_set_client_side_media_processing_flag(ctx: &Ctx) {
    if !wp_is_client_side_media_processing_enabled(ctx) {
        return;
    }
    rf_assets::scripts::wp_add_inline_script(ctx, "wp-block-editor", "window.__clientSideMediaProcessing = true;", "before");
    if wp_get_chromium_major_version(ctx).is_some_and(|v| v >= 137) {
        rf_assets::scripts::wp_add_inline_script(ctx, "wp-block-editor", "window.__documentIsolationPolicy = true;", "before");
    }
}

/// `wp_start_cross_origin_isolation_output_buffer()`.
pub fn wp_start_cross_origin_isolation_output_buffer(ctx: &Ctx) {
    if wp_get_chromium_major_version(ctx).is_none_or(|v| v < 137) {
        return;
    }
    ctx.ob_start_with(|ctx, out| {
        ctx.header("Document-Isolation-Policy", "isolate-and-credentialless");
        wp_add_crossorigin_attributes(ctx, &out)
    });
}

/// `wp_set_up_cross_origin_isolation()` — the screen checks (`is_block_editor()` ...) are
/// the caller's (rf-admin) responsibility: call this on block-editor screens.
pub fn wp_set_up_cross_origin_isolation(ctx: &Ctx) {
    if !wp_is_client_side_media_processing_enabled(ctx) {
        return;
    }
    if let Some(a) = ctx.req.get.get("action").map(to_php_string)
        && a != "edit"
    {
        return;
    }
    if !rf_models::capabilities::current_user_can(ctx, "upload_files", &[]) {
        return;
    }
    wp_start_cross_origin_isolation_output_buffer(ctx);
}

/// `wp_add_crossorigin_attributes( $html )`.
pub fn wp_add_crossorigin_attributes(ctx: &Ctx, html: &str) -> String {
    let site_url = rf_core::links::site_url(ctx, "");
    let mut p = rf_html::TagProcessor::new(html);
    while p.next_tag(()) {
        let Some(tag) = p.get_tag() else { continue };
        let attrs: &[&str] = match tag.as_str() {
            "AUDIO" => &["src"],
            "LINK" => &["href"],
            "SCRIPT" => &["src"],
            "VIDEO" => &["src", "poster"],
            "SOURCE" => &["src"],
            _ => continue,
        };
        if p.get_attribute("crossorigin").is_some() {
            continue;
        }
        if tag == "AUDIO" || tag == "VIDEO" {
            p.set_bookmark("audio-video-parent");
        }
        p.set_bookmark("resume");
        let mut sought = false;
        let mut cross = false;
        for a in attrs {
            if let Some(rf_html::AttributeValue::Str(url)) = p.get_attribute(a)
                && !url.starts_with(&site_url)
                && !url.starts_with('/')
            {
                cross = true;
            }
            if cross {
                break;
            }
        }
        if cross {
            if tag == "SOURCE" {
                sought = p.seek("audio-video-parent");
                if sought {
                    p.set_attribute("crossorigin", "anonymous");
                }
            } else {
                p.set_attribute("crossorigin", "anonymous");
            }
            if sought {
                p.seek("resume");
                p.release_bookmark("audio-video-parent");
            }
        }
    }
    p.get_updated_html()
}
