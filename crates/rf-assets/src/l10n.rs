//! Script translations: `load_script_textdomain()`, `load_script_module_textdomain()`,
//! `_load_script_textdomain_from_src()` and `load_script_translations()` (l10n.php).
//!
//! For `en_US` no JSON files exist, so every lookup ends in `load_script_translations( false )`
//! which returns `false` (unless the `pre_load_script_translations` filter answers).

use crate::env;
use crate::scripts::WpScripts;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};
use std::path::PathBuf;

/// `WP_LANG_DIR`.
pub fn wp_lang_dir(ctx: &Ctx) -> PathBuf {
    if let Some(d) = ctx.cfg().constant("WP_LANG_DIR") {
        return PathBuf::from(d);
    }
    let content = ctx.cfg().content_dir().join("languages");
    if content.is_dir() {
        return content;
    }
    ctx.cfg().includes_dir().join("languages")
}

/// `load_script_textdomain( $handle, $domain, $path )` using an already-borrowed `$wp_scripts`.
pub fn load_script_textdomain_for(
    ctx: &Ctx,
    s: &WpScripts,
    handle: &str,
    domain: &str,
    path: &str,
) -> Option<String> {
    let obj = s.registered(handle)?;
    let mut src = obj.src_str();
    static ABS: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(https?:)?//").unwrap());
    if !ABS.is_match(&src) && !(!s.content_url.is_empty() && src.starts_with(&s.content_url)) {
        src = format!("{}{}", s.base_url, src);
    }
    load_script_textdomain_from_src(ctx, handle, &src, domain, path, false)
}

/// `load_script_textdomain( $handle, $domain, $path )`.
pub fn load_script_textdomain(ctx: &Ctx, handle: &str, domain: &str, path: &str) -> Option<String> {
    let rc = crate::scripts::wp_scripts(ctx);
    let s = rc.try_borrow().ok()?;
    load_script_textdomain_for(ctx, &s, handle, domain, path)
}

/// `load_script_module_textdomain( $id, $domain, $path )` (the module's `src` is passed in).
pub fn load_script_module_textdomain(
    ctx: &Ctx,
    id: &str,
    src: &str,
    domain: &str,
    path: &str,
) -> Option<String> {
    static ABS: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(https?:)?//").unwrap());
    let src = if ABS.is_match(src) {
        src.to_string()
    } else {
        rf_core::links::site_url(ctx, src)
    };
    load_script_textdomain_from_src(ctx, id, &src, domain, path, true)
}

struct ParsedUrl {
    host: Option<String>,
    path: Option<String>,
}

fn parse_url(u: &str) -> ParsedUrl {
    let (rest, host) = if let Some(i) = u.find("//") {
        let after = &u[i + 2..];
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let authority = &after[..end];
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let host = host.split(':').next().unwrap_or(host).to_string();
        (&after[end..], Some(host))
    } else {
        (u, None)
    };
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let path = &rest[..path_end];
    ParsedUrl {
        host,
        path: if path.is_empty() {
            None
        } else {
            Some(path.to_string())
        },
    }
}

/// `_load_script_textdomain_from_src()`.
pub fn load_script_textdomain_from_src(
    ctx: &Ctx,
    handle: &str,
    src: &str,
    domain: &str,
    path: &str,
    is_module: bool,
) -> Option<String> {
    if let Some(f) = &env::providers(ctx).load_script_translations {
        return f(ctx, handle, src, domain, path, is_module);
    }
    let locale = env::determine_locale(ctx);
    let lang_dir = wp_lang_dir(ctx);
    let mut path = path.to_string();
    if path.is_empty() {
        path = textdomain_registry_get(&lang_dir, domain, &locale).unwrap_or_default();
    }
    let path = path.trim_end_matches(['/', '\\']).to_string();
    let file_base = if domain == "default" {
        locale.clone()
    } else {
        format!("{domain}-{locale}")
    };
    let handle_filename = format!("{file_base}-{handle}.json");
    if !path.is_empty()
        && let Some(t) = load_script_translations(
            ctx,
            Some(&format!("{path}/{handle_filename}")),
            handle,
            domain,
        )
    {
        return Some(t);
    }

    let mut relative: Value = Value::Bool(false);
    let mut languages_path = lang_dir.to_string_lossy().into_owned();
    let src_url = parse_url(src);
    let src_path = src_url.path.clone().unwrap_or_default();
    let content_url = parse_url(&rf_core::links::content_url(ctx, ""));
    let plugins_url = parse_url(&rf_core::links::plugins_url(ctx, "", ""));
    let site_url = parse_url(&rf_core::links::site_url(ctx, ""));
    let same_host =
        |a: &ParsedUrl, b: &ParsedUrl| a.host.is_none() || b.host.is_none() || a.host == b.host;

    if content_url
        .path
        .as_ref()
        .is_none_or(|p| src_path.starts_with(p.as_str()))
        && same_host(&src_url, &content_url)
    {
        let rel = match &content_url.path {
            Some(p) => src_path.get(p.len()..).unwrap_or("").to_string(),
            None => src_path.clone(),
        };
        let parts: Vec<&str> = rel.trim_matches('/').split('/').collect();
        let theme_root = env::providers(ctx)
            .theme_root_name
            .as_ref()
            .map(|f| f(ctx))
            .unwrap_or_else(|| "themes".into());
        let dirname = if parts.first() == Some(&theme_root.as_str()) {
            "themes"
        } else {
            "plugins"
        };
        languages_path = format!("{languages_path}/{dirname}");
        relative = json!(parts.iter().skip(2).copied().collect::<Vec<_>>().join("/"));
    } else if plugins_url
        .path
        .as_ref()
        .is_none_or(|p| src_path.starts_with(p.as_str()))
        && same_host(&src_url, &plugins_url)
    {
        let rel = match &plugins_url.path {
            Some(p) => src_path.get(p.len()..).unwrap_or("").to_string(),
            None => src_path.clone(),
        };
        let parts: Vec<&str> = rel.trim_matches('/').split('/').collect();
        languages_path = format!("{languages_path}/plugins");
        relative = json!(parts.iter().skip(1).copied().collect::<Vec<_>>().join("/"));
    } else if same_host(&src_url, &site_url) {
        match &site_url.path {
            None => relative = json!(src_path.trim_matches('/')),
            Some(p) => {
                let with_slash = format!("{}/", p.trim_end_matches('/'));
                if src_path.starts_with(&with_slash) {
                    relative = json!(src_path[p.len()..].trim_matches('/'));
                }
            }
        }
    }

    if has_filter(ctx, "load_script_textdomain_relative_path") {
        relative = apply_filters(
            ctx,
            "load_script_textdomain_relative_path",
            relative,
            &[json!(src), json!(is_module)],
        );
    }
    let Value::String(mut relative) = relative else {
        return load_script_translations(ctx, None, handle, domain);
    };
    if let Some(stripped) = relative.strip_suffix(".min.js") {
        relative = format!("{stripped}.js");
    }
    let md5_filename = format!(
        "{file_base}-{}.json",
        rf_core::util::md5_hex(relative.as_bytes())
    );
    if !path.is_empty()
        && let Some(t) =
            load_script_translations(ctx, Some(&format!("{path}/{md5_filename}")), handle, domain)
    {
        return Some(t);
    }
    if let Some(t) = load_script_translations(
        ctx,
        Some(&format!("{languages_path}/{md5_filename}")),
        handle,
        domain,
    ) {
        return Some(t);
    }
    load_script_translations(ctx, None, handle, domain)
}

/// `WP_Textdomain_Registry::get( $domain, $locale )` approximation: the languages directory
/// that holds a translation file for the domain.
fn textdomain_registry_get(
    lang_dir: &std::path::Path,
    domain: &str,
    locale: &str,
) -> Option<String> {
    let candidates: Vec<(PathBuf, String)> = if domain == "default" {
        vec![(lang_dir.to_path_buf(), locale.to_string())]
    } else {
        vec![
            (lang_dir.join("plugins"), format!("{domain}-{locale}")),
            (lang_dir.join("themes"), format!("{domain}-{locale}")),
        ]
    };
    for (dir, base) in candidates {
        if dir.join(format!("{base}.mo")).is_file()
            || dir.join(format!("{base}.l10n.php")).is_file()
        {
            return Some(format!("{}/", dir.to_string_lossy()));
        }
    }
    None
}

/// `load_script_translations( $file, $handle, $domain )`; `None` file = `false`.
pub fn load_script_translations(
    ctx: &Ctx,
    file: Option<&str>,
    handle: &str,
    domain: &str,
) -> Option<String> {
    let file_v = file.map(|f| json!(f)).unwrap_or(Value::Bool(false));
    if has_filter(ctx, "pre_load_script_translations") {
        let pre = apply_filters(
            ctx,
            "pre_load_script_translations",
            Value::Null,
            &[file_v.clone(), json!(handle), json!(domain)],
        );
        if !pre.is_null() {
            return match pre {
                Value::String(s) => Some(s),
                Value::Bool(false) => None,
                other => Some(rf_core::php::to_php_string(&other)),
            };
        }
    }
    let file_v = if has_filter(ctx, "load_script_translation_file") {
        apply_filters(
            ctx,
            "load_script_translation_file",
            file_v,
            &[json!(handle), json!(domain)],
        )
    } else {
        file_v
    };
    let file = match &file_v {
        Value::String(s) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let contents = std::fs::read_to_string(&file).ok()?;
    if has_filter(ctx, "load_script_translations") {
        let v = apply_filters(
            ctx,
            "load_script_translations",
            json!(contents),
            &[json!(file), json!(handle), json!(domain)],
        );
        return match v {
            Value::String(s) => Some(s),
            Value::Bool(false) | Value::Null => None,
            other => Some(rf_core::php::to_php_string(&other)),
        };
    }
    Some(contents)
}
