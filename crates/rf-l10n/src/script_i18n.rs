//! JavaScript translations: ports of `load_script_textdomain()`,
//! `load_script_module_textdomain()`, `_load_script_textdomain_from_src()` and
//! `load_script_translations()`. They return the JED JSON of the matching
//! `{domain}-{locale}-{md5}.json` file, or `None` (PHP `false`).

use crate::l10n::determine_locale;
use crate::state::{get_theme_root, wp_lang_dir};
use crate::textdomain_registry::registry_get;
use rf_core::hooks::apply_filters;
use rf_core::links::{content_url, plugins_url, site_url};
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};

/// The parts of `wp_parse_url()` used here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UrlParts {
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub path: Option<String>,
}

/// Minimal `wp_parse_url()` (scheme, host without port/userinfo, path).
pub fn wp_parse_url(url: &str) -> UrlParts {
    let mut parts = UrlParts::default();
    let mut rest = url;
    if let Some(i) = rest.find(['?', '#']) {
        rest = &rest[..i];
    }
    if let Some(r) = rest.strip_prefix("//") {
        let (host, path) = r.split_at(r.find('/').unwrap_or(r.len()));
        parts.host = Some(strip_host(host)).filter(|h| !h.is_empty());
        parts.path = Some(path.to_string()).filter(|p| !p.is_empty());
        return parts;
    }
    if let Some(i) = rest.find("://") {
        let scheme = &rest[..i];
        if !scheme.is_empty() && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')) {
            parts.scheme = Some(scheme.to_string());
            let r = &rest[i + 3..];
            let (host, path) = r.split_at(r.find('/').unwrap_or(r.len()));
            parts.host = Some(strip_host(host)).filter(|h| !h.is_empty());
            parts.path = Some(path.to_string()).filter(|p| !p.is_empty());
            return parts;
        }
    }
    parts.path = Some(rest.to_string()).filter(|p| !p.is_empty());
    parts
}

fn strip_host(h: &str) -> String {
    let h = h.rsplit('@').next().unwrap_or(h);
    if h.starts_with('[') {
        return h.split(']').next().map(|s| format!("{s}]")).unwrap_or_default();
    }
    h.split(':').next().unwrap_or("").to_string()
}

/// `load_script_translations( $file, $handle, $domain )` (filters
/// `pre_load_script_translations`, `load_script_translation_file`,
/// `load_script_translations`).
pub fn load_script_translations(ctx: &Ctx, file: Option<&str>, handle: &str, domain: &str) -> Option<String> {
    let file_v = file.map(|f| json!(f)).unwrap_or(Value::Bool(false));
    let pre = apply_filters(ctx, "pre_load_script_translations", Value::Null, &[file_v.clone(), json!(handle), json!(domain)]);
    if !pre.is_null() {
        return match pre {
            Value::Bool(false) => None,
            other => Some(to_php_string(&other)),
        };
    }
    let file_v = apply_filters(ctx, "load_script_translation_file", file_v, &[json!(handle), json!(domain)]);
    let file = match &file_v {
        Value::String(s) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let contents = std::fs::read_to_string(&file).ok()?;
    let v = apply_filters(ctx, "load_script_translations", Value::String(contents), &[json!(file), json!(handle), json!(domain)]);
    match v {
        Value::Bool(false) | Value::Null => None,
        other => Some(to_php_string(&other)),
    }
}

/// `load_script_textdomain( $handle, $domain, $path )` given the script's registered
/// `src` (RustFolio's script registry lives in rf-assets): relative sources are resolved
/// against `site_url()` like `WP_Scripts::$base_url`.
pub fn load_script_textdomain(ctx: &Ctx, handle: &str, src: &str, domain: &str, path: &str) -> Option<String> {
    let content = content_url(ctx, "");
    let is_abs = src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//");
    let src = if !is_abs && !(!content.is_empty() && src.starts_with(&content)) { format!("{}{}", site_url(ctx, ""), src) } else { src.to_string() };
    load_script_textdomain_from_src(ctx, handle, &src, domain, path, false)
}

/// `load_script_module_textdomain( $id, $domain, $path )` given the module's `src`.
pub fn load_script_module_textdomain(ctx: &Ctx, id: &str, src: &str, domain: &str, path: &str) -> Option<String> {
    let is_abs = src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//");
    let src = if is_abs { src.to_string() } else { site_url(ctx, src) };
    load_script_textdomain_from_src(ctx, id, &src, domain, path, true)
}

/// `_load_script_textdomain_from_src( $handle, $src, $domain, $path, $is_module )`.
pub fn load_script_textdomain_from_src(ctx: &Ctx, handle: &str, src: &str, domain: &str, path: &str, is_module: bool) -> Option<String> {
    let locale = determine_locale(ctx);
    let mut path = if path.is_empty() { registry_get(ctx, domain, &locale).unwrap_or_default() } else { path.to_string() };
    if !path.is_empty() {
        path = path.trim_end_matches(['/', '\\']).to_string();
    }
    let file_base = if domain == "default" { locale.clone() } else { format!("{domain}-{locale}") };
    let handle_filename = format!("{file_base}-{handle}.json");
    if !path.is_empty()
        && let Some(t) = load_script_translations(ctx, Some(&format!("{path}/{handle_filename}")), handle, domain).filter(|t| php_truthy(t)) {
            return Some(t);
        }
    let mut relative: Value = Value::Bool(false);
    let mut languages_path = wp_lang_dir(ctx);
    let src_url = wp_parse_url(src);
    let src_path = src_url.path.clone().unwrap_or_default();
    let content = wp_parse_url(&content_url(ctx, ""));
    let plugins = wp_parse_url(&plugins_url(ctx, "", ""));
    let site = wp_parse_url(&site_url(ctx, ""));
    let theme_root = get_theme_root(ctx);
    let same_host = |a: &UrlParts| src_url.host.is_none() || a.host.is_none() || src_url.host == a.host;

    if content.path.as_ref().is_none_or(|p| src_path.starts_with(p.as_str())) && same_host(&content) {
        let rel = match &content.path {
            Some(p) => src_path.get(p.len()..).unwrap_or("").to_string(),
            None => src_path.clone(),
        };
        let rel: Vec<&str> = rel.trim_matches('/').split('/').collect();
        let theme_dir = theme_root.rsplit('/').next().unwrap_or("");
        let dirname = if rel.first().copied() == Some(theme_dir) { "themes" } else { "plugins" };
        languages_path = format!("{}/{dirname}", wp_lang_dir(ctx));
        relative = json!(rel.iter().skip(2).copied().collect::<Vec<_>>().join("/"));
    } else if plugins.path.as_ref().is_none_or(|p| src_path.starts_with(p.as_str())) && same_host(&plugins) {
        let rel = match &plugins.path {
            Some(p) => src_path.get(p.len()..).unwrap_or("").to_string(),
            None => src_path.clone(),
        };
        let rel: Vec<&str> = rel.trim_matches('/').split('/').collect();
        languages_path = format!("{}/plugins", wp_lang_dir(ctx));
        relative = json!(rel.iter().skip(1).copied().collect::<Vec<_>>().join("/"));
    } else if same_host(&site) {
        match &site.path {
            None => relative = json!(src_path.trim_matches('/')),
            Some(sp) => {
                if src_path.starts_with(&format!("{}/", sp.trim_end_matches('/'))) {
                    relative = json!(src_path.get(sp.len()..).unwrap_or("").trim_matches('/'));
                }
            }
        }
    }
    let relative = apply_filters(ctx, "load_script_textdomain_relative_path", relative, &[json!(src), json!(is_module)]);
    let Value::String(mut relative) = relative else {
        return load_script_translations(ctx, None, handle, domain);
    };
    if let Some(stem) = relative.strip_suffix(".min.js") {
        relative = format!("{stem}.js");
    }
    let md5_filename = format!("{file_base}-{}.json", rf_core::util::md5_hex(relative.as_bytes()));
    if !path.is_empty()
        && let Some(t) = load_script_translations(ctx, Some(&format!("{path}/{md5_filename}")), handle, domain).filter(|t| php_truthy(t)) {
            return Some(t);
        }
    if let Some(t) = load_script_translations(ctx, Some(&format!("{languages_path}/{md5_filename}")), handle, domain).filter(|t| php_truthy(t)) {
        return Some(t);
    }
    load_script_translations(ctx, None, handle, domain)
}

/// `if ( $translations )` on a string.
fn php_truthy(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// The md5 file name WordPress uses for a script's JSON translations
/// (`{domain}-{locale}-{md5(relative path)}.json`).
pub fn script_translation_filename(domain: &str, locale: &str, relative: &str) -> String {
    let base = if domain == "default" { locale.to_string() } else { format!("{domain}-{locale}") };
    let rel = relative.strip_suffix(".min.js").map(|s| format!("{s}.js")).unwrap_or_else(|| relative.to_string());
    format!("{base}-{}.json", rf_core::util::md5_hex(rel.as_bytes()))
}
