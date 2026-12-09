//! Port of `WP_Font_Face_Resolver` (wp-includes/fonts/class-wp-font-face-resolver.php),
//! `WP_Font_Face` (wp-includes/fonts/class-wp-font-face.php) and the printing functions of
//! wp-includes/fonts.php.

use crate::arr::{aget, entries, is_arr, php_empty, to_str, values, wp_array_get_ref};
use crate::global_styles::GlobalContext;
use crate::theme_env::get_theme_file_uri;
use crate::util::wp_to_kebab_case;
use rf_core::{Ctx, Map, Value, json};

/// A font face as produced by the resolver (kebab-cased keys, `src` as a list of URLs).
pub type FontFace = Map<String, Value>;

/// `WP_Font_Face_Resolver::get_fonts_from_theme_json()`.
pub fn get_fonts_from_theme_json(ctx: &Ctx) -> Vec<Vec<FontFace>> {
    let settings = crate::global_styles::wp_get_global_settings_rc(ctx, &GlobalContext::default());
    if wp_array_get_ref(&settings, &["typography", "fontFamilies"]).is_none_or(php_empty) {
        return Vec::new();
    }
    parse_settings(ctx, &settings)
}

/// `WP_Font_Face_Resolver::get_fonts_from_style_variations()`.
pub fn get_fonts_from_style_variations(ctx: &Ctx) -> Vec<Vec<FontFace>> {
    let variations = crate::resolver::get_style_variations(ctx, "theme");
    let mut fonts = Vec::new();
    for variation in &variations {
        if let Some(theme) = wp_array_get_ref(
            variation,
            &["settings", "typography", "fontFamilies", "theme"],
        )
        .filter(|v| !php_empty(v))
        {
            fonts.extend(values(theme).into_iter().cloned());
        }
    }
    if variations.is_empty() {
        return Vec::new();
    }
    let settings = json!({"typography": {"fontFamilies": {"theme": fonts}}});
    parse_settings(ctx, &settings)
}

/// `WP_Font_Face_Resolver::parse_settings( $settings )`.
fn parse_settings(ctx: &Ctx, settings: &Value) -> Vec<Vec<FontFace>> {
    let mut fonts = Vec::new();
    let Some(families) = wp_array_get_ref(settings, &["typography", "fontFamilies"]) else {
        return fonts;
    };
    for font_families in values(families) {
        for definition in values(font_families) {
            let Some(font_face) = aget(definition, "fontFace").filter(|v| !php_empty(v)) else {
                continue;
            };
            let Some(family) = aget(definition, "fontFamily").filter(|v| !php_empty(v)) else {
                continue;
            };
            let name = maybe_parse_name_from_comma_separated_list(&to_str(family));
            if name.is_empty() || name == "0" {
                continue;
            }
            fonts.push(convert_font_face_properties(ctx, font_face, &name));
        }
    }
    fonts
}

/// `WP_Font_Face_Resolver::maybe_parse_name_from_comma_separated_list( $font_family )`.
fn maybe_parse_name_from_comma_separated_list(font_family: &str) -> String {
    let first = font_family.split(',').next().unwrap_or("");
    first.trim_matches(|c| c == '"' || c == '\'').to_string()
}

/// `WP_Font_Face_Resolver::convert_font_face_properties()`.
fn convert_font_face_properties(ctx: &Ctx, definitions: &Value, family: &str) -> Vec<FontFace> {
    let mut out = Vec::new();
    for ff in values(definitions) {
        let mut face: Map<String, Value> = match ff {
            Value::Object(m) => m.clone(),
            Value::Array(a) => a
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            _ => Map::new(),
        };
        face.insert("font-family".into(), Value::String(family.to_string()));
        if let Some(src) = face.get("src").filter(|v| !php_empty(v)).cloned() {
            let list: Vec<Value> = if is_arr(&src) {
                values(&src).into_iter().cloned().collect()
            } else {
                vec![src]
            };
            let resolved = list
                .into_iter()
                .map(|u| match &u {
                    Value::String(s) if s.starts_with("file:./") => {
                        Value::String(get_theme_file_uri(ctx, &s.replace("file:./", "")))
                    }
                    _ => u,
                })
                .collect();
            face.insert("src".into(), Value::Array(resolved));
        }
        out.push(to_kebab_case(face));
    }
    out
}

/// `WP_Font_Face_Resolver::to_kebab_case( $data )`.
fn to_kebab_case(data: FontFace) -> FontFace {
    let mut out = data.clone();
    for (key, value) in data {
        let kebab = wp_to_kebab_case(&key);
        out.insert(kebab.clone(), value);
        if kebab != key {
            out.shift_remove(&key);
        }
    }
    out
}

const DEFAULTS: &[(&str, &str)] = &[
    ("font-family", ""),
    ("font-style", "normal"),
    ("font-weight", "400"),
    ("font-display", "fallback"),
];
const VALID_PROPERTIES: &[&str] = &[
    "ascent-override",
    "descent-override",
    "font-display",
    "font-family",
    "font-stretch",
    "font-style",
    "font-weight",
    "font-variant",
    "font-feature-settings",
    "font-variation-settings",
    "line-gap-override",
    "size-adjust",
    "src",
    "unicode-range",
];
const VALID_FONT_DISPLAY: &[&str] = &["auto", "block", "fallback", "swap", "optional"];

/// `WP_Font_Face::validate_font_face_declarations( $font_face )`.
fn validate_font_face_declarations(face: &FontFace) -> Option<FontFace> {
    // wp_parse_args( $font_face, $defaults ).
    let mut f = Map::new();
    for (k, v) in DEFAULTS {
        f.insert(
            (*k).to_string(),
            face.get(*k)
                .cloned()
                .unwrap_or(Value::String((*v).to_string())),
        );
    }
    for (k, v) in face {
        if !f.contains_key(k) {
            f.insert(k.clone(), v.clone());
        }
    }
    let family_ok =
        matches!(f.get("font-family"), Some(Value::String(s)) if !s.is_empty() && s != "0");
    if !family_ok {
        tracing::warn!("Font font-family must be a non-empty string.");
        return None;
    }
    let src = f.get("src").cloned().unwrap_or(Value::Null);
    if php_empty(&src) || !(src.is_string() || is_arr(&src)) {
        tracing::warn!("Font src must be a non-empty string or an array of strings.");
        return None;
    }
    let srcs: Vec<Value> = if is_arr(&src) {
        values(&src).into_iter().cloned().collect()
    } else {
        vec![src]
    };
    if srcs.iter().any(|s| php_empty(s) || !s.is_string()) {
        tracing::warn!("Each font src must be a non-empty string.");
        return None;
    }
    let weight_ok = match f.get("font-weight") {
        Some(Value::String(_)) => true,
        Some(Value::Number(n)) => n.is_i64() || n.is_u64(),
        _ => false,
    };
    if !weight_ok {
        tracing::warn!("Font font-weight must be a properly formatted string or integer.");
        return None;
    }
    let display_ok = matches!(f.get("font-display"), Some(Value::String(s)) if VALID_FONT_DISPLAY.contains(&s.as_str()));
    if !display_ok {
        f.insert("font-display".into(), json!("fallback"));
    }
    f.retain(|k, _| VALID_PROPERTIES.contains(&k.as_str()));
    Some(f)
}

/// `pathinfo( $url, PATHINFO_EXTENSION )`.
fn path_extension(url: &str) -> String {
    let base = url.rsplit('/').next().unwrap_or(url);
    match base.rfind('.') {
        Some(i) => base[i + 1..].to_string(),
        None => String::new(),
    }
}

/// `WP_Font_Face::order_src( $font_face )` + `compile_src()`.
fn compile_ordered_src(src: &Value) -> String {
    let list: Vec<String> = if is_arr(src) {
        values(src).into_iter().map(to_str).collect()
    } else {
        vec![to_str(src)]
    };
    let mut ordered: Vec<(String, String)> = Vec::new();
    let mut by_format: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for url in list {
        if crate::util::php_trim(&url).starts_with("data:") {
            ordered.push((url, "data".into()));
            continue;
        }
        by_format.insert(path_extension(&url), url);
    }
    for (ext, format) in [
        ("woff2", "woff2"),
        ("woff", "woff"),
        ("ttf", "truetype"),
        ("eot", "embedded-opentype"),
        ("otf", "opentype"),
    ] {
        if let Some(u) = by_format.get(ext).filter(|u| !u.is_empty() && *u != "0") {
            ordered.push((u.clone(), format.into()));
        }
    }
    let mut out = String::new();
    for (url, format) in ordered {
        if format == "data" {
            out.push_str(&format!(", url({url})"));
        } else {
            out.push_str(&format!(", url('{url}') format('{format}')"));
        }
    }
    out.trim_start_matches([',', ' ']).to_string()
}

/// `WP_Font_Face::build_font_face_css( $font_face )`.
fn build_font_face_css(face: &FontFace) -> String {
    let mut css = String::new();
    for (key, value) in face {
        let value = if key == "font-family" {
            let s = to_str(value);
            if s.contains(' ') && !s.contains('"') && !s.contains('\'') {
                Value::String(format!("\"{s}\""))
            } else {
                value.clone()
            }
        } else if key == "src" {
            Value::String(compile_ordered_src(value))
        } else if key == "font-variation-settings" && is_arr(value) {
            Value::String(
                entries(value)
                    .into_iter()
                    .map(|(k, v)| format!("{k} {}", to_str(v)))
                    .collect::<String>(),
            )
        } else {
            value.clone()
        };
        if !php_empty(&value) {
            css.push_str(&format!("{key}:{};", to_str(&value)));
        }
    }
    css
}

/// `WP_Font_Face::generate_and_print( $fonts )`, returning the printed HTML.
pub fn generate_and_print(fonts: &[Vec<FontFace>]) -> String {
    let validated: Vec<FontFace> = fonts
        .iter()
        .flatten()
        .filter_map(validate_font_face_declarations)
        .collect();
    if validated.is_empty() {
        return String::new();
    }
    let css = validated
        .iter()
        .map(|f| format!("@font-face{{{}}}", build_font_face_css(f)))
        .collect::<Vec<_>>()
        .join("\n");
    let css = crate::util::wp_strip_all_tags(&css, false);
    if css.is_empty() || css == "0" {
        return String::new();
    }
    format!("<style class=\"wp-fonts-local\">\n{css}\n</style>\n")
}

/// `wp_print_font_faces( $fonts )`, returning the printed HTML (empty fonts: theme.json fonts).
pub fn wp_print_font_faces(ctx: &Ctx, fonts: Option<&[Vec<FontFace>]>) -> String {
    let owned;
    let fonts = match fonts.filter(|f| !f.is_empty()) {
        Some(f) => f,
        None => {
            owned = get_fonts_from_theme_json(ctx);
            &owned
        }
    };
    if fonts.is_empty() {
        return String::new();
    }
    generate_and_print(fonts)
}

/// `wp_print_font_faces_from_style_variations()`, returning the printed HTML.
pub fn wp_print_font_faces_from_style_variations(ctx: &Ctx) -> String {
    let fonts = get_fonts_from_style_variations(ctx);
    if fonts.is_empty() {
        return String::new();
    }
    wp_print_font_faces(ctx, Some(&fonts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_face_css() {
        let mut f = Map::new();
        f.insert("src".into(), json!(["http://x/a.ttf", "http://x/a.woff2"]));
        f.insert("font-family".into(), json!("Fira Code"));
        f.insert("font-weight".into(), json!("300 700"));
        let html = generate_and_print(&[vec![f]]);
        assert_eq!(
            html,
            "<style class=\"wp-fonts-local\">\n@font-face{font-family:\"Fira Code\";font-style:normal;font-weight:300 700;font-display:fallback;src:url('http://x/a.woff2') format('woff2'), url('http://x/a.ttf') format('truetype');}\n</style>\n"
        );
        assert_eq!(
            maybe_parse_name_from_comma_separated_list("\"Manrope\", sans-serif"),
            "Manrope"
        );
    }
}
