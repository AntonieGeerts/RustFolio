//! `wp-admin/includes/plugin.php` (the plugin data/activation half) and a minimal
//! `WP_Plugin_Dependencies`.
//!
//! RustFolio cannot run PHP plugins: the Plugins screen lists the plugin *files* found in
//! `wp-content/plugins` exactly like WordPress (headers are read as data), plus Rust plugins
//! (`rf_core::plugin::Plugin`) whose file is not on disk. Activation stores the basename in
//! `active_plugins` exactly like WordPress; a Rust plugin's `activate()` runs where PHP would
//! include the file and fire `activate_{$plugin}`.

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{get_option, update_option};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};

/// One plugin's data (`get_plugin_data()`'s array): `Name`, `PluginURI`, `Version`, ….
pub type PluginData = Map<String, Value>;

/// `get_plugin_data()`'s `$default_headers`.
const PLUGIN_HEADERS: &[(&str, &str)] = &[
    ("Name", "Plugin Name"),
    ("PluginURI", "Plugin URI"),
    ("Version", "Version"),
    ("Description", "Description"),
    ("Author", "Author"),
    ("AuthorURI", "Author URI"),
    ("TextDomain", "Text Domain"),
    ("DomainPath", "Domain Path"),
    ("Network", "Network"),
    ("RequiresWP", "Requires at least"),
    ("RequiresPHP", "Requires PHP"),
    ("UpdateURI", "Update URI"),
    ("RequiresPlugins", "Requires Plugins"),
    ("_sitewide", "Site Wide Only"),
];

/// `$data[$key]` as a PHP string.
pub fn ds(d: &PluginData, key: &str) -> String {
    d.get(key).map(vs).unwrap_or_default()
}

/// `WP_PLUGIN_DIR`.
pub fn plugin_dir(ctx: &Ctx) -> String {
    ctx.cfg().plugins_dir().to_string_lossy().into_owned()
}

/// `WPMU_PLUGIN_DIR`.
pub fn mu_plugin_dir(ctx: &Ctx) -> String {
    ctx.cfg().content_dir().join("mu-plugins").to_string_lossy().into_owned()
}

/// `WP_CONTENT_DIR`.
pub fn content_dir(ctx: &Ctx) -> String {
    ctx.cfg().content_dir().to_string_lossy().into_owned()
}

/// `plugin_basename( $file )`.
pub fn plugin_basename(ctx: &Ctx, file: &str) -> String {
    rf_admin::menu::plugin_basename(ctx, file)
}

/// PHP `dirname()` of a relative path (`'.'` when there is no directory part).
pub fn dirname(p: &str) -> String {
    match p.trim_end_matches('/').rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

/// `get_plugin_data( $plugin_file, $markup, $translate )`.
pub fn get_plugin_data(ctx: &Ctx, plugin_file: &str, markup: bool, translate: bool) -> PluginData {
    let raw = rf_l10n::l10n::get_file_data(ctx, plugin_file, PLUGIN_HEADERS, "plugin");
    let mut d: PluginData = raw.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
    if ds(&d, "Network").is_empty() && !ds(&d, "_sitewide").is_empty() {
        let v = d["_sitewide"].clone();
        d.insert("Network".into(), v);
    }
    let network = ds(&d, "Network").to_lowercase() == "true";
    d.insert("Network".into(), Value::Bool(network));
    d.shift_remove("_sitewide");
    if ds(&d, "TextDomain").is_empty() {
        let slug = dirname(&plugin_basename(ctx, plugin_file));
        if slug != "." && !slug.contains('/') {
            d.insert("TextDomain".into(), Value::String(slug));
        }
    }
    if markup || translate {
        _get_plugin_data_markup_translate(ctx, plugin_file, d, markup, translate)
    } else {
        let name = d.get("Name").cloned().unwrap_or_default();
        let author = d.get("Author").cloned().unwrap_or_default();
        d.insert("Title".into(), name);
        d.insert("AuthorName".into(), author);
        d
    }
}

/// `_get_plugin_data_markup_translate( $plugin_file, $plugin_data, $markup, $translate )`.
pub fn _get_plugin_data_markup_translate(ctx: &Ctx, plugin_file: &str, mut d: PluginData, markup: bool, translate: bool) -> PluginData {
    let plugin_file = plugin_basename(ctx, plugin_file);
    if translate {
        let mut textdomain = ds(&d, "TextDomain");
        if !textdomain.is_empty() {
            if !rf_l10n::l10n::is_textdomain_loaded(ctx, &textdomain) {
                let path = format!("{}{}", dirname(&plugin_file), ds(&d, "DomainPath"));
                rf_l10n::l10n::load_plugin_textdomain(ctx, &textdomain, None, Some(&path));
            }
        } else if basename(&plugin_file, "") == "hello.php" {
            textdomain = "default".into();
        }
        if !textdomain.is_empty() {
            for field in ["Name", "PluginURI", "Description", "Author", "AuthorURI", "Version"] {
                let v = ds(&d, field);
                if !v.is_empty() && v != "0" {
                    d.insert(field.into(), Value::String(rf_l10n::l10n::translate(ctx, &v, &textdomain)));
                }
            }
        }
    }
    let in_links = json!({"abbr": {"title": true}, "acronym": {"title": true}, "code": true, "em": true, "strong": true});
    let mut tags = in_links.clone();
    tags["a"] = json!({"href": true, "title": true});
    let kses = |s: &str, allowed: &Value| rf_formatting::kses::wp_kses(ctx, s, rf_formatting::kses::AllowedHtml::Html(allowed), &[]);
    d.insert("Name".into(), Value::String(kses(&ds(&d, "Name"), &in_links)));
    d.insert("Author".into(), Value::String(kses(&ds(&d, "Author"), &tags)));
    d.insert("Description".into(), Value::String(kses(&ds(&d, "Description"), &tags)));
    d.insert("Version".into(), Value::String(kses(&ds(&d, "Version"), &tags)));
    d.insert("PluginURI".into(), Value::String(esc_url(ctx, &ds(&d, "PluginURI"))));
    d.insert("AuthorURI".into(), Value::String(esc_url(ctx, &ds(&d, "AuthorURI"))));
    let name = ds(&d, "Name");
    let author = ds(&d, "Author");
    d.insert("Title".into(), Value::String(name.clone()));
    d.insert("AuthorName".into(), Value::String(author.clone()));
    if markup {
        let uri = ds(&d, "PluginURI");
        if !uri.is_empty() && !name.is_empty() {
            d.insert("Title".into(), Value::String(format!("<a href=\"{uri}\">{name}</a>")));
        }
        let auri = ds(&d, "AuthorURI");
        let mut author = author;
        if !auri.is_empty() && !author.is_empty() {
            author = format!("<a href=\"{auri}\">{author}</a>");
            d.insert("Author".into(), Value::String(author.clone()));
        }
        let mut desc = wptexturize(ctx, &ds(&d, "Description"));
        if !author.is_empty() {
            desc.push_str(&sprintf(&format!(" <cite>{}</cite>", __(ctx, "By %s.")), &[&author]));
        }
        d.insert("Description".into(), Value::String(desc));
    }
    d
}

/// Request cache of `get_plugins()` (`wp_cache_get( 'plugins', 'plugins' )`).
#[derive(Default)]
struct PluginsCache(IndexMap<String, IndexMap<String, PluginData>>);

/// `wp_clean_plugins_cache( $clear_update_cache )`.
pub fn wp_clean_plugins_cache(ctx: &Ctx, clear_update_cache: bool) -> RfResult<()> {
    if clear_update_cache {
        rf_core::options::delete_site_transient(ctx, "update_plugins")?;
    }
    ctx.st::<PluginsCache>().borrow_mut().0.clear();
    Ok(())
}

/// The `.php` files of a directory and its direct subdirectories (`get_plugins()`'s scan).
fn scan_plugin_files(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            let Ok(sub) = std::fs::read_dir(&p) else { continue };
            let mut subs: Vec<_> = sub.flatten().collect();
            subs.sort_by_key(|e| e.file_name());
            for s in subs {
                let sn = s.file_name().to_string_lossy().into_owned();
                if !sn.starts_with('.') && sn.ends_with(".php") {
                    out.push(format!("{name}/{sn}"));
                }
            }
        } else if name.ends_with(".php") {
            out.push(name);
        }
    }
    out
}

/// `uasort( $plugins, '_sort_uname_callback' )`.
fn sort_by_name(m: &mut IndexMap<String, PluginData>) {
    m.sort_by(|_, a, _, b| strnatcasecmp(&ds(a, "Name"), &ds(b, "Name")));
}

/// `get_plugins( $plugin_folder )`: every plugin file under `WP_PLUGIN_DIR` (no markup, no
/// translation), sorted by name. Rust plugins whose file is not on disk are added with their
/// compiled-in header.
pub fn get_plugins(ctx: &Ctx, plugin_folder: &str) -> IndexMap<String, PluginData> {
    if let Some(c) = ctx.st::<PluginsCache>().borrow().0.get(plugin_folder) {
        return c.clone();
    }
    let root = format!("{}{}", plugin_dir(ctx), plugin_folder);
    let mut out: IndexMap<String, PluginData> = IndexMap::new();
    for f in scan_plugin_files(std::path::Path::new(&root)) {
        let full = format!("{root}/{f}");
        let d = get_plugin_data(ctx, &full, false, false);
        if ds(&d, "Name").is_empty() {
            continue;
        }
        out.insert(plugin_basename(ctx, &f), d);
    }
    if plugin_folder.is_empty() {
        for p in ctx.app.plugins.iter() {
            if out.contains_key(p.file()) {
                continue;
            }
            let h = p.header();
            let mut d = PluginData::new();
            for (k, v) in [
                ("Name", h.name.clone()),
                ("PluginURI", h.plugin_uri.clone()),
                ("Version", h.version.clone()),
                ("Description", h.description.clone()),
                ("Author", h.author.clone()),
                ("AuthorURI", h.author_uri.clone()),
                ("TextDomain", h.text_domain.clone()),
                ("DomainPath", String::new()),
            ] {
                d.insert(k.into(), Value::String(v));
            }
            d.insert("Network".into(), Value::Bool(h.network));
            for (k, v) in [("RequiresWP", h.requires_wp.clone()), ("RequiresPHP", h.requires_php.clone()), ("UpdateURI", String::new()), ("RequiresPlugins", String::new())] {
                d.insert(k.into(), Value::String(v));
            }
            d.insert("Title".into(), Value::String(h.name.clone()));
            d.insert("AuthorName".into(), Value::String(h.author.clone()));
            out.insert(p.file().to_string(), d);
        }
    }
    sort_by_name(&mut out);
    ctx.st::<PluginsCache>().borrow_mut().0.insert(plugin_folder.to_string(), out.clone());
    out
}

/// `get_mu_plugins()`.
pub fn get_mu_plugins(ctx: &Ctx) -> IndexMap<String, PluginData> {
    let dir = mu_plugin_dir(ctx);
    let mut out = IndexMap::new();
    let Ok(rd) = std::fs::read_dir(&dir) else { return out };
    let mut files: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".php")).collect();
    files.sort();
    for f in files {
        let mut d = get_plugin_data(ctx, &format!("{dir}/{f}"), false, false);
        if ds(&d, "Name").is_empty() {
            d.insert("Name".into(), Value::String(f.clone()));
        }
        out.insert(f, d);
    }
    if out.contains_key("index.php") && std::fs::metadata(format!("{dir}/index.php")).map(|m| m.len() <= 30).unwrap_or(false) {
        out.shift_remove("index.php");
    }
    sort_by_name(&mut out);
    out
}

/// `_get_dropins()`: file → (description, `true` or the constant it requires).
pub fn _get_dropins(ctx: &Ctx) -> IndexMap<&'static str, (String, Option<&'static str>)> {
    let mut m = IndexMap::new();
    m.insert("advanced-cache.php", (__(ctx, "Advanced caching plugin."), Some("WP_CACHE")));
    m.insert("db.php", (__(ctx, "Custom database class."), None));
    m.insert("db-error.php", (__(ctx, "Custom database error message."), None));
    m.insert("install.php", (__(ctx, "Custom installation script."), None));
    m.insert("maintenance.php", (__(ctx, "Custom maintenance message."), None));
    m.insert("object-cache.php", (__(ctx, "External object cache."), None));
    m.insert("php-error.php", (__(ctx, "Custom PHP error message."), None));
    m.insert("fatal-error-handler.php", (__(ctx, "Custom PHP fatal error handler."), None));
    m
}

/// `get_dropins()`.
pub fn get_dropins(ctx: &Ctx) -> IndexMap<String, PluginData> {
    let dropins = _get_dropins(ctx);
    let dir = content_dir(ctx);
    let mut out = IndexMap::new();
    let Ok(rd) = std::fs::read_dir(&dir) else { return out };
    for e in rd.flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        if !dropins.contains_key(f.as_str()) {
            continue;
        }
        let mut d = get_plugin_data(ctx, &format!("{dir}/{f}"), false, false);
        if ds(&d, "Name").is_empty() {
            d.insert("Name".into(), Value::String(f.clone()));
        }
        out.insert(f, d);
    }
    out.sort_by(|a, _, b, _| strnatcasecmp(a, b));
    out
}

/// The entries of a PHP array value (`(key, value)` in order).
pub fn php_entries(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        other => vec![("0".into(), other.clone())],
    }
}

/// A PHP array from entries: a list when the keys are `0..n-1`, an ordered map otherwise.
pub fn php_from_entries(entries: Vec<(String, Value)>) -> Value {
    if entries.iter().enumerate().all(|(i, (k, _))| *k == i.to_string()) {
        Value::Array(entries.into_iter().map(|(_, v)| v).collect())
    } else {
        Value::Object(entries.into_iter().collect())
    }
}

/// `$array[] = $value` on PHP array entries (next integer key).
pub fn entries_push(entries: &mut Vec<(String, Value)>, value: Value) {
    let next = entries.iter().filter_map(|(k, _)| k.parse::<i64>().ok()).max().map_or(0, |m| m + 1);
    entries.push((next.to_string(), value));
}

/// `array_unique()`: keeps the first occurrence of each (string) value and its key.
pub fn entries_unique(entries: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let mut seen: Vec<String> = Vec::new();
    entries
        .into_iter()
        .filter(|(_, v)| {
            let s = vs(v);
            if seen.contains(&s) {
                false
            } else {
                seen.push(s);
                true
            }
        })
        .collect()
}

/// `array_merge( $entries, $values )` for integer-keyed arrays: renumbered from 0.
pub fn entries_merge(entries: &[(String, Value)], values: &[String]) -> Vec<(String, Value)> {
    entries.iter().map(|(_, v)| v.clone()).chain(values.iter().map(|v| json!(v))).enumerate().map(|(i, v)| (i.to_string(), v)).collect()
}

/// PHP loose `==` of two arrays: the same key/value pairs, in any order.
pub fn entries_loose_eq(a: &[(String, Value)], b: &[(String, Value)]) -> bool {
    a.len() == b.len() && a.iter().all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && vs(v) == vs(v2)))
}

/// `(array) get_option( 'active_plugins', array() )` as strings.
pub fn active_plugins(ctx: &Ctx) -> Vec<String> {
    php_entries(&get_option(ctx, "active_plugins")).into_iter().map(|(_, v)| vs(&v)).collect()
}

/// `is_plugin_active( $plugin )`.
pub fn is_plugin_active(ctx: &Ctx, plugin: &str) -> bool {
    active_plugins(ctx).iter().any(|p| p == plugin)
}

/// `is_plugin_inactive( $plugin )`.
pub fn is_plugin_inactive(ctx: &Ctx, plugin: &str) -> bool {
    !is_plugin_active(ctx, plugin)
}

/// `is_plugin_paused( $plugin )` (no recovery mode in RustFolio: never paused).
pub fn is_plugin_paused(_ctx: &Ctx, _plugin: &str) -> bool {
    false
}

/// `is_uninstallable_plugin( $plugin )`.
pub fn is_uninstallable_plugin(ctx: &Ctx, plugin: &str) -> bool {
    let file = plugin_basename(ctx, plugin);
    let un = get_option(ctx, "uninstall_plugins");
    if php_entries(&un).iter().any(|(k, _)| *k == file) {
        return true;
    }
    std::path::Path::new(&format!("{}/{}/uninstall.php", plugin_dir(ctx), dirname(&file))).exists()
}

/// `validate_plugin( $plugin )`.
pub fn validate_plugin(ctx: &Ctx, plugin: &str) -> Result<(), WpError> {
    if validate_file(plugin, &[]) != 0 {
        return Err(WpError::new("plugin_invalid", __(ctx, "Invalid plugin path.")));
    }
    let on_disk = std::path::Path::new(&format!("{}/{plugin}", plugin_dir(ctx))).exists();
    let rust = ctx.app.plugins.iter().any(|p| p.file() == plugin);
    if !on_disk && !rust {
        return Err(WpError::new("plugin_not_found", __(ctx, "Plugin file does not exist.")));
    }
    if !get_plugins(ctx, "").contains_key(plugin) {
        return Err(WpError::new("no_plugin_header", __(ctx, "The plugin does not have a valid header.")));
    }
    Ok(())
}

/// `validate_active_plugins()`.
pub fn validate_active_plugins(ctx: &Ctx) -> RfResult<IndexMap<String, WpError>> {
    let v = get_option(ctx, "active_plugins");
    if !matches!(v, Value::Array(_) | Value::Object(_)) {
        update_option(ctx, "active_plugins", json!([]), None)?;
        return Ok(IndexMap::new());
    }
    let keep_foreign = keep_foreign_plugins(ctx);
    let mut invalid = IndexMap::new();
    for p in active_plugins(ctx) {
        if let Err(e) = validate_plugin(ctx, &p) {
            if keep_foreign && e.get_error_code() == "plugin_not_found" {
                // Not deactivated: see [`keep_foreign_plugins`] / [`foreign_active_plugins`].
                continue;
            }
            invalid.insert(p.clone(), e);
            deactivate_plugins(ctx, &[p], true)?;
        }
    }
    Ok(invalid)
}

/// Whether `validate_active_plugins()` keeps active plugins whose files RustFolio cannot
/// see (roadmap quick win 12, design doc 05 C6). WordPress deactivates them; for RustFolio
/// that is a migration hazard: a database shared with (or copied from) a PHP site lists PHP
/// plugins that live in another directory, and opening the Plugins screen once would switch
/// all of them off — for the PHP site too.
///
/// The `RUSTFOLIO_KEEP_FOREIGN_PLUGINS` constant; default on, and WordPress behaviour (off)
/// in parity mode.
pub fn keep_foreign_plugins(ctx: &Ctx) -> bool {
    let parity = rf_auth::branding::parity_mode(ctx);
    !parity && ctx.cfg().constant_bool("RUSTFOLIO_KEEP_FOREIGN_PLUGINS", true)
}

/// The active plugins whose files RustFolio cannot find and that [`validate_active_plugins`]
/// left active (empty when [`keep_foreign_plugins`] is off).
pub fn foreign_active_plugins(ctx: &Ctx) -> Vec<String> {
    if !keep_foreign_plugins(ctx) {
        return Vec::new();
    }
    active_plugins(ctx)
        .into_iter()
        .filter(|p| matches!(validate_plugin(ctx, p), Err(e) if e.get_error_code() == "plugin_not_found"))
        .collect()
}

/// `is_php_version_compatible( $required )` (against the emulated PHP version).
pub fn is_php_version_compatible(required: &str) -> bool {
    rf_theme::util::is_php_version_compatible(required)
}

/// `is_wp_version_compatible( $required )`.
pub fn is_wp_version_compatible(required: &str) -> bool {
    rf_theme::util::is_wp_version_compatible(required)
}

/// The emulated `PHP_VERSION`.
pub fn php_version() -> &'static str {
    rf_theme::util::PHP_VERSION
}

/// `wp_get_update_php_url()`.
pub fn wp_get_update_php_url(ctx: &Ctx) -> String {
    let default = _x(ctx, "https://wordpress.org/support/update-php/", "localized PHP upgrade information page");
    let url = std::env::var("WP_UPDATE_PHP_URL").unwrap_or_else(|_| default.clone());
    let url = apply_filters(ctx, "wp_update_php_url", json!(url), &[]);
    let url = vs(&url);
    if url.is_empty() { default } else { url }
}

/// `wp_get_update_php_annotation()`.
pub fn wp_get_update_php_annotation(ctx: &Ctx) -> String {
    let default = _x(ctx, "https://wordpress.org/support/update-php/", "localized PHP upgrade information page");
    let update_url = wp_get_update_php_url(ctx);
    if update_url == default {
        return String::new();
    }
    sprintf(&__(ctx, "This resource is provided by your web host, and is specific to your site. For more information, <a href=\"%s\" target=\"_blank\">see the official WordPress documentation</a>."), &[&esc_url(ctx, &default)])
}

/// `validate_plugin_requirements( $plugin )`.
pub fn validate_plugin_requirements(ctx: &Ctx, plugin: &str) -> Result<(), WpError> {
    let h = plugin_headers(ctx, plugin);
    let requires = ds(&h, "RequiresWP");
    let requires_php = ds(&h, "RequiresPHP");
    let compatible_wp = is_wp_version_compatible(&requires);
    let compatible_php = is_php_version_compatible(&requires_php);
    let mut php_update_message = format!("</p><p>{}", sprintf(&__(ctx, "<a href=\"%s\">Learn more about updating PHP</a>."), &[&esc_url(ctx, &wp_get_update_php_url(ctx))]));
    let annotation = wp_get_update_php_annotation(ctx);
    if !annotation.is_empty() {
        php_update_message.push_str(&format!("</p><p><em>{annotation}</em>"));
    }
    let version = get_bloginfo(ctx, "version");
    let name = ds(&h, "Name");
    if !compatible_wp && !compatible_php {
        return Err(WpError::new(
            "plugin_wp_php_incompatible",
            format!(
                "<p>{}{php_update_message}</p>",
                sprintf(
                    &_x(ctx, "<strong>Error:</strong> Current versions of WordPress (%1$s) and PHP (%2$s) do not meet minimum requirements for %3$s. The plugin requires WordPress %4$s and PHP %5$s.", "plugin"),
                    &[&version, php_version(), &name, &requires, &requires_php]
                )
            ),
        ));
    } else if !compatible_php {
        return Err(WpError::new(
            "plugin_php_incompatible",
            format!(
                "<p>{}{php_update_message}</p>",
                sprintf(&_x(ctx, "<strong>Error:</strong> Current PHP version (%1$s) does not meet minimum requirements for %2$s. The plugin requires PHP %3$s.", "plugin"), &[php_version(), &name, &requires_php])
            ),
        ));
    } else if !compatible_wp {
        return Err(WpError::new(
            "plugin_wp_incompatible",
            format!(
                "<p>{}</p>",
                sprintf(&_x(ctx, "<strong>Error:</strong> Current WordPress version (%1$s) does not meet minimum requirements for %2$s. The plugin requires WordPress %3$s.", "plugin"), &[&version, &name, &requires])
            ),
        ));
    }
    let deps = PluginDependencies::initialize(ctx);
    if deps.has_unmet_dependencies(ctx, plugin) {
        let mut names = Vec::new();
        let mut unmet = Map::new();
        for slug in deps.dependencies.get(plugin).cloned().unwrap_or_default() {
            let file = deps.get_dependency_filepath(&slug);
            let key = match &file {
                None => "not_installed",
                Some(f) if is_plugin_inactive(ctx, f) => "inactive",
                _ => continue,
            };
            let dname = deps.dependency_name(&slug);
            unmet.entry(key.to_string()).or_insert_with(|| json!({}))[slug.as_str()] = json!(dname);
            names.push(dname);
        }
        let mut msg = sprintf(
            &_n(
                ctx,
                "<strong>Error:</strong> %1$s requires %2$d plugin to be installed and activated: %3$s.",
                "<strong>Error:</strong> %1$s requires %2$d plugins to be installed and activated: %3$s.",
                names.len() as i64,
            ),
            &[&name, &names.len().to_string(), &names.join(&rf_l10n::l10n::wp_get_list_item_separator(ctx))],
        );
        msg.push(' ');
        msg.push_str(&sprintf(&__(ctx, "<a href=\"%s\">Manage plugins</a>."), &[&esc_url(ctx, &admin_url(ctx, "plugins.php"))]));
        return Err(WpError::with_data("plugin_missing_dependencies", format!("<p>{msg}</p>"), Value::Object(unmet)));
    }
    let r = apply_filters(ctx, "validate_plugin_requirements", json!(true), &[json!(plugin)]);
    if let Some(e) = WpError::from_value(&r) {
        return Err(e);
    }
    Ok(())
}

/// `get_plugin_data( WP_PLUGIN_DIR . '/' . $plugin )` (falls back to the Rust plugin header).
pub fn plugin_headers(ctx: &Ctx, plugin: &str) -> PluginData {
    let path = format!("{}/{plugin}", plugin_dir(ctx));
    if std::path::Path::new(&path).exists() {
        get_plugin_data(ctx, &path, true, true)
    } else {
        get_plugins(ctx, "").get(plugin).cloned().unwrap_or_default()
    }
}

/// `plugin_sandbox_scrape( $plugin )`: PHP includes the plugin file; a Rust plugin is
/// already compiled in (its per-request `load()` runs from the next request on).
fn plugin_sandbox_scrape(_ctx: &Ctx, _plugin: &str) {}

/// `activate_plugin( $plugin, $redirect, $network_wide, $silent )`.
pub fn activate_plugin(ctx: &Ctx, plugin: &str, redirect: &str, silent: bool) -> RfResult<Result<(), WpError>> {
    let plugin = plugin_basename(ctx, plugin.trim());
    let mut current = php_entries(&get_option(ctx, "active_plugins"));
    if let Err(e) = validate_plugin(ctx, &plugin) {
        return Ok(Err(e));
    }
    if let Err(e) = validate_plugin_requirements(ctx, &plugin) {
        return Ok(Err(e));
    }
    if current.iter().any(|(_, v)| vs(v) == plugin) {
        return Ok(Ok(()));
    }
    if !redirect.is_empty() {
        let nonce = create_nonce(ctx, &format!("plugin-activation-error_{plugin}"));
        let _ = rf_auth::redirect::wp_redirect(ctx, &rf_core::util::add_query_arg(&[("_error_nonce", Some(&nonce))], redirect), 302);
    }
    ctx.ob_start();
    plugin_sandbox_scrape(ctx, &plugin);
    if !silent {
        do_action(ctx, "activate_plugin", &[json!(plugin), json!(false)]);
        if let Some(p) = ctx.app.plugins.iter().find(|p| p.file() == plugin) {
            p.activate(ctx);
        }
        do_action(ctx, &format!("activate_{plugin}"), &[json!(false)]);
    }
    let mut list: Vec<String> = current.drain(..).map(|(_, v)| vs(&v)).collect();
    list.push(plugin.clone());
    list.sort();
    update_option(ctx, "active_plugins", Value::Array(list.into_iter().map(Value::String).collect()), None)?;
    if !silent {
        do_action(ctx, "activated_plugin", &[json!(plugin), json!(false)]);
    }
    let out = ctx.ob_get_clean().unwrap_or_default();
    if !out.is_empty() {
        return Ok(Err(WpError::with_data("unexpected_output", __(ctx, "The plugin generated unexpected output."), json!(out))));
    }
    Ok(Ok(()))
}

/// `activate_plugins( $plugins, $redirect, $network_wide, $silent )`.
pub fn activate_plugins(ctx: &Ctx, plugins: &[String], redirect: &str, silent: bool) -> RfResult<Result<(), WpError>> {
    let mut errors = WpError::new("", "");
    errors.remove("");
    let mut any = false;
    for p in plugins {
        let r = if redirect.is_empty() { activate_plugin(ctx, p, "", silent)? } else { activate_plugin(ctx, p, &rf_core::util::add_query_arg(&[("plugin", Some(p))], redirect), silent)? };
        if let Err(e) = r {
            errors.add(p, e.get_error_message().to_string(), None);
            any = true;
        }
    }
    if any {
        let mut e = WpError::new("plugins_invalid", __(ctx, "One of the plugins is invalid."));
        e.add_data(errors.to_value(), None);
        return Ok(Err(e));
    }
    Ok(Ok(()))
}

/// `deactivate_plugins( $plugins, $silent )` (single site).
pub fn deactivate_plugins(ctx: &Ctx, plugins: &[String], silent: bool) -> RfResult<()> {
    let mut current = php_entries(&get_option(ctx, "active_plugins"));
    let mut do_blog = false;
    for plugin in plugins {
        let plugin = plugin_basename(ctx, plugin.trim());
        if !is_plugin_active(ctx, &plugin) {
            continue;
        }
        if !silent {
            do_action(ctx, "deactivate_plugin", &[json!(plugin), json!(false)]);
        }
        if let Some(i) = current.iter().position(|(_, v)| vs(v) == plugin) {
            do_blog = true;
            current.remove(i);
        }
        if !silent {
            if let Some(p) = ctx.app.plugins.iter().find(|p| p.file() == plugin) {
                p.deactivate(ctx);
            }
            do_action(ctx, &format!("deactivate_{plugin}"), &[json!(false)]);
            do_action(ctx, "deactivated_plugin", &[json!(plugin), json!(false)]);
        }
    }
    if do_blog {
        update_option(ctx, "active_plugins", php_from_entries(current.clone()), None)?;
    }
    Ok(())
}

/// `delete_plugins( $plugins )`: removes the plugin files (`WP_Filesystem` direct method).
/// Uninstall scripts (`uninstall.php`, PHP) cannot run; `uninstall_plugins` registrations of
/// Rust plugins fire `uninstall_{$file}`.
pub fn delete_plugins(ctx: &Ctx, plugins: &[String]) -> RfResult<Result<bool, WpError>> {
    if plugins.is_empty() {
        return Ok(Ok(false));
    }
    let dir = plugin_dir(ctx);
    let mut errors = Vec::new();
    for plugin_file in plugins {
        if is_uninstallable_plugin(ctx, plugin_file) {
            uninstall_plugin(ctx, plugin_file)?;
        }
        do_action(ctx, "delete_plugin", &[json!(plugin_file)]);
        let this = format!("{dir}/{}", plugin_file);
        let slug_dir = dirname(plugin_file);
        let deleted = if slug_dir != "." {
            std::fs::remove_dir_all(format!("{dir}/{slug_dir}")).is_ok()
        } else {
            std::fs::remove_file(&this).is_ok()
        };
        do_action(ctx, "deleted_plugin", &[json!(plugin_file), json!(deleted)]);
        if !deleted {
            errors.push(plugin_file.clone());
            continue;
        }
    }
    wp_clean_plugins_cache(ctx, true)?;
    if !errors.is_empty() {
        let msg = if errors.len() == 1 {
            sprintf(&__(ctx, "Could not fully remove the plugin %s."), &[&errors[0]])
        } else {
            sprintf(&__(ctx, "Could not fully remove the plugins %s."), &[&errors.join(", ")])
        };
        return Ok(Err(WpError::new("could_not_remove_plugin", msg)));
    }
    Ok(Ok(true))
}

/// `uninstall_plugin( $plugin )` (the `uninstall_{$file}` / option half).
pub fn uninstall_plugin(ctx: &Ctx, plugin: &str) -> RfResult<()> {
    let file = plugin_basename(ctx, plugin);
    let un = get_option(ctx, "uninstall_plugins");
    do_action(ctx, "pre_uninstall_plugin", &[json!(plugin), un.clone()]);
    let mut entries = php_entries(&un);
    if let Some(i) = entries.iter().position(|(k, _)| *k == file) {
        entries.remove(i);
        update_option(ctx, "uninstall_plugins", php_from_entries(entries), None)?;
        do_action(ctx, &format!("uninstall_{file}"), &[]);
    }
    Ok(())
}

/// A minimal `WP_Plugin_Dependencies` (from the `Requires Plugins` headers of the installed
/// plugins; no dependency API data, which needs WordPress.org).
#[derive(Default, Clone)]
pub struct PluginDependencies {
    /// plugin file → dependency slugs.
    pub dependencies: IndexMap<String, Vec<String>>,
    /// slug → plugin file.
    pub slugs: IndexMap<String, String>,
    pub plugins: IndexMap<String, PluginData>,
}

impl PluginDependencies {
    /// `WP_Plugin_Dependencies::initialize()`.
    pub fn initialize(ctx: &Ctx) -> Self {
        let plugins = get_plugins(ctx, "");
        let mut deps = IndexMap::new();
        let mut slugs = IndexMap::new();
        for (file, d) in &plugins {
            let slug = if file.contains('/') { dirname(file) } else { file.trim_end_matches(".php").to_string() };
            slugs.insert(slug, file.clone());
            let req = ds(d, "RequiresPlugins");
            if req.trim().is_empty() {
                continue;
            }
            let list: Vec<String> = req.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && *s == sanitize_title(ctx, s)).collect();
            if !list.is_empty() {
                deps.insert(file.clone(), list);
            }
        }
        PluginDependencies { dependencies: deps, slugs, plugins }
    }
    pub fn get_dependency_filepath(&self, slug: &str) -> Option<String> {
        self.slugs.get(slug).cloned()
    }
    pub fn dependency_name(&self, slug: &str) -> String {
        self.slugs.get(slug).and_then(|f| self.plugins.get(f)).map(|d| ds(d, "Name")).unwrap_or_else(|| slug.to_string())
    }
    fn slug_of(&self, file: &str) -> Option<String> {
        self.slugs.iter().find(|(_, f)| *f == file).map(|(s, _)| s.clone())
    }
    pub fn has_dependents(&self, file: &str) -> bool {
        let Some(slug) = self.slug_of(file) else { return false };
        self.dependencies.values().any(|l| l.contains(&slug))
    }
    pub fn has_active_dependents(&self, ctx: &Ctx, file: &str) -> bool {
        let Some(slug) = self.slug_of(file) else { return false };
        self.dependencies.iter().any(|(f, l)| l.contains(&slug) && is_plugin_active(ctx, f))
    }
    pub fn has_dependencies(&self, file: &str) -> bool {
        self.dependencies.contains_key(file)
    }
    pub fn has_unmet_dependencies(&self, ctx: &Ctx, file: &str) -> bool {
        self.dependencies.get(file).is_some_and(|l| l.iter().any(|s| match self.get_dependency_filepath(s) {
            None => true,
            Some(f) => is_plugin_inactive(ctx, &f),
        }))
    }
    pub fn has_circular_dependency(&self, _file: &str) -> bool {
        false
    }
}

/// `deactivated_plugins_notice()` (on `admin_notices`, priority 5): the plugins
/// force-deactivated by a core upgrade, shown once on any screen but plugins.php.
pub fn deactivated_plugins_notice(ctx: &Ctx) -> RfResult<()> {
    if ctx.env().pagenow == "plugins.php" || !rf_models::capabilities::current_user_can(ctx, "activate_plugins", &[]) {
        return Ok(());
    }
    let blog = rf_core::options::get_option(ctx, "wp_force_deactivated_plugins");
    if blog == Value::Bool(false) {
        // Option not in database, add an empty array to avoid extra DB queries on subsequent loads.
        rf_core::options::update_option(ctx, "wp_force_deactivated_plugins", json!([]), Some(false))?;
    }
    if !rf_core::php::truthy(&blog) {
        return Ok(());
    }
    let plugins: Vec<Value> = php_entries(&blog).into_iter().map(|(_, v)| v).collect();
    for plugin in plugins {
        let f = |k: &str| plugin.get(k).map(rf_core::php::to_php_string).unwrap_or_default();
        let set = |k: &str| plugin.get(k).is_some_and(rf_core::php::truthy);
        let explanation = if set("version_compatible") && set("version_deactivated") {
            sprintf(
                &__(ctx, "%1$s %2$s was deactivated due to incompatibility with WordPress %3$s, please upgrade to %1$s %4$s or later."),
                &[&f("plugin_name"), &f("version_deactivated"), rf_core::WP_VERSION, &f("version_compatible")],
            )
        } else {
            let deactivated = if set("version_deactivated") { f("version_deactivated") } else { String::new() };
            sprintf(&__(ctx, "%1$s %2$s was deactivated due to incompatibility with WordPress %3$s."), &[&f("plugin_name"), &deactivated, rf_core::WP_VERSION, &f("version_compatible")])
        };
        let message = format!(
            "<strong>{}</strong><br>{explanation}</p><p><a href=\"{}\">{}</a>",
            sprintf(&__(ctx, "%s plugin deactivated during WordPress upgrade."), &[&f("plugin_name")]),
            esc_url(ctx, &rf_core::links::admin_url(ctx, "plugins.php?plugin_status=inactive")),
            __(ctx, "Go to the Plugins screen")
        );
        rf_admin::template::wp_admin_notice(ctx, &message, &rf_admin::template::NoticeArgs { kind: "warning".into(), ..Default::default() });
    }
    rf_core::options::update_option(ctx, "wp_force_deactivated_plugins", json!([]), Some(false))?;
    Ok(())
}
