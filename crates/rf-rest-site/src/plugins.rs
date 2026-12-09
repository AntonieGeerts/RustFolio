//! `WP_REST_Plugins_Controller` (class-wp-rest-plugins-controller.php) and the plugin
//! helpers of wp-admin/includes/plugin.php it needs (`get_plugins()`, `get_plugin_data()`,
//! `_get_plugin_data_markup_translate()`, activation / deactivation / deletion).
//!
//! PHP plugins never run in RustFolio: the plugin list is read from the plugin files'
//! headers in `wp-content/plugins` (like WordPress), plus the compiled-in Rust plugins
//! (`rf_core::plugin::Plugin`) whose file is not on disk. Activation stores the
//! `active_plugins` option and runs the Rust plugin's activation hook.

use crate::base::*;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::hooks::do_action;
use rf_core::options::{get_option, update_option};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_rest::controller::{RestController, SchemaCache, base_collection_params};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RouteArgs};
use std::rc::Rc;

/// `WP_REST_Plugins_Controller::PATTERN`.
pub const PATTERN: &str = "[^.\\/]+(?:\\/[^.\\/]+)?";

/// One plugin's header data (`get_plugin_data()` result, plus `_file`).
pub type PluginData = Map<String, Value>;

const HEADERS: &[(&str, &str)] = &[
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

/// `plugin_basename( $file )`.
pub fn plugin_basename(ctx: &Ctx, file: &str) -> String {
    let file = file.replace('\\', "/");
    let plugin_dir = ctx.cfg().plugins_dir().to_string_lossy().replace('\\', "/");
    let mu_dir = ctx.cfg().content_dir().join("mu-plugins").to_string_lossy().replace('\\', "/");
    let mut f = file.as_str();
    for d in [plugin_dir.as_str(), mu_dir.as_str()] {
        let p = format!("{d}/");
        if let Some(rest) = f.strip_prefix(p.as_str()) {
            f = rest;
            break;
        }
    }
    f.trim_matches('/').to_string()
}

/// `validate_file( $file )` (no allowed list).
pub fn validate_file(file: &str) -> i32 {
    if file.is_empty() {
        return 0;
    }
    if file.contains("..") && file.replace('\\', "/").split('/').any(|p| p == "..") {
        return 1;
    }
    if file.contains("./") {
        return 1;
    }
    if file.len() > 1 && file.as_bytes()[1] == b':' {
        return 2;
    }
    0
}

/// `get_plugin_data( $plugin_file, false, false )`.
pub fn get_plugin_data_raw(ctx: &Ctx, path: &str) -> PluginData {
    let headers = rf_l10n::get_file_data(ctx, path, HEADERS, "plugin");
    let mut data: PluginData = headers.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
    let s = |d: &PluginData, k: &str| d.get(k).map(to_php_string).unwrap_or_default();
    if s(&data, "Network").is_empty() && !s(&data, "_sitewide").is_empty() {
        let v = data.get("_sitewide").cloned().unwrap_or(Value::Null);
        data.insert("Network".into(), v);
    }
    let network = s(&data, "Network").to_lowercase() == "true";
    data.insert("Network".into(), Value::Bool(network));
    data.shift_remove("_sitewide");
    if s(&data, "TextDomain").is_empty() {
        let base = plugin_basename(ctx, path);
        let slug = match base.rfind('/') {
            Some(i) => base[..i].to_string(),
            None => ".".to_string(),
        };
        if slug != "." && !slug.contains('/') {
            data.insert("TextDomain".into(), Value::String(slug));
        }
    }
    let name = data.get("Name").cloned().unwrap_or(Value::Null);
    let author = data.get("Author").cloned().unwrap_or(Value::Null);
    data.insert("Title".into(), name);
    data.insert("AuthorName".into(), author);
    data
}

/// PHP `strnatcasecmp()`.
fn strnatcasecmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        while ai.peek().is_some_and(|c| c.is_whitespace()) {
            ai.next();
        }
        while bi.peek().is_some_and(|c| c.is_whitespace()) {
            bi.next();
        }
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// `get_plugins()`: plugin file (relative to `WP_PLUGIN_DIR`) → header data.
pub fn get_plugins(ctx: &Ctx) -> IndexMap<String, PluginData> {
    let root = ctx.cfg().plugins_dir();
    let mut files: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&root) {
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                if let Ok(sub) = std::fs::read_dir(&p) {
                    let mut subs: Vec<_> = sub.flatten().collect();
                    subs.sort_by_key(|e| e.file_name());
                    for s in subs {
                        let sn = s.file_name().to_string_lossy().into_owned();
                        if !sn.starts_with('.') && sn.ends_with(".php") {
                            files.push(format!("{name}/{sn}"));
                        }
                    }
                }
            } else if name.ends_with(".php") {
                files.push(name);
            }
        }
    }
    let mut out: Vec<(String, PluginData)> = Vec::new();
    for f in files {
        let path = format!("{}/{f}", root.to_string_lossy());
        let data = get_plugin_data_raw(ctx, &path);
        if data.get("Name").is_none_or(|v| !truthy(v)) {
            continue;
        }
        out.push((plugin_basename(ctx, &f), data));
    }
    // Compiled-in plugins whose file is not on disk.
    for p in ctx.app.plugins.iter() {
        if out.iter().any(|(f, _)| f == p.file()) {
            continue;
        }
        let h = p.header();
        let mut d = Map::new();
        for (k, v) in [
            ("Name", h.name.clone()),
            ("PluginURI", h.plugin_uri),
            ("Version", h.version),
            ("Description", h.description),
            ("Author", h.author.clone()),
            ("AuthorURI", h.author_uri),
            ("TextDomain", h.text_domain),
            ("DomainPath", String::new()),
        ] {
            d.insert(k.into(), json!(v));
        }
        d.insert("Network".into(), json!(h.network));
        for (k, v) in [("RequiresWP", h.requires_wp), ("RequiresPHP", h.requires_php), ("UpdateURI", String::new()), ("RequiresPlugins", String::new())] {
            d.insert(k.into(), json!(v));
        }
        d.insert("Title".into(), json!(h.name));
        d.insert("AuthorName".into(), json!(h.author));
        out.push((p.file().to_string(), d));
    }
    out.sort_by(|a, b| {
        let na = a.1.get("Name").map(to_php_string).unwrap_or_default();
        let nb = b.1.get("Name").map(to_php_string).unwrap_or_default();
        strnatcasecmp(&na, &nb)
    });
    out.into_iter().collect()
}

static ALLOWED_IN_LINKS: Lazy<Value> = Lazy::new(|| json!({"abbr": {"title": true}, "acronym": {"title": true}, "code": true, "em": true, "strong": true}));
static ALLOWED: Lazy<Value> = Lazy::new(|| {
    let mut v = ALLOWED_IN_LINKS.clone();
    v["a"] = json!({"href": true, "title": true});
    v
});

/// `_get_plugin_data_markup_translate( $plugin_file, $plugin_data, $markup, $translate )`.
pub fn get_plugin_data_markup_translate(ctx: &Ctx, plugin_file: &str, data: &PluginData, markup: bool, translate: bool) -> PluginData {
    use rf_formatting::kses::{AllowedHtml, wp_kses};
    let plugin_file = plugin_basename(ctx, plugin_file);
    let mut d = data.clone();
    let s = |d: &PluginData, k: &str| d.get(k).map(to_php_string).unwrap_or_default();
    if translate {
        let mut textdomain = s(&d, "TextDomain");
        if !textdomain.is_empty() {
            if !rf_l10n::is_textdomain_loaded(ctx, &textdomain) {
                let dir = match plugin_file.rfind('/') {
                    Some(i) => plugin_file[..i].to_string(),
                    None => ".".to_string(),
                };
                let rel = format!("{dir}{}", s(&d, "DomainPath"));
                rf_l10n::load_plugin_textdomain(ctx, &textdomain, None, Some(&rel));
            }
        } else if plugin_file.rsplit('/').next() == Some("hello.php") {
            textdomain = "default".into();
        }
        if !textdomain.is_empty() {
            for f in ["Name", "PluginURI", "Description", "Author", "AuthorURI", "Version"] {
                if d.get(f).is_some_and(truthy) {
                    let v = rf_l10n::translate(ctx, &s(&d, f), &textdomain);
                    d.insert(f.into(), json!(v));
                }
            }
        }
    }
    let name = wp_kses(ctx, &s(&d, "Name"), AllowedHtml::Html(&ALLOWED_IN_LINKS), &[]);
    let author = wp_kses(ctx, &s(&d, "Author"), AllowedHtml::Html(&ALLOWED), &[]);
    let mut description = wp_kses(ctx, &s(&d, "Description"), AllowedHtml::Html(&ALLOWED), &[]);
    let version = wp_kses(ctx, &s(&d, "Version"), AllowedHtml::Html(&ALLOWED), &[]);
    let plugin_uri = rf_formatting::escape::esc_url(ctx, &s(&d, "PluginURI"));
    let author_uri = rf_formatting::escape::esc_url(ctx, &s(&d, "AuthorURI"));
    let mut title = name.clone();
    let author_name = author.clone();
    let mut author_out = author.clone();
    if markup {
        if !plugin_uri.is_empty() && !name.is_empty() {
            title = format!("<a href=\"{plugin_uri}\">{name}</a>");
        }
        if !author_uri.is_empty() && !author.is_empty() {
            author_out = format!("<a href=\"{author_uri}\">{author}</a>");
        }
        description = rf_formatting::texturize::wptexturize(ctx, &description);
        if !author_out.is_empty() {
            let fmt = format!(" <cite>{}</cite>", tr(ctx, "By %s."));
            description.push_str(&fmt.replacen("%s", &author_out, 1));
        }
    }
    d.insert("Name".into(), json!(name));
    d.insert("Author".into(), json!(author_out));
    d.insert("Description".into(), json!(description));
    d.insert("Version".into(), json!(version));
    d.insert("PluginURI".into(), json!(plugin_uri));
    d.insert("AuthorURI".into(), json!(author_uri));
    d.insert("Title".into(), json!(title));
    d.insert("AuthorName".into(), json!(author_name));
    d
}

/// `is_plugin_active( $plugin )`.
pub fn is_plugin_active(ctx: &Ctx, plugin: &str) -> bool {
    rf_core::plugin::is_plugin_active(ctx, plugin)
}

fn active_plugins(ctx: &Ctx) -> Vec<String> {
    rf_rest::util::array_values(&get_option(ctx, "active_plugins")).iter().map(to_php_string).collect()
}

/// `activate_plugin( $plugin )` (single site, no redirect, no sandbox).
pub fn activate_plugin(ctx: &Ctx, plugin: &str) -> RfResult<Result<(), WpError>> {
    let plugin = plugin_basename(ctx, plugin.trim());
    let mut current = active_plugins(ctx);
    if let Err(e) = validate_plugin(ctx, &plugin) {
        return Ok(Err(e));
    }
    if !current.contains(&plugin) {
        do_action(ctx, "activate_plugin", &[json!(plugin), json!(false)]);
        if let Some(p) = ctx.app.plugins.iter().find(|p| p.file() == plugin) {
            p.activate(ctx);
        }
        do_action(ctx, &format!("activate_{plugin}"), &[json!(false)]);
        current.push(plugin.clone());
        current.sort();
        update_option(ctx, "active_plugins", json!(current), None)?;
        do_action(ctx, "activated_plugin", &[json!(plugin), json!(false)]);
    }
    Ok(Ok(()))
}

/// `validate_plugin( $plugin )`.
pub fn validate_plugin(ctx: &Ctx, plugin: &str) -> Result<(), WpError> {
    if validate_file(plugin) != 0 {
        return Err(WpError::new("plugin_invalid", tr(ctx, "Invalid plugin path.")));
    }
    let path = ctx.cfg().plugins_dir().join(plugin);
    let compiled = ctx.app.plugins.iter().any(|p| p.file() == plugin);
    if !path.is_file() && !compiled {
        return Err(WpError::new("plugin_not_found", tr(ctx, "Plugin file does not exist.")));
    }
    if !get_plugins(ctx).contains_key(plugin) {
        return Err(WpError::new("no_plugin_header", tr(ctx, "The plugin does not have a valid header.")));
    }
    Ok(())
}

/// `deactivate_plugins( $plugins, $silent = false )` (single site).
pub fn deactivate_plugins(ctx: &Ctx, plugins: &[String]) -> RfResult<()> {
    let mut current = active_plugins(ctx);
    let mut do_blog = false;
    for plugin in plugins {
        let plugin = plugin_basename(ctx, plugin.trim());
        if !current.contains(&plugin) {
            continue;
        }
        do_action(ctx, "deactivate_plugin", &[json!(plugin), json!(false)]);
        if let Some(p) = ctx.app.plugins.iter().find(|p| p.file() == plugin) {
            p.deactivate(ctx);
        }
        current.retain(|p| *p != plugin);
        do_blog = true;
        do_action(ctx, &format!("deactivate_{plugin}"), &[json!(false)]);
        do_action(ctx, "deactivated_plugin", &[json!(plugin), json!(false)]);
    }
    if do_blog {
        let v: Vec<Value> = current.into_iter().map(Value::String).collect();
        update_option(ctx, "active_plugins", Value::Array(v), None)?;
    }
    Ok(())
}

/// `WP_REST_Plugins_Controller`.
#[derive(Default)]
pub struct PluginsController {
    schema: SchemaCache,
}

fn status_enum() -> Value {
    json!(["inactive", "active"])
}

impl RestController for PluginsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "plugins".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "plugin",
            "type": "object",
            "properties": {
                "plugin": {"description": t("The plugin file."), "type": "string", "pattern": PATTERN, "readonly": true, "context": ["view", "edit", "embed"]},
                "status": {"description": t("The plugin activation status."), "type": "string", "enum": status_enum(), "context": ["view", "edit", "embed"]},
                "name": {"description": t("The plugin name."), "type": "string", "readonly": true, "context": ["view", "edit", "embed"]},
                "plugin_uri": {"description": t("The plugin's website address."), "type": "string", "format": "uri", "readonly": true, "context": ["view", "edit"]},
                "author": {"description": t("The plugin author."), "type": "string", "readonly": true, "context": ["view", "edit"]},
                "author_uri": {"description": t("Plugin author's website address."), "type": "string", "format": "uri", "readonly": true, "context": ["view", "edit"]},
                "description": {"description": t("The plugin description."), "type": "object", "readonly": true, "context": ["view", "edit"], "properties": {
                    "raw": {"description": t("The raw plugin description."), "type": "string"},
                    "rendered": {"description": t("The plugin description formatted for display."), "type": "string"}
                }},
                "version": {"description": t("The plugin version number."), "type": "string", "readonly": true, "context": ["view", "edit"]},
                "network_only": {"description": t("Whether the plugin can only be activated network-wide."), "type": "boolean", "readonly": true, "context": ["view", "edit", "embed"]},
                "requires_wp": {"description": t("Minimum required version of WordPress."), "type": "string", "readonly": true, "context": ["view", "edit", "embed"]},
                "requires_php": {"description": t("Minimum required version of PHP."), "type": "string", "readonly": true, "context": ["view", "edit", "embed"]},
                "textdomain": {"description": t("The plugin's text domain."), "type": "string", "readonly": true, "context": ["view", "edit"]}
            }
        })
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut p = base_collection_params(self, ctx);
        if let Some(Value::Object(c)) = p.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        p.insert(
            "status".into(),
            json!({"description": tr(ctx, "Limits results to plugins with the given status."), "type": "array", "items": {"type": "string", "enum": status_enum()}}),
        );
        p.shift_remove("page");
        p.shift_remove("per_page");
        p
    }
}

impl PluginsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let get = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        let create = ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(args(json!({
            "slug": {"type": "string", "required": true, "description": tr(ctx, "WordPress.org plugin directory slug."), "pattern": "[\\w\\-]+"},
            "status": {"description": tr(ctx, "The plugin activation status."), "type": "string", "enum": status_enum(), "default": "inactive"}
        })));
        route(ctx, "wp/v2", "/plugins", RouteArgs::new(vec![get, create]).schema_rc(public_schema_cb(self)));

        let get = ep(self, READABLE, Self::get_item, Self::get_item_permissions_check);
        let upd = ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))));
        let del = ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check);
        let mut ra = RouteArgs::new(vec![get, upd, del]).schema_rc(public_schema_cb(self));
        ra.args.insert("context".into(), RestArg::new(self.get_context_param(ctx, json!({"default": "view"}))));
        ra.args.insert(
            "plugin".into(),
            RestArg::new(json!({"type": "string", "pattern": PATTERN}))
                .validate_with(|ctx, v, _, _| {
                    let Value::String(file) = v else { return Ok(Value::Bool(false)) };
                    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"[^./]+(?:/[^./]+)?").unwrap());
                    if !RE.is_match(file) {
                        return Ok(Value::Bool(false));
                    }
                    Ok(Value::Bool(validate_file(&plugin_basename(ctx, file)) == 0))
                })
                .sanitize_with(|ctx, v, _, _| {
                    let s = rf_formatting::sanitize::sanitize_text_field(ctx, &format!("{}.php", to_php_string(v)));
                    Ok(json!(plugin_basename(ctx, &s)))
                }),
        );
        route(ctx, "wp/v2", &format!("/plugins/(?P<plugin>{PATTERN})"), ra);
    }

    fn denied(ctx: &Ctx, code: &str, msg: &str) -> RfResult<bool> {
        err(code, tr(ctx, msg), auth_code(ctx))
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        if !can(ctx, "activate_plugins") {
            return Self::denied(ctx, "rest_cannot_view_plugins", "Sorry, you are not allowed to manage plugins for this site.");
        }
        Ok(true)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut out = Vec::new();
        for (file, mut data) in get_plugins(ctx) {
            if self.check_read_permission(ctx, &file).is_err() {
                continue;
            }
            data.insert("_file".into(), json!(file));
            if !self.does_plugin_match_request(ctx, request, &data) {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &data, request)?;
            out.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if !can(ctx, "activate_plugins") {
            return Self::denied(ctx, "rest_cannot_view_plugin", "Sorry, you are not allowed to manage plugins for this site.");
        }
        self.check_read_permission(ctx, &param(request, "plugin"))?;
        Ok(true)
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let data = self.get_plugin_data(ctx, &param(request, "plugin"))?;
        self.prepare_item_for_response(ctx, &data, request)
    }

    fn check_read_permission(&self, ctx: &Ctx, plugin: &str) -> RfResult<()> {
        if !self.is_plugin_installed(ctx, plugin) {
            return err("rest_plugin_not_found", tr(ctx, "Plugin not found."), 404);
        }
        Ok(())
    }

    fn is_plugin_installed(&self, ctx: &Ctx, plugin: &str) -> bool {
        ctx.cfg().plugins_dir().join(plugin).exists() || (!plugin.is_empty() && ctx.app.plugins.iter().any(|p| p.file() == plugin))
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if !can(ctx, "install_plugins") {
            return Self::denied(ctx, "rest_cannot_install_plugin", "Sorry, you are not allowed to install plugins on this site.");
        }
        if param(request, "status") != "inactive" && !can(ctx, "activate_plugins") {
            return Self::denied(ctx, "rest_cannot_activate_plugin", "Sorry, you are not allowed to activate plugins.");
        }
        Ok(true)
    }

    /// `create_item()`: installs from WordPress.org. `plugins_api()` is ported (so offline
    /// sites get WordPress' error); RustFolio cannot install PHP plugins, so a successful
    /// lookup ends with `unable_to_determine_installed_plugin`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let slug = request.get_param("slug");
        let mut a = Map::new();
        a.insert("slug".into(), slug);
        a.insert("fields".into(), json!({"sections": false, "language_packs": true}));
        match crate::wporg::plugins_api(ctx, "plugin_information", a) {
            Err(mut e) => {
                let status = if e.get_error_message().contains("Plugin not found.") { 404 } else { 500 };
                e.add_data(json!({"status": status}), None);
                wp_err(e)
            }
            Ok(_) => err("unable_to_determine_installed_plugin", tr(ctx, "Unable to determine what plugin was installed."), 500),
        }
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if !can(ctx, "activate_plugins") {
            return Self::denied(ctx, "rest_cannot_manage_plugins", "Sorry, you are not allowed to manage plugins for this site.");
        }
        let plugin = param(request, "plugin");
        self.check_read_permission(ctx, &plugin)?;
        let status = self.get_plugin_status(ctx, &plugin);
        let new = request.get_param("status");
        if truthy(&new) && to_php_string(&new) != status {
            self.plugin_status_permission_check(ctx, &plugin, &to_php_string(&new))?;
        }
        Ok(true)
    }

    /// `update_item()`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let plugin = param(request, "plugin");
        let data = self.get_plugin_data(ctx, &plugin)?;
        let status = self.get_plugin_status(ctx, &plugin);
        let new = request.get_param("status");
        if truthy(&new) && to_php_string(&new) != status {
            self.handle_plugin_status(ctx, &plugin, &to_php_string(&new), &status)?;
        }
        if let Err(e) = self.update_additional_fields_for_object(ctx, &Value::Object(data.clone()), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        self.prepare_item_for_response(ctx, &data, request)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if !can(ctx, "activate_plugins") {
            return Self::denied(ctx, "rest_cannot_manage_plugins", "Sorry, you are not allowed to manage plugins for this site.");
        }
        if !can(ctx, "delete_plugins") {
            return Self::denied(ctx, "rest_cannot_manage_plugins", "Sorry, you are not allowed to delete plugins for this site.");
        }
        self.check_read_permission(ctx, &param(request, "plugin"))?;
        Ok(true)
    }

    /// `delete_item()`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let plugin = param(request, "plugin");
        let data = self.get_plugin_data(ctx, &plugin)?;
        if is_plugin_active(ctx, &plugin) {
            return err("rest_cannot_delete_active_plugin", tr(ctx, "Cannot delete an active plugin. Please deactivate it first."), 400);
        }
        let prepared = self.prepare_item_for_response(ctx, &data, request)?;
        if let Err(e) = delete_plugins(ctx, &[plugin])? {
            let mut e = e;
            e.add_data(json!({"status": 500}), None);
            return wp_err(e);
        }
        Ok(RestResponse::new(json!({"deleted": true, "previous": prepared.get_data().clone()})))
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &PluginData, request: &RestRequest) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let file = item.get("_file").map(to_php_string).unwrap_or_default();
        let item = get_plugin_data_markup_translate(ctx, &file, item, false, true);
        let marked = get_plugin_data_markup_translate(ctx, &file, &item, true, true);
        let g = |k: &str| item.get(k).cloned().unwrap_or(Value::Null);
        let data = json!({
            "plugin": file.strip_suffix(".php").map(str::to_string).unwrap_or_else(|| file.chars().take(file.chars().count().saturating_sub(4)).collect()),
            "status": self.get_plugin_status(ctx, &file),
            "name": g("Name"),
            "plugin_uri": g("PluginURI"),
            "author": g("Author"),
            "author_uri": g("AuthorURI"),
            "description": {"raw": g("Description"), "rendered": marked.get("Description").cloned().unwrap_or(Value::Null)},
            "version": g("Version"),
            "network_only": g("Network"),
            "requires_wp": g("RequiresWP"),
            "requires_php": g("RequiresPHP"),
            "textdomain": g("TextDomain"),
        });
        let data = self.add_additional_fields_to_object(ctx, data, request)?;
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let base = &file[..file.len().saturating_sub(4)];
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/plugins/{base}"))));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_plugin", response, Value::Object(item), request))
    }

    fn get_plugin_data(&self, ctx: &Ctx, plugin: &str) -> RfResult<PluginData> {
        let plugins = get_plugins(ctx);
        let Some(d) = plugins.get(plugin) else {
            return err("rest_plugin_not_found", tr(ctx, "Plugin not found."), 404);
        };
        let mut d = d.clone();
        d.insert("_file".into(), json!(plugin));
        Ok(d)
    }

    fn get_plugin_status(&self, ctx: &Ctx, plugin: &str) -> String {
        if is_plugin_active(ctx, plugin) { "active".into() } else { "inactive".into() }
    }

    fn plugin_status_permission_check(&self, ctx: &Ctx, plugin: &str, new_status: &str) -> RfResult<()> {
        if (new_status == "active" || new_status == "network-active") && !rf_models::capabilities::current_user_can(ctx, "activate_plugin", &[json!(plugin)]) {
            Self::denied(ctx, "rest_cannot_activate_plugin", "Sorry, you are not allowed to activate this plugin.")?;
        }
        if new_status == "inactive" && !rf_models::capabilities::current_user_can(ctx, "deactivate_plugin", &[json!(plugin)]) {
            Self::denied(ctx, "rest_cannot_deactivate_plugin", "Sorry, you are not allowed to deactivate this plugin.")?;
        }
        Ok(())
    }

    fn handle_plugin_status(&self, ctx: &Ctx, plugin: &str, new_status: &str, current_status: &str) -> RfResult<()> {
        if new_status == "inactive" {
            deactivate_plugins(ctx, &[plugin.to_string()])?;
            return Ok(());
        }
        if new_status == "active" && current_status == "network-active" {
            return Ok(());
        }
        if let Err(mut e) = activate_plugin(ctx, plugin)? {
            e.add_data(json!({"status": 500}), None);
            return wp_err(e);
        }
        Ok(())
    }

    fn does_plugin_match_request(&self, ctx: &Ctx, request: &RestRequest, item: &PluginData) -> bool {
        let search = param(request, "search");
        if truthy(&request.get_param("search")) {
            let matched = item.values().any(|f| match f {
                Value::String(s) => rf_formatting::phpfn::strip_tags(s).contains(&search),
                _ => false,
            });
            if !matched {
                return false;
            }
        }
        let status = request.get_param("status");
        if truthy(&status) {
            let st = self.get_plugin_status(ctx, &item.get("_file").map(to_php_string).unwrap_or_default());
            if !rf_rest::util::array_values(&status).iter().any(|v| v.as_str() == Some(st.as_str())) {
                return false;
            }
        }
        true
    }
}

/// `delete_plugins( $plugins )` (direct filesystem): runs the uninstall hooks, removes the
/// plugin files and the plugin from the `uninstall_plugins` option.
pub fn delete_plugins(ctx: &Ctx, plugins: &[String]) -> RfResult<Result<(), WpError>> {
    let root = ctx.cfg().plugins_dir();
    let mut errors = Vec::new();
    for plugin in plugins {
        do_action(ctx, "delete_plugin", &[json!(plugin)]);
        let path = root.join(plugin);
        let dir = std::path::Path::new(plugin).parent().filter(|p| !p.as_os_str().is_empty());
        let removed = match dir {
            Some(d) => std::fs::remove_dir_all(root.join(d)).is_ok(),
            None => std::fs::remove_file(&path).is_ok(),
        };
        do_action(ctx, "deleted_plugin", &[json!(plugin), json!(removed)]);
        if !removed {
            errors.push(plugin.clone());
        }
    }
    let uninstall = get_option(ctx, "uninstall_plugins");
    if let Value::Object(mut m) = uninstall {
        let before = m.len();
        for p in plugins {
            m.shift_remove(p);
        }
        if m.len() != before {
            update_option(ctx, "uninstall_plugins", Value::Object(m), None)?;
        }
    }
    if !errors.is_empty() {
        let msg = if errors.len() == 1 {
            rf_rest::util::sprintf(&tr(ctx, "Could not fully remove the plugin %s."), &[&errors[0]])
        } else {
            rf_rest::util::sprintf(&tr(ctx, "Could not fully remove the plugins %s."), &[&errors.join(", ")])
        };
        return Ok(Err(WpError::new("could_not_remove_plugin", msg)));
    }
    Ok(Ok(()))
}
