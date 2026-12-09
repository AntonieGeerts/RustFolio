//! Theme modifications, custom header/background/logo, custom CSS and editor styles
//! (theme.php, general-template.php).

use crate::supports::{current_theme_supports, get_theme_support_arg};
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::options::{delete_option, get_option, get_option_str, update_option};
use rf_core::php::{absint, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};

// ---------------------------------------------------------------------------------------
// Theme mods
// ---------------------------------------------------------------------------------------

/// `get_theme_mods()`.
pub fn get_theme_mods(ctx: &Ctx) -> Map<String, Value> {
    if !ctx.app.has_db() {
        return Map::new();
    }
    let theme_slug = get_option_str(ctx, "stylesheet");
    let mut mods = get_option(ctx, &format!("theme_mods_{theme_slug}"));
    if mods == Value::Bool(false) {
        let mut theme_name = get_option(ctx, "current_theme");
        if theme_name == Value::Bool(false) {
            theme_name = crate::themes::wp_get_theme(ctx, "", "").get(ctx, "Name");
        }
        let theme_name = to_php_string(&theme_name);
        mods = get_option(ctx, &format!("mods_{theme_name}")); // Deprecated location.
        if ctx.is_admin() && mods != Value::Bool(false) {
            let _ = update_option(ctx, &format!("theme_mods_{theme_slug}"), mods.clone(), None);
            let _ = delete_option(ctx, &format!("mods_{theme_name}"));
        }
    }
    match mods {
        Value::Object(o) => o,
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Map::new(),
    }
}

/// `get_theme_mod( $name, $default_value )`. A string default containing a `%s`-style
/// placeholder is passed through `sprintf()` with the template and stylesheet directory URIs.
pub fn get_theme_mod(ctx: &Ctx, name: &str, default_value: Value) -> Value {
    let mods = get_theme_mods(ctx);
    if let Some(v) = mods.get(name).filter(|v| !v.is_null()) {
        return apply_filters(ctx, &format!("theme_mod_{name}"), v.clone(), &[]);
    }
    let mut default_value = default_value;
    if let Value::String(s) = &default_value {
        static PAT: once_cell::sync::Lazy<fancy_like::Pattern> = once_cell::sync::Lazy::new(fancy_like::Pattern::new);
        if PAT.has_placeholder(s) {
            // Remove a single trailing percent sign.
            let mut s2 = s.clone();
            if s2.ends_with('%') && !s2.ends_with("%%") {
                s2.pop();
            }
            default_value = Value::String(crate::sprintf::sprintf(
                &s2,
                &[&crate::dirs::get_template_directory_uri(ctx), &crate::dirs::get_stylesheet_directory_uri(ctx)],
            ));
        }
    }
    apply_filters(ctx, &format!("theme_mod_{name}"), default_value, &[])
}

/// `#(?<!%)%(?:\d+\$?)?s#` without look-behind support in the `regex` crate.
mod fancy_like {
    pub struct Pattern;
    impl Pattern {
        pub fn new() -> Self {
            Pattern
        }
        pub fn has_placeholder(&self, s: &str) -> bool {
            let b = s.as_bytes();
            for i in 0..b.len() {
                if b[i] != b'%' || (i > 0 && b[i - 1] == b'%') {
                    continue;
                }
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j > i + 1 && j < b.len() && b[j] == b'$' {
                    j += 1;
                }
                if j < b.len() && b[j] == b's' {
                    return true;
                }
            }
            false
        }
    }
}

/// `set_theme_mod( $name, $value )` (filter `pre_set_theme_mod_{$name}`).
pub fn set_theme_mod(ctx: &Ctx, name: &str, value: Value) -> RfResult<bool> {
    let mut mods = get_theme_mods(ctx);
    let old_value = mods.get(name).cloned().unwrap_or(Value::Bool(false));
    let v = apply_filters(ctx, &format!("pre_set_theme_mod_{name}"), value, &[old_value]);
    mods.insert(name.to_string(), v);
    let theme = get_option_str(ctx, "stylesheet");
    update_option(ctx, &format!("theme_mods_{theme}"), Value::Object(mods), None)
}

/// `remove_theme_mod( $name )`.
pub fn remove_theme_mod(ctx: &Ctx, name: &str) -> RfResult<()> {
    let mut mods = get_theme_mods(ctx);
    if mods.get(name).is_none_or(Value::is_null) {
        return Ok(());
    }
    mods.shift_remove(name);
    if mods.is_empty() {
        return remove_theme_mods(ctx);
    }
    let theme = get_option_str(ctx, "stylesheet");
    update_option(ctx, &format!("theme_mods_{theme}"), Value::Object(mods), None)?;
    Ok(())
}

/// `remove_theme_mods()`.
pub fn remove_theme_mods(ctx: &Ctx) -> RfResult<()> {
    delete_option(ctx, &format!("theme_mods_{}", get_option_str(ctx, "stylesheet")))?;
    // Old style.
    let mut theme_name = get_option(ctx, "current_theme");
    if theme_name == Value::Bool(false) {
        theme_name = crate::themes::wp_get_theme(ctx, "", "").get(ctx, "Name");
    }
    delete_option(ctx, &format!("mods_{}", to_php_string(&theme_name)))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Custom header
// ---------------------------------------------------------------------------------------

/// `$_wp_default_headers` (per request).
#[derive(Debug, Clone, Default)]
pub struct DefaultHeaders {
    pub headers: IndexMap<String, Value>,
    /// `static $_wp_random_header` of `_get_random_header_data()`.
    pub random: Option<Map<String, Value>>,
}

/// `get_header_textcolor()`.
pub fn get_header_textcolor(ctx: &Ctx) -> Value {
    get_theme_mod(ctx, "header_textcolor", get_theme_support_arg(ctx, "custom-header", "default-text-color"))
}

/// `header_textcolor()`.
pub fn header_textcolor(ctx: &Ctx) {
    ctx.echo(&to_php_string(&get_header_textcolor(ctx)));
}

/// `display_header_text()`.
pub fn display_header_text(ctx: &Ctx) -> bool {
    if !current_theme_supports(ctx, "custom-header", &[json!("header-text")]) {
        return false;
    }
    let text_color = get_theme_mod(ctx, "header_textcolor", get_theme_support_arg(ctx, "custom-header", "default-text-color"));
    text_color != json!("blank")
}

/// `has_header_image()`.
pub fn has_header_image(ctx: &Ctx) -> bool {
    get_header_image(ctx).is_some_and(|s| !s.is_empty())
}

/// `get_header_image()` — `None` for `false`.
pub fn get_header_image(ctx: &Ctx) -> Option<String> {
    let mut url = get_theme_mod(ctx, "header_image", get_theme_support_arg(ctx, "custom-header", "default-image"));
    if url == json!("remove-header") {
        return None;
    }
    if is_random_header_image(ctx, "any") {
        url = Value::String(get_random_header_image(ctx));
    }
    let url = apply_filters(ctx, "get_header_image", url, &[]);
    let Value::String(url) = url else { return None };
    let url = url.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    Some(rf_formatting::sanitize_url(ctx, &rf_core::links::set_url_scheme(ctx, url, None), None))
}

/// A custom header object (`get_custom_header()`).
pub type CustomHeader = Map<String, Value>;

/// `get_header_image_tag( $attr )`.
pub fn get_header_image_tag(ctx: &Ctx, attr: &Map<String, Value>) -> String {
    let mut header = get_custom_header(ctx);
    let url = get_header_image(ctx).unwrap_or_default();
    header.insert("url".into(), if url.is_empty() { Value::Bool(false) } else { json!(url) });
    if url.is_empty() {
        return String::new();
    }
    let width = absint(header.get("width").unwrap_or(&Value::Null));
    let height = absint(header.get("height").unwrap_or(&Value::Null));
    let attachment_id = header.get("attachment_id").map(value_intval).unwrap_or(0).max(0) as u64;
    let mut alt = String::new();
    if attachment_id > 0
        && let Ok(Value::String(a)) = rf_models::meta::get_post_meta(ctx, attachment_id, "_wp_attachment_image_alt", true)
    {
        alt = a;
    }
    let mut attr = rf_core::util::wp_parse_args(
        &Value::Object(attr.clone()),
        &json!({"src": url, "width": width, "height": height, "alt": alt}),
    )
    .as_object()
    .cloned()
    .unwrap_or_default();
    // Generate 'srcset' and 'sizes' if not already present.
    if !attr.get("srcset").is_some_and(truthy) && attachment_id > 0 {
        let image_meta = rf_models::meta::get_post_meta(ctx, attachment_id, "_wp_attachment_metadata", true).unwrap_or(Value::Null);
        if image_meta.is_object() || image_meta.is_array() {
            let s = crate::slots::slots(ctx);
            let size_array = [width, height];
            let srcset = s.image_srcset.as_ref().and_then(|f| f(ctx, size_array, &url, &image_meta, attachment_id));
            let sizes = if attr.get("sizes").is_some_and(truthy) {
                Some(to_php_string(&attr["sizes"]))
            } else {
                s.image_sizes.as_ref().and_then(|f| f(ctx, size_array, &url, &image_meta, attachment_id))
            };
            if let (Some(srcset), Some(sizes)) = (srcset.filter(|s| !s.is_empty()), sizes.filter(|s| !s.is_empty())) {
                attr.insert("srcset".into(), json!(srcset));
                attr.insert("sizes".into(), json!(sizes));
            }
        }
    }
    for (k, v) in loading_optimization_attributes(ctx, "img", &attr, "get_header_image_tag") {
        attr.insert(k, v);
    }
    for k in ["loading", "fetchpriority", "decoding"] {
        // isset( $attr[ $k ] ) && ! $attr[ $k ]
        if attr.get(k).is_some_and(|v| !v.is_null() && !truthy(v)) {
            attr.shift_remove(k);
        }
    }
    let attr = apply_filters(ctx, "get_header_image_tag_attributes", Value::Object(attr), &[Value::Object(header.clone())]);
    let attr: Map<String, Value> = attr
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| {
            let s = rf_formatting::esc_attr(ctx, &to_php_string(&v));
            (k, Value::String(s))
        })
        .collect();
    let mut html = String::from("<img");
    for (name, value) in &attr {
        html.push_str(&format!(" {name}=\"{}\"", to_php_string(value)));
    }
    html.push_str(" />");
    rf_core::hooks::apply_filters_str(ctx, "get_header_image_tag", html, &[Value::Object(header), Value::Object(attr)])
}

fn loading_optimization_attributes(ctx: &Ctx, tag: &str, attr: &Map<String, Value>, context: &str) -> Map<String, Value> {
    crate::slots::wp_get_loading_optimization_attributes(ctx, tag, attr, context)
}

/// `the_header_image_tag( $attr )`.
pub fn the_header_image_tag(ctx: &Ctx, attr: &Map<String, Value>) {
    ctx.echo(&get_header_image_tag(ctx, attr));
}

fn pick_random(len: usize) -> usize {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as usize).unwrap_or(0);
    if len == 0 { 0 } else { nanos % len }
}

/// `_get_random_header_data()` (an empty object when there is nothing to pick from).
pub fn _get_random_header_data(ctx: &Ctx) -> Map<String, Value> {
    if let Some(r) = ctx.st::<DefaultHeaders>().borrow().random.clone()
        && !r.is_empty()
    {
        return r;
    }
    let header_image_mod = get_theme_mod(ctx, "header_image", json!(""));
    let defaults = ctx.st::<DefaultHeaders>().borrow().headers.clone();
    let headers: Vec<Value> = if header_image_mod == json!("random-uploaded-image") {
        get_uploaded_header_images(ctx).into_values().collect()
    } else if !defaults.is_empty()
        && (header_image_mod == json!("random-default-image") || current_theme_supports(ctx, "custom-header", &[json!("random-default")]))
    {
        defaults.into_values().collect()
    } else {
        Vec::new()
    };
    if headers.is_empty() {
        return Map::new();
    }
    let mut picked = headers[pick_random(headers.len())].as_object().cloned().unwrap_or_default();
    let t = crate::dirs::get_template_directory_uri(ctx);
    let s = crate::dirs::get_stylesheet_directory_uri(ctx);
    for key in ["url", "thumbnail_url"] {
        let f = picked.get(key).map(to_php_string).unwrap_or_default();
        picked.insert(key.into(), json!(crate::sprintf::sprintf(&f, &[&t, &s])));
    }
    ctx.st::<DefaultHeaders>().borrow_mut().random = Some(picked.clone());
    picked
}

/// `get_random_header_image()`.
pub fn get_random_header_image(ctx: &Ctx) -> String {
    let r = _get_random_header_data(ctx);
    match r.get("url") {
        Some(u) if truthy(u) => to_php_string(u),
        _ => String::new(),
    }
}

/// `is_random_header_image( $type )` (`any`, `default` or `uploaded`).
pub fn is_random_header_image(ctx: &Ctx, ty: &str) -> bool {
    let header_image_mod = get_theme_mod(ctx, "header_image", get_theme_support_arg(ctx, "custom-header", "default-image"));
    let m = to_php_string(&header_image_mod);
    if ty == "any" {
        m == "random-default-image" || m == "random-uploaded-image" || (!truthy(&header_image_mod) && !get_random_header_image(ctx).is_empty())
    } else {
        m == format!("random-{ty}-image") || (ty == "default" && !truthy(&header_image_mod) && !get_random_header_image(ctx).is_empty())
    }
}

/// `header_image()`.
pub fn header_image(ctx: &Ctx) {
    if let Some(image) = get_header_image(ctx).filter(|s| !s.is_empty()) {
        ctx.echo(&rf_formatting::esc_url(ctx, &image));
    }
}

/// `get_uploaded_header_images()`: attachment ID → header data.
pub fn get_uploaded_header_images(ctx: &Ctx) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    if !ctx.app.has_db() {
        return out;
    }
    let db = ctx.db();
    let sql = format!(
        "SELECT p.ID FROM {} p INNER JOIN {} m ON (p.ID = m.post_id) WHERE m.meta_key = '_wp_attachment_is_custom_header' AND m.meta_value = ? AND p.post_type = 'attachment' AND p.post_status = 'inherit' GROUP BY p.ID",
        db.posts(),
        db.postmeta()
    );
    let ids = db.get_col(&sql, (get_option_str(ctx, "stylesheet"),)).unwrap_or_default();
    for id in ids {
        let id: u64 = id.parse().unwrap_or(0);
        let url = rf_models::attachments::wp_get_attachment_url(ctx, id).ok().flatten().unwrap_or_default();
        let url = rf_formatting::sanitize_url(ctx, &url, None);
        let data = rf_models::attachments::wp_get_attachment_metadata(ctx, id, false).ok().flatten().unwrap_or_default();
        let mut h = Map::new();
        h.insert("attachment_id".into(), json!(id));
        h.insert("url".into(), json!(url));
        h.insert("thumbnail_url".into(), json!(url));
        h.insert("alt_text".into(), rf_models::meta::get_post_meta(ctx, id, "_wp_attachment_image_alt", true).unwrap_or(json!("")));
        h.insert("attachment_parent".into(), data.get("attachment_parent").cloned().unwrap_or(json!("")));
        if let Some(w) = data.get("width") {
            h.insert("width".into(), w.clone());
        }
        if let Some(hh) = data.get("height") {
            h.insert("height".into(), hh.clone());
        }
        out.insert(id.to_string(), Value::Object(h));
    }
    out
}

/// `get_custom_header()`.
pub fn get_custom_header(ctx: &Ctx) -> CustomHeader {
    let data: Value = if is_random_header_image(ctx, "any") {
        Value::Object(_get_random_header_data(ctx))
    } else {
        let mut data = get_theme_mod(ctx, "header_image_data", Value::Bool(false));
        if !truthy(&data) && current_theme_supports(ctx, "custom-header", &[json!("default-image")]) {
            let t = crate::dirs::get_template_directory_uri(ctx);
            let s = crate::dirs::get_stylesheet_directory_uri(ctx);
            let url = crate::sprintf::sprintf(&to_php_string(&get_theme_support_arg(ctx, "custom-header", "default-image")), &[&t, &s]);
            let mut d = Map::new();
            d.insert("url".into(), json!(url));
            d.insert("thumbnail_url".into(), json!(url));
            let defaults = ctx.st::<DefaultHeaders>().borrow().headers.clone();
            for default_header in defaults.values() {
                let u = crate::sprintf::sprintf(&default_header.get("url").map(to_php_string).unwrap_or_default(), &[&t, &s]);
                if u == url {
                    d = default_header.as_object().cloned().unwrap_or_default();
                    d.insert("url".into(), json!(u));
                    let tu = d.get("thumbnail_url").map(to_php_string).unwrap_or_default();
                    d.insert("thumbnail_url".into(), json!(crate::sprintf::sprintf(&tu, &[&t, &s])));
                    break;
                }
            }
            data = Value::Object(d);
        }
        data
    };
    let default = json!({
        "url": "", "thumbnail_url": "",
        "width": get_theme_support_arg(ctx, "custom-header", "width"),
        "height": get_theme_support_arg(ctx, "custom-header", "height"),
        "video": get_theme_support_arg(ctx, "custom-header", "video"),
    });
    let data = if data.is_object() || data.is_array() { data } else { Value::Object(Map::new()) };
    let mut header = rf_core::util::wp_parse_args(&data, &default).as_object().cloned().unwrap_or_default();
    let w = absint(header.get("width").unwrap_or(&Value::Null));
    let h = absint(header.get("height").unwrap_or(&Value::Null));
    header.insert("width".into(), json!(w));
    header.insert("height".into(), json!(h));
    header
}

/// `register_default_headers( $headers )`.
pub fn register_default_headers(ctx: &Ctx, headers: IndexMap<String, Value>) {
    let st = ctx.st::<DefaultHeaders>();
    let mut st = st.borrow_mut();
    for (k, v) in headers {
        // array_merge(): numeric keys are renumbered, string keys overwrite.
        if k.parse::<i64>().is_ok() {
            let n = st.headers.keys().filter(|k| k.parse::<i64>().is_ok()).count();
            st.headers.insert(n.to_string(), v);
        } else {
            st.headers.insert(k, v);
        }
    }
}

/// `unregister_default_headers( $header )` for one header name.
pub fn unregister_default_headers(ctx: &Ctx, header: &str) -> bool {
    ctx.st::<DefaultHeaders>().borrow_mut().headers.shift_remove(header).is_some()
}

/// `has_header_video()`.
pub fn has_header_video(ctx: &Ctx) -> bool {
    get_header_video_url(ctx).is_some_and(|s| !s.is_empty())
}

/// `get_header_video_url()` — `None` for `false`.
pub fn get_header_video_url(ctx: &Ctx) -> Option<String> {
    let id = absint(&get_theme_mod(ctx, "header_video", Value::Bool(false)));
    let url = if id > 0 {
        match rf_models::attachments::wp_get_attachment_url(ctx, id).ok().flatten() {
            Some(u) => json!(u),
            None => Value::Bool(false),
        }
    } else {
        get_theme_mod(ctx, "external_header_video", Value::Bool(false))
    };
    let url = apply_filters(ctx, "get_header_video_url", url, &[]);
    if id == 0 && !truthy(&url) {
        return None;
    }
    Some(rf_formatting::sanitize_url(ctx, &rf_core::links::set_url_scheme(ctx, &to_php_string(&url), None), None))
}

/// `the_header_video_url()`.
pub fn the_header_video_url(ctx: &Ctx) {
    if let Some(v) = get_header_video_url(ctx).filter(|s| !s.is_empty()) {
        ctx.echo(&rf_formatting::esc_url(ctx, &v));
    }
}

/// `get_header_video_settings()` (filter `header_video_settings`). The mime type comes from
/// `wp_check_filetype( $video_url, wp_get_mime_types() )`.
pub fn get_header_video_settings(ctx: &Ctx) -> Value {
    let header = get_custom_header(ctx);
    let video_url = get_header_video_url(ctx).unwrap_or_default();
    let mut mime = String::new();
    static YT: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^https?://(?:www\.)?(?:youtube\.com/watch|youtu\.be/)").unwrap());
    let video_type = rf_formatting::sanitize::wp_check_filetype(&video_url, &rf_formatting::sanitize::wp_get_mime_types(ctx)).1;
    if YT.is_match(&video_url) {
        mime = "video/x-youtube".into();
    } else if let Some(t) = video_type.filter(|t| !t.is_empty()) {
        mime = t;
    }
    let settings = json!({
        "mimeType": mime,
        "posterUrl": match get_header_image(ctx) { Some(s) => json!(s), None => Value::Bool(false) },
        "videoUrl": video_url,
        "width": absint(header.get("width").unwrap_or(&Value::Null)),
        "height": absint(header.get("height").unwrap_or(&Value::Null)),
        "minWidth": 900,
        "minHeight": 500,
        "l10n": {
            "pause": rf_l10n::__(ctx, "Pause", "default"),
            "play": rf_l10n::__(ctx, "Play", "default"),
            "pauseSpeak": rf_l10n::__(ctx, "Video is paused.", "default"),
            "playSpeak": rf_l10n::__(ctx, "Video is playing.", "default"),
        },
    });
    apply_filters(ctx, "header_video_settings", settings, &[])
}

/// `has_custom_header()`.
pub fn has_custom_header(ctx: &Ctx) -> bool {
    has_header_image(ctx) || (has_header_video(ctx) && is_header_video_active(ctx))
}

/// `is_header_video_active()`.
pub fn is_header_video_active(ctx: &Ctx) -> bool {
    if !truthy(&get_theme_support_arg(ctx, "custom-header", "video")) {
        return false;
    }
    let cb = to_php_string(&get_theme_support_arg(ctx, "custom-header", "video-active-callback"));
    let show_video = if cb.is_empty() || !crate::supports::is_callable(ctx, &cb) {
        Value::Bool(true)
    } else {
        crate::supports::call_named(ctx, &cb).unwrap_or(Value::Bool(true))
    };
    truthy(&apply_filters(ctx, "is_header_video_active", show_video, &[]))
}

/// `get_custom_header_markup()`.
pub fn get_custom_header_markup(ctx: &Ctx) -> String {
    if !has_custom_header(ctx) && !crate::slots::is_customize_preview(ctx) {
        return String::new();
    }
    format!("<div id=\"wp-custom-header\" class=\"wp-custom-header\">{}</div>", get_header_image_tag(ctx, &Map::new()))
}

/// `the_custom_header_markup()`.
pub fn the_custom_header_markup(ctx: &Ctx) {
    let custom_header = get_custom_header_markup(ctx);
    if custom_header.is_empty() {
        return;
    }
    ctx.echo(&custom_header);
    if is_header_video_active(ctx) && (has_header_video(ctx) || crate::slots::is_customize_preview(ctx)) {
        rf_assets::scripts::wp_enqueue_script(ctx, "wp-custom-header", "", &[], Value::Bool(false), Default::default());
        rf_assets::scripts::wp_localize_script(ctx, "wp-custom-header", "_wpCustomHeaderSettings", get_header_video_settings(ctx));
    }
}

// ---------------------------------------------------------------------------------------
// Custom background
// ---------------------------------------------------------------------------------------

/// `get_background_image()` (`false` when unset and the theme has no default).
pub fn get_background_image(ctx: &Ctx) -> Value {
    get_theme_mod(ctx, "background_image", get_theme_support_arg(ctx, "custom-background", "default-image"))
}

/// `background_image()`.
pub fn background_image(ctx: &Ctx) {
    ctx.echo(&to_php_string(&get_background_image(ctx)));
}

/// `get_background_color()` (`false` when unset and the theme has no default).
pub fn get_background_color(ctx: &Ctx) -> Value {
    get_theme_mod(ctx, "background_color", get_theme_support_arg(ctx, "custom-background", "default-color"))
}

/// `background_color()`.
pub fn background_color(ctx: &Ctx) {
    ctx.echo(&to_php_string(&get_background_color(ctx)));
}

/// `_custom_background_cb()`: the custom background `<style>` (echoed).
pub fn _custom_background_cb(ctx: &Ctx) {
    // $background is the saved custom image, or the default image.
    let background = rf_core::links::set_url_scheme(ctx, &to_php_string(&get_background_image(ctx)), None);
    // $color is the saved custom color. A default has to be specified in style.css. It will
    // not be printed here.
    let mut color = to_php_string(&get_background_color(ctx));
    if to_php_string(&get_theme_support_arg(ctx, "custom-background", "default-color")) == color {
        color = String::new();
    }
    if background.is_empty() && color.is_empty() {
        if crate::slots::is_customize_preview(ctx) {
            ctx.echo("<style id=\"custom-background-css\"></style>");
        }
        return;
    }
    let mut style = if color.is_empty() {
        String::new()
    } else {
        format!("background-color: {};", rf_formatting::sanitize::maybe_hash_hex_color(&color))
    };
    if !background.is_empty() {
        let image = format!(" background-image: url(\"{}\");", rf_formatting::sanitize_url(ctx, &background, None));
        let mod_or = |name: &str, default_key: &str| to_php_string(&get_theme_mod(ctx, name, get_theme_support_arg(ctx, "custom-background", default_key)));
        let mut position_x = mod_or("background_position_x", "default-position-x");
        let mut position_y = mod_or("background_position_y", "default-position-y");
        if !["left", "center", "right"].contains(&position_x.as_str()) {
            position_x = "left".into();
        }
        if !["top", "center", "bottom"].contains(&position_y.as_str()) {
            position_y = "top".into();
        }
        let position = format!(" background-position: {position_x} {position_y};");
        let mut size = mod_or("background_size", "default-size");
        if !["auto", "contain", "cover"].contains(&size.as_str()) {
            size = "auto".into();
        }
        let size = format!(" background-size: {size};");
        let mut repeat = mod_or("background_repeat", "default-repeat");
        if !["repeat-x", "repeat-y", "repeat", "no-repeat"].contains(&repeat.as_str()) {
            repeat = "repeat".into();
        }
        let repeat = format!(" background-repeat: {repeat};");
        let mut attachment = mod_or("background_attachment", "default-attachment");
        if attachment != "fixed" {
            attachment = "scroll".into();
        }
        let attachment = format!(" background-attachment: {attachment};");
        style.push_str(&image);
        style.push_str(&position);
        style.push_str(&size);
        style.push_str(&repeat);
        style.push_str(&attachment);
    }
    let mut processor = rf_html::TagProcessor::new("<style id=\"custom-background-css\"></style>");
    processor.next_tag(());
    let style_tag_content = format!("body.custom-background {{ {} }}", style.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']));
    processor.set_modifiable_text(&format!("\n{style_tag_content}\n"));
    ctx.echo(&format!("{}\n", processor.get_updated_html()));
}

// ---------------------------------------------------------------------------------------
// Custom CSS
// ---------------------------------------------------------------------------------------

/// `wp_custom_css_cb()` (on `wp_head`, priority 101).
pub fn wp_custom_css_cb(ctx: &Ctx) {
    let styles = wp_get_custom_css(ctx, "");
    if styles.is_empty() && !crate::slots::is_customize_preview(ctx) {
        return;
    }
    let mut processor = rf_html::TagProcessor::new("<style></style>");
    processor.next_tag(());
    processor.set_attribute("id", "wp-custom-css");
    processor.set_modifiable_text(&format!("\n{styles}\n"));
    ctx.echo(&format!("{}\n", processor.get_updated_html()));
}

fn query_custom_css_post(ctx: &Ctx, stylesheet: &str) -> Option<rf_models::Post> {
    let db = ctx.db();
    let name = rf_formatting::sanitize::sanitize_title(ctx, stylesheet, "", "save");
    let stati = rf_models::post_types::get_post_stati(ctx, &json!({}), "and");
    if stati.is_empty() {
        return None;
    }
    let sql = format!(
        "SELECT ID FROM {} WHERE post_name = ? AND post_type = 'custom_css' AND post_status IN ({}) ORDER BY post_date DESC LIMIT 1",
        db.posts(),
        stati.iter().map(|s| format!("'{}'", s.replace('\'', "''"))).collect::<Vec<_>>().join(",")
    );
    let id: u64 = db.get_var(&sql, (name,)).ok().flatten()?.parse().ok()?;
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

fn url_scheme(url: &str) -> Option<&str> {
    url.split_once("://").map(|(s, _)| s).filter(|s| !s.is_empty() && !s.contains(['/', '?', '#']))
}

fn url_host(url: &str) -> Option<&str> {
    let rest = url.split_once("//").map(|(_, r)| r)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if host_port.starts_with('[') { host_port.split_inclusive(']').next().unwrap_or("") } else { host_port.split(':').next().unwrap_or("") };
    (!host.is_empty()).then_some(host)
}

/// `wp_is_using_https()` (https-detection.php).
pub fn wp_is_using_https(ctx: &Ctx) -> bool {
    if url_scheme(&rf_core::links::home_url(ctx, "")) != Some("https") {
        return false;
    }
    // Use direct option access for 'siteurl' and manually run the 'site_url' filter
    // because `site_url()` will adjust the scheme based on what the current request is using.
    let site_url = rf_core::hooks::apply_filters_str(ctx, "site_url", get_option_str(ctx, "siteurl"), &[json!(""), Value::Null, Value::Null]);
    url_scheme(&site_url) == Some("https")
}

/// `wp_should_replace_insecure_home_url()` (https-migration.php).
pub fn wp_should_replace_insecure_home_url(ctx: &Ctx) -> bool {
    let v = wp_is_using_https(ctx)
        && truthy(&get_option(ctx, "https_migration_required"))
        && url_host(&rf_core::links::home_url(ctx, "")) == url_host(&rf_core::links::site_url(ctx, ""));
    rf_core::hooks::apply_filters_bool(ctx, "wp_should_replace_insecure_home_url", v, &[])
}

/// `wp_replace_insecure_home_url( $content )` (https-migration.php; on `wp_get_custom_css`).
pub fn wp_replace_insecure_home_url(ctx: &Ctx, content: &str) -> String {
    if !wp_should_replace_insecure_home_url(ctx) {
        return content.to_string();
    }
    let https_url = rf_core::links::home_url_scheme(ctx, "", Some("https"));
    let http_url = https_url.replace("https://", "http://");
    // Also replace potentially escaped URL.
    let escaped_https_url = https_url.replace('/', "\\/");
    let escaped_http_url = http_url.replace('/', "\\/");
    // str_replace() with arrays: each pair is applied to the result of the previous one.
    content.replace(&http_url, &https_url).replace(&escaped_http_url, &escaped_https_url)
}

/// `wp_get_custom_css_post( $stylesheet )`.
pub fn wp_get_custom_css_post(ctx: &Ctx, stylesheet: &str) -> Option<rf_models::Post> {
    if !ctx.app.has_db() {
        return None;
    }
    let stylesheet = if stylesheet.is_empty() { crate::dirs::get_stylesheet(ctx) } else { stylesheet.to_string() };
    if crate::dirs::get_stylesheet(ctx) == stylesheet {
        let post_id = value_intval(&get_theme_mod(ctx, "custom_css_post_id", Value::Bool(false)));
        let mut post = None;
        if post_id > 0 {
            post = rf_models::posts::get_post(ctx, post_id as u64).ok().flatten();
        }
        // `-1` indicates no post exists; no query necessary.
        if post.is_none() && post_id != -1 {
            post = query_custom_css_post(ctx, &stylesheet);
            // Cache the lookup. See wp_update_custom_css_post().
            let _ = set_theme_mod(ctx, "custom_css_post_id", json!(post.as_ref().map(|p| p.id as i64).unwrap_or(-1)));
        }
        post
    } else {
        query_custom_css_post(ctx, &stylesheet)
    }
}

/// `wp_get_custom_css( $stylesheet )` (filter `wp_get_custom_css`).
pub fn wp_get_custom_css(ctx: &Ctx, stylesheet: &str) -> String {
    let stylesheet = if stylesheet.is_empty() { crate::dirs::get_stylesheet(ctx) } else { stylesheet.to_string() };
    let css = wp_get_custom_css_post(ctx, &stylesheet).map(|p| p.post_content).unwrap_or_default();
    rf_core::hooks::apply_filters_str(ctx, "wp_get_custom_css", css, &[json!(stylesheet)])
}

/// `wp_update_custom_css_post( $css, $args )`: stores the Additional CSS of a theme
/// (`args`: `preprocessed`, `stylesheet`; filter `update_custom_css_data`). Returns the post.
pub fn wp_update_custom_css_post(ctx: &Ctx, css: &str, args: &Value) -> RfResult<Result<rf_models::Post, rf_core::WpError>> {
    let args = rf_core::util::wp_parse_args(args, &json!({"preprocessed": "", "stylesheet": crate::dirs::get_stylesheet(ctx)}));
    let stylesheet = args.get("stylesheet").map(to_php_string).unwrap_or_default();
    let data = json!({"css": css, "preprocessed": args.get("preprocessed").cloned().unwrap_or(json!(""))});
    let mut filter_args = args.as_object().cloned().unwrap_or_default();
    filter_args.insert("css".into(), json!(css));
    let data = apply_filters(ctx, "update_custom_css_data", data, &[Value::Object(filter_args)]);
    let mut post_data = json!({
        "post_title": stylesheet,
        "post_name": rf_formatting::sanitize::sanitize_title(ctx, &stylesheet, "", "save"),
        "post_type": "custom_css",
        "post_status": "publish",
        "post_content": data.get("css").map(to_php_string).unwrap_or_default(),
        "post_content_filtered": data.get("preprocessed").map(to_php_string).unwrap_or_default(),
    });
    // Update post if it already exists, otherwise create a new one.
    let r = match wp_get_custom_css_post(ctx, &stylesheet) {
        Some(post) => {
            post_data["ID"] = json!(post.id);
            rf_models::posts::insert::wp_update_post(ctx, &post_data, true)?
        }
        None => {
            let r = rf_models::posts::insert::wp_insert_post(ctx, &post_data, true)?;
            if let Ok(id) = r {
                if crate::dirs::get_stylesheet(ctx) == stylesheet {
                    set_theme_mod(ctx, "custom_css_post_id", json!(id))?;
                }
                // Trigger creation of a revision. This should be removed once #30854 is resolved.
                if let Ok((_, 0)) = rf_models::revisions::wp_get_latest_revision_id_and_total_count(ctx, id)? {
                    rf_models::revisions::wp_save_post_revision(ctx, id)?;
                }
            }
            r
        }
    };
    Ok(match r {
        Ok(id) => rf_models::posts::get_post(ctx, id)?.ok_or_else(|| rf_core::WpError::new("invalid_post", "Invalid post ID.")),
        Err(e) => Err(e),
    })
}

// ---------------------------------------------------------------------------------------
// Editor styles
// ---------------------------------------------------------------------------------------

/// `$editor_styles` (per request).
#[derive(Debug, Clone, Default)]
pub struct EditorStyles(pub Vec<String>);

/// `add_editor_style( $stylesheet )` (one or more stylesheets relative to the theme).
pub fn add_editor_style(ctx: &Ctx, stylesheets: &[&str]) {
    crate::supports::add_theme_support(ctx, "editor-style", vec![]);
    let mut list: Vec<String> = stylesheets.iter().map(|s| s.to_string()).collect();
    if list.is_empty() {
        list.push("editor-style.css".into());
    }
    if rf_l10n::is_rtl(ctx) {
        let rtl = list[0].replace(".css", "-rtl.css");
        list.push(rtl);
    }
    ctx.st::<EditorStyles>().borrow_mut().0.extend(list);
}

/// `remove_editor_styles()`.
pub fn remove_editor_styles(ctx: &Ctx) -> bool {
    if !current_theme_supports(ctx, "editor-style", &[]) {
        return false;
    }
    crate::supports::_remove_theme_support(ctx, "editor-style");
    if ctx.is_admin() {
        ctx.st::<EditorStyles>().borrow_mut().0.clear();
    }
    true
}

/// The raw `$editor_styles` list.
pub fn editor_styles(ctx: &Ctx) -> Vec<String> {
    ctx.st::<EditorStyles>().borrow().0.clone()
}

/// `get_editor_stylesheets()` (filter `editor_stylesheets`).
pub fn get_editor_stylesheets(ctx: &Ctx) -> Vec<String> {
    let mut stylesheets: Vec<String> = Vec::new();
    let raw = editor_styles(ctx);
    if !raw.is_empty() {
        let mut editor_styles: Vec<String> = Vec::new();
        for s in raw.into_iter().filter(|s| !s.is_empty() && s != "0") {
            if !editor_styles.contains(&s) {
                editor_styles.push(s);
            }
        }
        let style_uri = crate::dirs::get_stylesheet_directory_uri(ctx);
        let style_dir = crate::dirs::get_stylesheet_directory(ctx);
        static EXT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(https?:)?//").unwrap());
        editor_styles.retain(|file| {
            if EXT.is_match(file) {
                stylesheets.push(rf_formatting::sanitize_url(ctx, file, None));
                false
            } else {
                true
            }
        });
        // Look in a parent theme first, that way child theme CSS overrides.
        if crate::dirs::is_child_theme(ctx) {
            let template_uri = crate::dirs::get_template_directory_uri(ctx);
            let template_dir = crate::dirs::get_template_directory(ctx);
            for file in &editor_styles {
                if crate::util::file_exists(&format!("{template_dir}/{file}")) {
                    stylesheets.push(format!("{template_uri}/{file}"));
                }
            }
        }
        for file in &editor_styles {
            if crate::util::file_exists(&format!("{style_dir}/{file}")) {
                stylesheets.push(format!("{style_uri}/{file}"));
            }
        }
    }
    let v = apply_filters(ctx, "editor_stylesheets", json!(stylesheets), &[]);
    crate::theme::values_of(&v).iter().map(to_php_string).collect()
}

// ---------------------------------------------------------------------------------------
// Custom logo (general-template.php)
// ---------------------------------------------------------------------------------------

/// `has_custom_logo()` (single site).
pub fn has_custom_logo(ctx: &Ctx) -> bool {
    let id = value_intval(&get_theme_mod(ctx, "custom_logo", Value::Bool(false)));
    id > 0 && rf_models::attachments::wp_attachment_is_image(ctx, id as u64).unwrap_or(false)
}

fn is_numeric(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(s) => {
            let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']).trim_end_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
            !t.is_empty() && t.parse::<f64>().is_ok_and(f64::is_finite) && !t.contains(['x', 'X', '_']) && !t.eq_ignore_ascii_case("inf") && !t.eq_ignore_ascii_case("nan")
        }
        _ => false,
    }
}

/// `wp_get_attachment_image( $id, $size, $icon, $attr )` via the slot; the fallback ports
/// the core function (loading optimization via
/// [`crate::slots::wp_get_loading_optimization_attributes`], `srcset`/`sizes` from the
/// image slots).
pub fn wp_get_attachment_image(ctx: &Ctx, attachment_id: u64, size: &str, icon: bool, attr: &Map<String, Value>) -> String {
    if let Some(f) = crate::slots::slots(ctx).attachment_image {
        return f(ctx, attachment_id, size, icon, attr);
    }
    let size_v = rf_models::attachments::ImageSize::Named(size.to_string());
    let image = if icon {
        rf_models::attachments::wp_get_attachment_image_src_icon(ctx, attachment_id, &size_v, true)
    } else {
        rf_models::attachments::wp_get_attachment_image_src(ctx, attachment_id, &size_v)
    };
    let mut html = String::new();
    let mut final_attr = Map::new();
    if let Ok(Some((src, width, height, _))) = image {
        let alt = rf_models::meta::get_post_meta_str(ctx, attachment_id, "_wp_attachment_image_alt").unwrap_or_default();
        let alt = crate::util::strip_tags(&alt).trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_string();
        let default_attr = json!({"src": src, "class": format!("attachment-{size} size-{size}"), "alt": alt});
        let context = rf_core::hooks::apply_filters_str(ctx, "wp_get_attachment_image_context", "wp_get_attachment_image", &[]);
        let mut a = rf_core::util::wp_parse_args(&Value::Object(attr.clone()), &default_attr).as_object().cloned().unwrap_or_default();
        if !a.get("width").is_some_and(is_numeric) {
            a.insert("width".into(), json!(width));
        }
        if !a.get("height").is_some_and(is_numeric) {
            a.insert("height".into(), json!(height));
        }
        for (k, v) in loading_optimization_attributes(ctx, "img", &a, &context) {
            a.insert(k, v);
        }
        if !a.get("decoding").is_some_and(|d| ["async", "sync", "auto"].contains(&to_php_string(d).as_str())) {
            a.shift_remove("decoding");
        }
        for k in ["loading", "fetchpriority"] {
            // isset( $attr[ $k ] ) && ! $attr[ $k ]
            if a.get(k).is_some_and(|v| !v.is_null() && !truthy(v)) {
                a.shift_remove(k);
            }
        }
        if !a.get("srcset").is_some_and(truthy)
            && let Ok(Some(meta)) = rf_models::attachments::wp_get_attachment_metadata(ctx, attachment_id, false)
        {
            let s = crate::slots::slots(ctx);
            let size_array = [width.max(0) as u64, height.max(0) as u64];
            let meta = Value::Object(meta);
            let srcset = s.image_srcset.as_ref().and_then(|f| f(ctx, size_array, &src, &meta, attachment_id)).filter(|s| !s.is_empty());
            let sizes = s.image_sizes.as_ref().and_then(|f| f(ctx, size_array, &src, &meta, attachment_id)).filter(|s| !s.is_empty());
            if let Some(srcset) = srcset
                && (sizes.is_some() || a.get("sizes").is_some_and(truthy))
            {
                a.insert("srcset".into(), json!(srcset));
                if !a.get("sizes").is_some_and(truthy) {
                    a.insert("sizes".into(), json!(sizes.unwrap_or_default()));
                }
            }
        }
        let add_auto_sizes = rf_core::hooks::apply_filters_bool(ctx, "wp_img_tag_add_auto_sizes", true, &[]);
        if add_auto_sizes
            && a.get("loading") == Some(&json!("lazy"))
            && let Some(sizes) = a.get("sizes").map(to_php_string)
        {
            let first = sizes.split(',').next().unwrap_or("").trim().to_ascii_lowercase();
            if first != "auto" {
                a.insert("sizes".into(), json!(format!("auto, {sizes}")));
            }
        }
        let post = rf_models::posts::get_post(ctx, attachment_id).ok().flatten();
        let post_v = post.map(|p| json!(p.id)).unwrap_or(Value::Null);
        let a = apply_filters(ctx, "wp_get_attachment_image_attributes", Value::Object(a), &[post_v, json!(size)]);
        let mut a = a.as_object().cloned().unwrap_or_default();
        let (mut w, mut h) = (width, height);
        if let Some(v) = a.get("width").filter(|v| is_numeric(v)) {
            w = absint(v) as i64;
        }
        if let Some(v) = a.get("height").filter(|v| is_numeric(v)) {
            h = absint(v) as i64;
        }
        a.shift_remove("width");
        a.shift_remove("height");
        let mut hw = String::new();
        if w > 0 {
            hw.push_str(&format!("width=\"{w}\" "));
        }
        if h > 0 {
            hw.push_str(&format!("height=\"{h}\" "));
        }
        html = format!("<img {hw}").trim_end().to_string();
        for (name, value) in &a {
            let ev = rf_formatting::esc_attr(ctx, &to_php_string(value));
            html.push_str(&format!(" {name}=\"{ev}\""));
            final_attr.insert(name.clone(), json!(ev));
        }
        html.push_str(" />");
    }
    rf_core::hooks::apply_filters_str(
        ctx,
        "wp_get_attachment_image",
        html,
        &[json!(attachment_id), json!(size), json!(icon), Value::Object(final_attr)],
    )
}

/// `get_custom_logo()` (single site; `$blog_id` is passed to the filters).
pub fn get_custom_logo(ctx: &Ctx, blog_id: u64) -> String {
    let mut html = String::new();
    if has_custom_logo(ctx) {
        let custom_logo_id = get_theme_mod(ctx, "custom_logo", Value::Bool(false));
        let mut attr = Map::new();
        attr.insert("class".into(), json!("custom-logo"));
        attr.insert("loading".into(), Value::Bool(false));
        let unlink_homepage_logo = truthy(&get_theme_support_arg(ctx, "custom-logo", "unlink-homepage-logo"));
        let q = crate::slots::query_facts(ctx);
        if unlink_homepage_logo && q.is_front_page && !q.is_paged {
            // If on the home page, set the logo alt attribute to an empty string, as the
            // image is decorative and doesn't need its purpose to be described.
            attr.insert("alt".into(), json!(""));
        } else {
            // If the logo alt attribute is empty, get the site title and explicitly pass it
            // to the attributes used by wp_get_attachment_image().
            let alt = rf_models::meta::get_post_meta(ctx, value_intval(&custom_logo_id) as u64, "_wp_attachment_image_alt", true).unwrap_or(Value::Null);
            if !truthy(&alt) {
                attr.insert("alt".into(), json!(crate::slots::bloginfo_name_display(ctx)));
            }
        }
        let attr = apply_filters(ctx, "get_custom_logo_image_attributes", Value::Object(attr), &[custom_logo_id.clone(), json!(blog_id)]);
        let attr = attr.as_object().cloned().unwrap_or_default();
        // If the alt attribute is not empty, there's no need to explicitly pass it because
        // wp_get_attachment_image() already adds the alt attribute.
        let image = wp_get_attachment_image(ctx, value_intval(&custom_logo_id) as u64, "full", false, &attr);
        if !image.is_empty() {
            if unlink_homepage_logo && q.is_front_page && !q.is_paged {
                html = format!("<span class=\"custom-logo-link\">{image}</span>");
            } else {
                let page_for_posts = value_intval(&get_option(ctx, "page_for_posts"));
                let aria_current = if !q.is_paged && (q.is_front_page || (q.is_home && page_for_posts != q.queried_object_id as i64)) {
                    " aria-current=\"page\""
                } else {
                    ""
                };
                html = format!(
                    "<a href=\"{}\" class=\"custom-logo-link\" rel=\"home\"{aria_current}>{image}</a>",
                    rf_formatting::esc_url(ctx, &rf_core::links::home_url(ctx, "/"))
                );
            }
        }
    } else if crate::slots::is_customize_preview(ctx) {
        html = format!(
            "<a href=\"{}\" class=\"custom-logo-link\" style=\"display:none;\"><img class=\"custom-logo\" alt=\"\" /></a>",
            rf_formatting::esc_url(ctx, &rf_core::links::home_url(ctx, "/"))
        );
    }
    rf_core::hooks::apply_filters_str(ctx, "get_custom_logo", html, &[json!(blog_id)])
}

/// `the_custom_logo()`.
pub fn the_custom_logo(ctx: &Ctx, blog_id: u64) {
    ctx.echo(&get_custom_logo(ctx, blog_id));
}

/// `_delete_attachment_theme_mod( $id )` (on `delete_attachment`).
pub fn _delete_attachment_theme_mod(ctx: &Ctx, id: u64) -> RfResult<()> {
    let attachment_image = rf_models::attachments::wp_get_attachment_url(ctx, id)?;
    let header_image = get_header_image(ctx);
    let background_image = to_php_string(&get_background_image(ctx));
    let custom_logo_id = value_intval(&get_theme_mod(ctx, "custom_logo", Value::Bool(false)));
    let site_logo_id = value_intval(&get_option(ctx, "site_logo"));
    if custom_logo_id != 0 && custom_logo_id == id as i64 {
        remove_theme_mod(ctx, "custom_logo")?;
        remove_theme_mod(ctx, "header_text")?;
    }
    if site_logo_id != 0 && site_logo_id == id as i64 {
        delete_option(ctx, "site_logo")?;
    }
    if let Some(h) = header_image.filter(|h| !h.is_empty())
        && Some(&h) == attachment_image.as_ref()
    {
        remove_theme_mod(ctx, "header_image")?;
        remove_theme_mod(ctx, "header_image_data")?;
    }
    if !background_image.is_empty() && Some(&background_image) == attachment_image.as_ref() {
        remove_theme_mod(ctx, "background_image")?;
    }
    Ok(())
}

/// `wp_customize_url( $stylesheet )`.
pub fn wp_customize_url(ctx: &Ctx, stylesheet: &str) -> String {
    let mut url = rf_core::links::admin_url(ctx, "customize.php");
    if !stylesheet.is_empty() {
        let enc = rf_core::util::urlencode(stylesheet);
        url = format!("{url}{}theme={enc}", if url.contains('?') { "&" } else { "?" });
    }
    rf_formatting::esc_url(ctx, &url)
}
