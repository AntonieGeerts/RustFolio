//! Port of `WP_Textdomain_Registry` (`$wp_textdomain_registry`): where to find the
//! language files of each text domain for just-in-time loading.
//!
//! The data lives in [`TextdomainRegistry`] inside the per-request [`crate::L10nState`];
//! the methods that need filters/caches are free functions taking `&Ctx`.

use crate::state::{state, wp_lang_dir};
use indexmap::IndexMap;
use rf_core::{Ctx, Value, json};
use std::collections::HashMap;

/// `WP_Textdomain_Registry` data.
#[derive(Debug, Clone, Default)]
pub struct TextdomainRegistry {
    /// domain → locale → path (`None` = `false`).
    pub all: HashMap<String, IndexMap<String, Option<String>>>,
    /// domain → path of the current locale.
    pub current: HashMap<String, Option<String>>,
    /// domain → custom path (`load_plugin_textdomain()` & co).
    pub custom_paths: HashMap<String, String>,
    /// Domains known to have files in `WP_LANG_DIR/{plugins,themes}`.
    pub domains_with_translations: Vec<String>,
}

impl TextdomainRegistry {
    /// `has( $domain )`.
    pub fn has(&self, domain: &str) -> bool {
        self.current.contains_key(domain)
            || self.all.get(domain).is_none_or(|m| m.is_empty())
            || self.domains_with_translations.iter().any(|d| d == domain)
    }

    /// `set( $domain, $locale, $path )`.
    pub fn set(&mut self, domain: &str, locale: &str, path: Option<&str>) {
        let p = path.filter(|p| !p.is_empty()).map(|p| format!("{}/", p.trim_end_matches('/')));
        self.all.entry(domain.to_string()).or_default().insert(locale.to_string(), p.clone());
        self.current.insert(domain.to_string(), p);
    }

    /// `set_custom_path( $domain, $path )`.
    pub fn set_custom_path(&mut self, domain: &str, path: &str) {
        if let Some(m) = self.all.get_mut(domain) {
            m.retain(|_, v| v.as_deref().is_some_and(|s| !s.is_empty()));
        }
        if self.current.get(domain).is_some_and(|v| v.as_deref().is_none_or(str::is_empty)) {
            self.current.remove(domain);
        }
        self.custom_paths.insert(domain.to_string(), path.trim_end_matches('/').to_string());
    }
}

/// `WP_Textdomain_Registry::get( $domain, $locale )` (with the `lang_dir_for_domain` filter).
pub fn registry_get(ctx: &Ctx, domain: &str, locale: &str) -> Option<String> {
    let known = state(ctx).borrow().registry.all.get(domain).and_then(|m| m.get(locale).cloned());
    let path = match known {
        Some(p) => p,
        None => get_path_from_lang_dir(ctx, domain, locale),
    };
    let v = rf_core::hooks::apply_filters(
        ctx,
        "lang_dir_for_domain",
        path.map(Value::String).unwrap_or(Value::Bool(false)),
        &[json!(domain), json!(locale)],
    );
    match v {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Bool(false) | Value::Null => None,
        Value::String(_) => None,
        other => Some(rf_core::php::to_php_string(&other)).filter(|s| !s.is_empty()),
    }
}

/// `WP_Textdomain_Registry::has( $domain )`.
pub fn registry_has(ctx: &Ctx, domain: &str) -> bool {
    state(ctx).borrow().registry.has(domain)
}

/// `WP_Textdomain_Registry::set( $domain, $locale, $path )`.
pub fn registry_set(ctx: &Ctx, domain: &str, locale: &str, path: Option<&str>) {
    state(ctx).borrow_mut().registry.set(domain, locale, path);
}

/// `WP_Textdomain_Registry::set_custom_path( $domain, $path )`.
pub fn registry_set_custom_path(ctx: &Ctx, domain: &str, path: &str) {
    state(ctx).borrow_mut().registry.set_custom_path(domain, path);
}

/// PHP `glob( $pattern )` for `<dir>/*<suffix>` (sorted, like glob's default).
fn glob_suffix(dir: &str, suffix: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(if dir.is_empty() { "/" } else { dir }) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.ends_with(suffix) && !n.starts_with('.'))
        .map(|n| format!("{dir}/{n}"))
        .collect();
    out.sort();
    out
}

/// `WP_Textdomain_Registry::get_language_files_from_path( $path )`: `*.mo` and
/// `*.l10n.php` files (cached in the `translation_files` object-cache group, with the
/// `pre_get_language_files_from_path` filter).
pub fn get_language_files_from_path(ctx: &Ctx, path: &str) -> Vec<String> {
    let path = format!("{}/", path.trim_end_matches('/'));
    let pre = rf_core::hooks::apply_filters(ctx, "pre_get_language_files_from_path", Value::Null, &[json!(path)]);
    if !pre.is_null() {
        return value_to_strings(&pre);
    }
    let cache_key = rf_core::util::md5_hex(path.as_bytes());
    if let Some(v) = ctx.cache.borrow_mut().get(&cache_key, "translation_files") {
        return value_to_strings(&v);
    }
    let dir = path.trim_end_matches('/');
    let mut files = glob_suffix(dir, ".mo");
    files.extend(glob_suffix(dir, ".l10n.php"));
    ctx.cache.borrow_mut().set(&cache_key, json!(files), "translation_files");
    files
}

fn value_to_strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
        Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `WP_Textdomain_Registry::invalidate_mo_files_cache()` for a translation type
/// (`plugin`, `theme`, anything else = core).
pub fn invalidate_mo_files_cache(ctx: &Ctx, translation_type: &str) {
    let dir = wp_lang_dir(ctx);
    let path = match translation_type {
        "plugin" => format!("{dir}/plugins/"),
        "theme" => format!("{dir}/themes/"),
        _ => format!("{dir}/"),
    };
    ctx.cache.borrow_mut().delete(&rf_core::util::md5_hex(path.as_bytes()), "translation_files");
}

/// `get_paths_for_domain()`.
fn get_paths_for_domain(ctx: &Ctx, domain: &str) -> Vec<String> {
    let lang = wp_lang_dir(ctx);
    let mut locations = vec![format!("{lang}/plugins"), format!("{lang}/themes")];
    if let Some(p) = state(ctx).borrow().registry.custom_paths.get(domain) {
        locations.push(p.clone());
    }
    locations
}

/// `get_path_from_lang_dir( $domain, $locale )`.
fn get_path_from_lang_dir(ctx: &Ctx, domain: &str, locale: &str) -> Option<String> {
    let locations = get_paths_for_domain(ctx, domain);
    let mut found: Option<String> = None;
    'outer: for location in &locations {
        let files = get_language_files_from_path(ctx, location);
        let mo_path = format!("{location}/{domain}-{locale}.mo");
        let php_path = format!("{location}/{domain}-{locale}.l10n.php");
        for file_path in files {
            {
                let st = state(ctx);
                let mut st = st.borrow_mut();
                let rel = file_path.replace(&format!("{location}/"), "");
                if !st.registry.domains_with_translations.iter().any(|d| d == domain) && rel.starts_with(&format!("{domain}-")) {
                    st.registry.domains_with_translations.push(domain.to_string());
                }
            }
            if file_path == mo_path || file_path == php_path {
                found = Some(format!("{}/", location.trim_end_matches('/')));
                break 'outer;
            }
        }
    }
    if let Some(f) = found {
        registry_set(ctx, domain, locale, Some(&f));
        return Some(f);
    }
    // If no path is found for the given locale and a custom path has been set using
    // load_plugin_textdomain/load_theme_textdomain, use that one.
    let custom = state(ctx).borrow().registry.custom_paths.get(domain).cloned();
    if let Some(c) = custom {
        let fallback = format!("{}/", c.trim_end_matches('/'));
        registry_set(ctx, domain, locale, Some(&fallback));
        return Some(fallback);
    }
    registry_set(ctx, domain, locale, None);
    None
}
