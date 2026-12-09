//! Block asset handles (wp-includes/blocks.php + wp-includes/blocks/index.php):
//! `remove_block_asset_path_prefix()`, `generate_block_asset_handle()`,
//! `get_block_asset_url()`, `register_block_script_module_id()`,
//! `register_block_script_handle()`, `register_block_style_handle()`,
//! `register_core_block_style_handles()`.
//!
//! RustFolio cannot call `wp_register_style()`/`wp_register_script()` from this crate (the
//! assets crate is a sibling), so registrations are **recorded** in the boot-time
//! [`BlockAssetRegistry`] with their handle, source file, dependencies, version and extra
//! data; rf-assets registers them with `WP_Styles`/`WP_Scripts`/`WP_Script_Modules`.
//!
//! At request time, assets that rendered blocks need are queued in the per-request
//! [`BlockAssetsUsed`] state (`ctx.st::<BlockAssetsUsed>()`) and, when the
//! [`crate::BlockHookPoints::asset_queue`] hook point is installed, enqueued into the
//! script loader right away (otherwise the integrator merges the state when printing).

use crate::hookpoints::BlockAssetKind;
use crate::php_json::php_values;
use indexmap::IndexMap;
use rf_core::hooks::apply_filters_bool;
use rf_core::{Config, Ctx, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// `remove_block_asset_path_prefix( $asset_handle_or_path )`.
pub fn remove_block_asset_path_prefix(asset_handle_or_path: &str) -> String {
    let Some(path) = asset_handle_or_path.strip_prefix("file:") else {
        return asset_handle_or_path.to_string();
    };
    path.strip_prefix("./").unwrap_or(path).to_string()
}

/// `generate_block_asset_handle( $block_name, $field_name, $index )`.
pub fn generate_block_asset_handle(block_name: &str, field_name: &str, index: usize) -> String {
    if block_name.starts_with("core/") {
        let mut handle = block_name.replace("core/", "wp-block-");
        if field_name.starts_with("editor") {
            handle.push_str("-editor");
        }
        if field_name.starts_with("view") {
            handle.push_str("-view");
        }
        if field_name.to_lowercase().ends_with("scriptmodule") {
            handle.push_str("-script-module");
        }
        if index > 0 {
            handle.push_str(&format!("-{}", index + 1));
        }
        return handle;
    }
    let mapped = match field_name {
        "editorScript" => "editor-script",
        "editorStyle" => "editor-style",
        "script" => "script",
        "style" => "style",
        "viewScript" => "view-script",
        "viewScriptModule" => "view-script-module",
        "viewStyle" => "view-style",
        other => other,
    };
    let mut handle = format!("{}-{}", block_name.replace('/', "-"), mapped);
    if index > 0 {
        handle.push_str(&format!("-{}", index + 1));
    }
    handle
}

/// `wp_normalize_path( realpath( $path ) )` — `None` when the file does not exist.
pub(crate) fn realpath(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// Canonical `ABSPATH . WPINC`.
pub(crate) fn wpinc_dir(cfg: &Config) -> PathBuf {
    let d = cfg.includes_dir();
    realpath(&d).unwrap_or(d)
}

/// `get_block_asset_url( $path )` — the URL of a block asset file, `None` (PHP `false`)
/// for an empty path. Files under wp-includes map to `includes_url()`, files under the
/// themes directory to the theme URL, anything else to `plugins_url()`.
pub fn get_block_asset_url(ctx: &Ctx, path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let wpinc = wpinc_dir(ctx.cfg());
    if let Ok(rel) = path.strip_prefix(&wpinc) {
        return Some(rf_core::links::includes_url(ctx, &format!("/{}", rel.to_string_lossy())));
    }
    let themes = ctx.cfg().themes_dir();
    let themes = realpath(&themes).unwrap_or(themes);
    if let Ok(rel) = path.strip_prefix(&themes) {
        return Some(rf_core::links::content_url(ctx, &format!("themes/{}", rel.to_string_lossy())));
    }
    let plugins = ctx.cfg().plugins_dir();
    let plugins = realpath(&plugins).unwrap_or(plugins);
    let basename = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = match path.strip_prefix(&plugins) {
        Ok(rel) => rel.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        Err(_) => path.parent().map(|p| p.to_string_lossy().trim_start_matches('/').to_string()).unwrap_or_default(),
    };
    Some(rf_core::links::plugins_url(ctx, &basename, &folder))
}

/// `is_admin()`: the request flag once the bootstrap set the request environment (a
/// missing `/wp-admin/nope.php` is served by index.php, outside the admin), otherwise the
/// URL path.
fn request_is_admin(ctx: &Ctx) -> bool {
    let env = ctx.env();
    if !env.pagenow.is_empty() {
        return env.is_admin;
    }
    let path = ctx.req.path.as_str();
    path.starts_with("/wp-admin/") || path == "/wp-admin"
}

/// `wp_should_load_separate_core_block_assets()` for the current request: false in the
/// admin and for REST requests, otherwise the `should_load_separate_core_block_assets`
/// filter (default false; block themes hook it to return true).
pub fn wp_should_load_separate_core_block_assets(ctx: &Ctx) -> bool {
    let path = ctx.req.path.as_str();
    if request_is_admin(ctx) || path.starts_with("/wp-json/") || ctx.req.query("rest_route").is_some() {
        return false;
    }
    apply_filters_bool(ctx, "should_load_separate_core_block_assets", false, &[])
}

/// `wp_should_load_block_assets_on_demand()`.
pub fn wp_should_load_block_assets_on_demand(ctx: &Ctx) -> bool {
    let path = ctx.req.path.as_str();
    if request_is_admin(ctx) || path.starts_with("/wp-json/") || ctx.req.query("rest_route").is_some() {
        return false;
    }
    let v = wp_should_load_separate_core_block_assets(ctx);
    apply_filters_bool(ctx, "should_load_block_assets_on_demand", v, &[])
}

/// A recorded `wp_register_style()` for a block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockStyleAsset {
    /// Style handle.
    pub handle: String,
    /// Source file (URL via [`get_block_asset_url`]); `None` = registered with `src` false.
    pub src_path: Option<PathBuf>,
    /// Dependencies.
    pub deps: Vec<String>,
    /// Version (`None` = `false`, i.e. the WordPress version is used when printing).
    pub ver: Option<String>,
    /// `path` extra data (used for inlining small stylesheets).
    pub path: Option<PathBuf>,
    /// RTL replacement file, if it exists (`rtl` = `replace`, `suffix`, `path` data when `is_rtl()`).
    pub rtl_path: Option<PathBuf>,
    /// Suffix for RTL data (`.min` or ``).
    pub suffix: String,
    /// Registered for a core block (`wp-includes/blocks/`): WordPress registers these
    /// through `register_core_block_style_handles()` / `register_block_style_handle()` only
    /// when core block assets load separately; script loaders that register core block
    /// styles themselves skip them.
    pub is_core: bool,
}

impl BlockStyleAsset {
    /// The `src` URL (PHP `false` → `None`).
    pub fn src_url(&self, ctx: &Ctx) -> Option<String> {
        self.src_path.as_deref().and_then(|p| get_block_asset_url(ctx, p))
    }
}

/// A recorded `wp_register_script()` for a block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockScriptAsset {
    /// Script handle.
    pub handle: String,
    /// Source file.
    pub src_path: Option<PathBuf>,
    /// Dependencies (from the `.asset.php` file).
    pub deps: Vec<String>,
    /// Version (`None` = false).
    pub ver: Option<String>,
    /// Loading strategy (`defer` for `viewScript`).
    pub strategy: Option<String>,
    /// `wp_set_script_translations( $handle, $textdomain )` when it depends on `wp-i18n`.
    pub translations_textdomain: Option<String>,
    /// Registered for a core block (`wp-includes/blocks/`).
    pub is_core: bool,
}

impl BlockScriptAsset {
    /// The `src` URL.
    pub fn src_url(&self, ctx: &Ctx) -> Option<String> {
        self.src_path.as_deref().and_then(|p| get_block_asset_url(ctx, p))
    }
}

/// A recorded `wp_register_script_module()` for a block.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockScriptModuleAsset {
    /// Module id.
    pub id: String,
    /// Source file.
    pub src_path: Option<PathBuf>,
    /// Dependencies: strings or `{id, import}` maps.
    pub deps: Vec<Value>,
    /// Version (`None` = false).
    pub ver: Option<String>,
    /// `fetchpriority` arg (`low` for interactive blocks).
    pub fetchpriority: Option<String>,
    /// `in_footer` arg.
    pub in_footer: bool,
    /// `wp_interactivity()->add_client_navigation_support_to_script_module( $id )`.
    pub client_navigation: bool,
    /// Registered for a core block (`wp-includes/blocks/`).
    pub is_core: bool,
}

impl BlockScriptModuleAsset {
    /// The `src` URL.
    pub fn src_url(&self, ctx: &Ctx) -> Option<String> {
        self.src_path.as_deref().and_then(|p| get_block_asset_url(ctx, p))
    }
}

/// Boot-time record of every asset registered on behalf of block types
/// (`b.registry::<BlockAssetRegistry>()`), consumed by rf-assets.
#[derive(Debug, Clone, Default)]
pub struct BlockAssetRegistry {
    /// Registered styles in registration order.
    pub styles: IndexMap<String, BlockStyleAsset>,
    /// Registered classic scripts.
    pub scripts: IndexMap<String, BlockScriptAsset>,
    /// Registered script modules.
    pub script_modules: IndexMap<String, BlockScriptModuleAsset>,
    /// Style handles registered elsewhere (treated as `wp_style_is( $h, 'registered' )`).
    pub external_style_handles: HashSet<String>,
    /// Script handles registered elsewhere (treated as `wp_script_is( $h, 'registered' )`).
    pub external_script_handles: HashSet<String>,
}

impl BlockAssetRegistry {
    /// `wp_style_is( $handle, 'registered' )`.
    pub fn style_is_registered(&self, handle: &str) -> bool {
        self.styles.contains_key(handle) || self.external_style_handles.contains(handle)
    }
    /// `wp_script_is( $handle, 'registered' )`.
    pub fn script_is_registered(&self, handle: &str) -> bool {
        self.scripts.contains_key(handle) || self.external_script_handles.contains(handle)
    }
    /// A copy without the assets registered for core blocks ([`BlockStyleAsset::is_core`]):
    /// what a script loader that registers core block assets itself still has to register.
    pub fn without_core(&self) -> BlockAssetRegistry {
        let mut r = self.clone();
        r.styles.retain(|_, a| !a.is_core);
        r.scripts.retain(|_, a| !a.is_core);
        r.script_modules.retain(|_, a| !a.is_core);
        r
    }

    /// `WP_Styles::add()` — returns false if the handle already exists.
    pub fn add_style(&mut self, asset: BlockStyleAsset) -> bool {
        if self.style_is_registered(&asset.handle) {
            return false;
        }
        self.styles.insert(asset.handle.clone(), asset);
        true
    }
}

/// Options for asset registration at boot (`SCRIPT_DEBUG`, separate core block assets).
#[derive(Debug, Clone)]
pub struct BlockAssetOptions {
    /// `SCRIPT_DEBUG`
    pub script_debug: bool,
    /// Assumed `wp_should_load_separate_core_block_assets()` at registration time. WordPress
    /// evaluates this per request during `init`; RustFolio registers once at boot assuming
    /// the front end of a block theme (true) and adjusts per request with
    /// [`crate::BlockType::effective_style_handles`].
    pub separate_core_block_assets: bool,
    /// `current_theme_supports( 'wp-block-styles' )` at registration time.
    pub theme_supports_wp_block_styles: bool,
}

impl BlockAssetOptions {
    /// Options from the config (`SCRIPT_DEBUG` constant).
    pub fn from_config(cfg: &Config) -> Self {
        BlockAssetOptions {
            script_debug: cfg.constant_bool("SCRIPT_DEBUG", false),
            separate_core_block_assets: true,
            theme_supports_wp_block_styles: false,
        }
    }
    fn suffix(&self) -> &'static str {
        if self.script_debug { "" } else { ".min" }
    }
}

/// `$metadata[ $field_name ]` resolved for `$index` (string or list); `None` if empty.
fn field_value(metadata: &Value, field_name: &str, index: usize) -> Option<String> {
    let v = metadata.get(field_name)?;
    if crate::php_json::php_empty(v) {
        return None;
    }
    match v {
        Value::Array(_) | Value::Object(_) => {
            let item = php_values(v).get(index).cloned().cloned()?;
            if crate::php_json::php_empty(&item) {
                return None;
            }
            Some(rf_core::php::to_php_string(&item))
        }
        other => Some(rf_core::php::to_php_string(other)),
    }
}

fn metadata_file(metadata: &Value) -> String {
    metadata.get("file").map(rf_core::php::to_php_string).unwrap_or_default()
}

/// Whether a block.json file (or asset) belongs to a core block (`wp-includes/blocks/`).
pub fn is_core_block_path(path: &str) -> bool {
    path.contains("/wp-includes/blocks/")
}

fn dirname(p: &str) -> String {
    match p.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

/// `substr_replace( $path, '.asset.php', -strlen( '.js' ) )`.
fn asset_php_path(script_path: &str) -> String {
    let cut = script_path.len().saturating_sub(3);
    let mut cut = cut;
    while cut > 0 && !script_path.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}.asset.php", &script_path[..cut])
}

fn read_asset_file(path: Option<&Path>) -> Value {
    match path {
        Some(p) => rf_core::phpdata::read_php_data_file(p).unwrap_or(Value::Object(Default::default())),
        None => Value::Object(Default::default()),
    }
}

fn version_of(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(other) => Some(rf_core::php::to_php_string(other)),
    }
}

/// `register_block_script_module_id( $metadata, $field_name, $index )`.
pub fn register_block_script_module_id(reg: &mut BlockAssetRegistry, metadata: &Value, field_name: &str, index: usize) -> Option<String> {
    let module_id = field_value(metadata, field_name, index)?;
    let module_path = remove_block_asset_path_prefix(&module_id);
    if module_id == module_path {
        return Some(module_id);
    }
    let path = dirname(&metadata_file(metadata));
    let asset_raw = format!("{path}/{}", asset_php_path(&module_path));
    let name = metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default();
    let module_id = generate_block_asset_handle(&name, field_name, index);
    let module_asset_path = realpath(Path::new(&asset_raw));
    let module_path_norm = realpath(Path::new(&format!("{path}/{module_path}")));
    let module_asset = read_asset_file(module_asset_path.as_deref());
    let deps = module_asset.get("dependencies").map(|d| php_values(d).into_iter().cloned().collect()).unwrap_or_default();
    let block_version = metadata.get("version");
    let ver = match module_asset.get("version") {
        Some(v) if !v.is_null() => version_of(Some(v)),
        _ => version_of(block_version),
    };
    let supports = metadata.get("supports").and_then(|s| s.get("interactivity"));
    let supports_true = supports == Some(&Value::Bool(true));
    let is_interactive = supports_true || supports.and_then(|s| s.get("interactive")) == Some(&Value::Bool(true));
    let client_nav = supports_true || supports.and_then(|s| s.get("clientNavigation")) == Some(&Value::Bool(true));
    let asset = BlockScriptModuleAsset {
        id: module_id.clone(),
        src_path: module_path_norm,
        deps,
        ver,
        fetchpriority: if is_interactive { Some("low".into()) } else { None },
        in_footer: is_interactive,
        client_navigation: is_interactive && client_nav,
        is_core: is_core_block_path(&metadata_file(metadata)),
    };
    reg.script_modules.entry(module_id.clone()).or_insert(asset);
    Some(module_id)
}

/// `register_block_script_handle( $metadata, $field_name, $index )`.
pub fn register_block_script_handle(reg: &mut BlockAssetRegistry, metadata: &Value, field_name: &str, index: usize) -> Option<String> {
    let handle_or_path = field_value(metadata, field_name, index)?;
    let script_path = remove_block_asset_path_prefix(&handle_or_path);
    if handle_or_path == script_path {
        return Some(handle_or_path);
    }
    let path = dirname(&metadata_file(metadata));
    let asset_raw = format!("{path}/{}", asset_php_path(&script_path));
    let script_asset_path = realpath(Path::new(&asset_raw));
    let script_asset = read_asset_file(script_asset_path.as_deref());
    let name = metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default();
    let handle = match script_asset.get("handle") {
        Some(h) if !h.is_null() => rf_core::php::to_php_string(h),
        _ => generate_block_asset_handle(&name, field_name, index),
    };
    if reg.script_is_registered(&handle) {
        return Some(handle);
    }
    let script_path_norm = realpath(Path::new(&format!("{path}/{script_path}")));
    let deps: Vec<String> = script_asset
        .get("dependencies")
        .map(|d| php_values(d).into_iter().map(rf_core::php::to_php_string).collect())
        .unwrap_or_default();
    let ver = match script_asset.get("version") {
        Some(v) if !v.is_null() => version_of(Some(v)),
        _ => version_of(metadata.get("version")),
    };
    let strategy = if field_name == "viewScript" && script_path_norm.is_some() { Some("defer".to_string()) } else { None };
    let textdomain = metadata.get("textdomain").filter(|t| !crate::php_json::php_empty(t)).map(rf_core::php::to_php_string);
    let translations_textdomain = if textdomain.is_some() && deps.iter().any(|d| d == "wp-i18n") { textdomain } else { None };
    reg.scripts.insert(
        handle.clone(),
        BlockScriptAsset {
            handle: handle.clone(),
            src_path: script_path_norm,
            deps,
            ver,
            strategy,
            translations_textdomain,
            is_core: is_core_block_path(&metadata_file(metadata)),
        },
    );
    Some(handle)
}

/// `register_block_style_handle( $metadata, $field_name, $index )`.
pub fn register_block_style_handle(
    reg: &mut BlockAssetRegistry,
    opts: &BlockAssetOptions,
    wpinc: &Path,
    metadata: &Value,
    field_name: &str,
    index: usize,
) -> Option<String> {
    let style_handle = field_value(metadata, field_name, index)?;
    let name = metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default();
    let style_handle_name = generate_block_asset_handle(&name, field_name, index);
    // If the style handle is already registered, skip re-registering.
    if reg.style_is_registered(&style_handle_name) {
        return Some(style_handle_name);
    }
    let file = metadata.get("file").filter(|f| !f.is_null()).map(rf_core::php::to_php_string);
    let is_core_block = file.as_deref().is_some_and(|f| f.starts_with(&*wpinc.to_string_lossy()));
    // Skip registering individual styles for each core block when a bundled version provided.
    if is_core_block && !opts.separate_core_block_assets {
        return None;
    }
    let mut style_path = remove_block_asset_path_prefix(&style_handle);
    let is_style_handle = style_handle == style_path;
    // Allow only passing style handles for core blocks.
    if is_core_block && !is_style_handle {
        return None;
    }
    // Return the style handle unless it's the first item for every core block that requires special treatment.
    if is_style_handle && !(is_core_block && index == 0) {
        return Some(style_handle);
    }
    let suffix = opts.suffix();
    if is_core_block {
        style_path = if field_name == "editorStyle" { format!("editor{suffix}.css") } else { format!("style{suffix}.css") };
    }
    let file = file.unwrap_or_default();
    let style_path_norm = realpath(Path::new(&format!("{}/{}", dirname(&file), style_path)));
    let block_version = if !is_core_block { version_of(metadata.get("version")) } else { None };
    let version = match (&style_path_norm, opts.script_debug) {
        (Some(p), true) => std::fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs().to_string()),
        _ => block_version,
    };
    let mut asset = BlockStyleAsset {
        handle: style_handle_name.clone(),
        src_path: style_path_norm.clone(),
        deps: Vec::new(),
        ver: version,
        path: None,
        rtl_path: None,
        suffix: suffix.to_string(),
        is_core: is_core_block,
    };
    if let Some(p) = &style_path_norm {
        asset.path = Some(p.clone());
        let ps = p.to_string_lossy();
        let rtl = if is_core_block { ps.replace(&format!("{suffix}.css"), &format!("-rtl{suffix}.css")) } else { ps.replace(".css", "-rtl.css") };
        let rtl = PathBuf::from(rtl);
        if rtl.exists() {
            asset.rtl_path = Some(rtl);
        }
    }
    reg.styles.insert(style_handle_name.clone(), asset);
    Some(style_handle_name)
}

/// `register_core_block_style_handles()` — registers `wp-block-{name}`,
/// `wp-block-{name}-editor` and `wp-block-{name}-theme` for every core block from
/// `blocks-json.php`. `filter_metadata` applies the `block_type_metadata` filter.
pub fn register_core_block_style_handles(
    reg: &mut BlockAssetRegistry,
    opts: &BlockAssetOptions,
    blocks_path: &Path,
    core_blocks_meta: &Value,
    mut filter_metadata: impl FnMut(Value) -> Value,
) {
    if !opts.separate_core_block_assets {
        return;
    }
    let suffix = opts.suffix();
    // glob( BLOCKS_PATH . '**/**.css' ) — one directory level.
    let mut files: HashSet<String> = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(blocks_path) {
        for d in rd.flatten() {
            if !d.path().is_dir() {
                continue;
            }
            let dname = d.file_name().to_string_lossy().into_owned();
            if let Ok(rd2) = std::fs::read_dir(d.path()) {
                for f in rd2.flatten() {
                    let fname = f.file_name().to_string_lossy().into_owned();
                    if fname.ends_with(".css") {
                        files.insert(format!("{dname}/{fname}"));
                    }
                }
            }
        }
    }
    let register_style = |reg: &mut BlockAssetRegistry, name: &str, filename: &str, handle: &str| {
        let style_path = format!("{name}/{filename}{suffix}.css");
        let path = blocks_path.join(&style_path);
        if !files.contains(&style_path) {
            reg.add_style(BlockStyleAsset { handle: handle.to_string(), suffix: suffix.to_string(), is_core: true, ..Default::default() });
            return;
        }
        reg.add_style(BlockStyleAsset { handle: handle.to_string(), src_path: Some(path.clone()), suffix: suffix.to_string(), is_core: true, ..Default::default() });
        // add_data() applies even when add() failed for an existing handle.
        if let Some(a) = reg.styles.get_mut(handle) {
            a.path = Some(path.clone());
            let rtl_file = format!("{name}/{filename}-rtl{suffix}.css");
            if files.contains(&rtl_file) {
                a.rtl_path = Some(blocks_path.join(rtl_file));
            }
        }
    };
    let Some(meta) = core_blocks_meta.as_object() else { return };
    for (name, schema) in meta {
        let mut schema = filter_metadata(schema.clone());
        let obj = crate::php_json::ensure_object(&mut schema);
        if !obj.contains_key("style") || obj["style"].is_null() {
            obj.insert("style".into(), Value::String(format!("wp-block-{name}")));
        }
        if !obj.contains_key("editorStyle") || obj["editorStyle"].is_null() {
            obj.insert("editorStyle".into(), Value::String(format!("wp-block-{name}-editor")));
        }
        register_style(reg, name, "theme", &format!("wp-block-{name}-theme"));
        for (field, filename) in [("style", "style"), ("editorStyle", "editor")] {
            let handle = &obj[field];
            if handle.is_array() || handle.is_object() {
                continue;
            }
            let handle = rf_core::php::to_php_string(handle);
            register_style(reg, name, filename, &handle);
        }
    }
}

/// Per-request queues of block assets enqueued while rendering blocks
/// (`wp_enqueue_script()` / `wp_enqueue_style()` / `wp_enqueue_script_module()` calls in
/// `WP_Block::render()`). rf-assets merges these into its own queues when printing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockAssetsUsed {
    /// Enqueued style handles (in order).
    pub styles: Vec<String>,
    /// Enqueued script handles.
    pub scripts: Vec<String>,
    /// Enqueued script module ids.
    pub script_modules: Vec<String>,
}

fn enqueue_into(list: &mut Vec<String>, handle: &str) {
    if !list.iter().any(|h| h == handle) {
        list.push(handle.to_string());
    }
}

fn queue_of(used: &mut BlockAssetsUsed, kind: BlockAssetKind) -> &mut Vec<String> {
    match kind {
        BlockAssetKind::Style => &mut used.styles,
        BlockAssetKind::Script => &mut used.scripts,
        BlockAssetKind::ScriptModule => &mut used.script_modules,
    }
}

fn enqueue_kind(ctx: &Ctx, kind: BlockAssetKind, handle: &str) {
    if let Some(q) = crate::hookpoints::asset_queue(ctx) {
        // Already in the script loader's queue: the queue does not change (what
        // `WP_Block::render()` compares to find the assets of an empty block).
        if q.is_enqueued(ctx, kind, handle) {
            return;
        }
        q.enqueue(ctx, kind, handle);
    }
    enqueue_into(queue_of(&mut ctx.st::<BlockAssetsUsed>().borrow_mut(), kind), handle);
}

fn dequeue_kind(ctx: &Ctx, kind: BlockAssetKind, handle: &str) {
    queue_of(&mut ctx.st::<BlockAssetsUsed>().borrow_mut(), kind).retain(|h| h != handle);
    if let Some(q) = crate::hookpoints::asset_queue(ctx) {
        q.dequeue(ctx, kind, handle);
    }
}

/// `wp_enqueue_style( $handle )` into the block asset queue.
pub fn enqueue_block_style(ctx: &Ctx, handle: &str) {
    enqueue_kind(ctx, BlockAssetKind::Style, handle)
}
/// `wp_enqueue_script( $handle )` into the block asset queue.
pub fn enqueue_block_script(ctx: &Ctx, handle: &str) {
    enqueue_kind(ctx, BlockAssetKind::Script, handle)
}
/// `wp_enqueue_script_module( $id )` into the block asset queue.
pub fn enqueue_block_script_module(ctx: &Ctx, id: &str) {
    enqueue_kind(ctx, BlockAssetKind::ScriptModule, id)
}
/// `wp_dequeue_style( $handle )`.
pub fn dequeue_block_style(ctx: &Ctx, handle: &str) {
    dequeue_kind(ctx, BlockAssetKind::Style, handle)
}
/// `wp_dequeue_script( $handle )`.
pub fn dequeue_block_script(ctx: &Ctx, handle: &str) {
    dequeue_kind(ctx, BlockAssetKind::Script, handle)
}
/// `wp_dequeue_script_module( $id )`.
pub fn dequeue_block_script_module(ctx: &Ctx, id: &str) {
    dequeue_kind(ctx, BlockAssetKind::ScriptModule, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles() {
        assert_eq!(generate_block_asset_handle("core/image", "style", 0), "wp-block-image");
        assert_eq!(generate_block_asset_handle("core/image", "editorStyle", 0), "wp-block-image-editor");
        assert_eq!(generate_block_asset_handle("core/image", "viewScriptModule", 0), "wp-block-image-view-script-module");
        assert_eq!(generate_block_asset_handle("core/image", "viewScript", 1), "wp-block-image-view-2");
        assert_eq!(generate_block_asset_handle("my/block", "viewScriptModule", 0), "my-block-view-script-module");
        assert_eq!(generate_block_asset_handle("my/block", "editorStyle", 2), "my-block-editor-style-3");
        assert_eq!(remove_block_asset_path_prefix("file:./index.js"), "index.js");
        assert_eq!(remove_block_asset_path_prefix("file:index.js"), "index.js");
        assert_eq!(remove_block_asset_path_prefix("wp-element"), "wp-element");
        assert_eq!(asset_php_path("build/view.js"), "build/view.asset.php");
    }
}
