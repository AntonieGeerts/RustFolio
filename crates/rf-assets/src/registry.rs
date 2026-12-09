//! Boot-time registry: core asset data read once from the web root, the prebuilt
//! `WP_Scripts`/`WP_Styles` templates and the per-request initializer lists (the Rust
//! equivalent of hooking `wp_default_scripts` / `wp_default_styles`).

use crate::dependencies::Dependency;
use crate::script_modules::{ModuleArgs, ModuleDependency, WpScriptModules};
use crate::scripts::WpScripts;
use crate::styles::WpStyles;
use crate::{default_packages, default_scripts, default_styles, env};
use rf_core::{AppBuilder, Ctx, Value};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

/// One entry of `wp-includes/assets/script-loader-packages.php`.
#[derive(Debug, Clone, Default)]
pub struct PackageAsset {
    pub file: String,
    pub dependencies: Vec<String>,
    pub version: String,
    pub module_dependencies: Option<Value>,
}

/// One entry of `wp-includes/assets/script-modules-packages.php`.
#[derive(Debug, Clone, Default)]
pub struct ModuleAsset {
    pub file: String,
    pub version: Value,
    pub module_dependencies: Vec<ModuleDependency>,
}

/// Core files read once at boot.
#[derive(Debug, Clone, Default)]
pub struct CoreData {
    /// `ABSPATH` (web root with a trailing slash).
    pub abspath: String,
    pub packages: Vec<PackageAsset>,
    pub modules: Vec<ModuleAsset>,
    /// `blocks/blocks-json.php` (block folder name → block.json schema).
    pub core_blocks_meta: Vec<(String, Value)>,
    /// `glob( BLOCKS_PATH . '**/**.css' )` relative to `BLOCKS_PATH`.
    pub block_css_files: HashSet<String>,
    /// `wp_get_view_transitions_admin_css()`.
    pub view_transitions_admin_css: String,
    /// Contents of `wp-includes/js/wp-emoji-loader{suffix}.js`.
    pub emoji_loader: String,
}

impl CoreData {
    /// Read the core asset files below `web_root`.
    pub fn load(web_root: &Path, script_debug: bool) -> CoreData {
        let suffix = if script_debug { "" } else { ".min" };
        let inc = web_root.join("wp-includes");
        let mut d = CoreData {
            abspath: format!("{}/", web_root.to_string_lossy().trim_end_matches('/')),
            ..Default::default()
        };

        match rf_core::phpdata::read_php_data_file(&inc.join("assets/script-loader-packages.php")) {
            Ok(Value::Object(m)) => {
                for (file, data) in m {
                    let deps = match data.get("dependencies") {
                        Some(Value::Array(a)) => {
                            a.iter().map(rf_core::php::to_php_string).collect()
                        }
                        Some(Value::Object(o)) => {
                            o.values().map(rf_core::php::to_php_string).collect()
                        }
                        _ => Vec::new(),
                    };
                    let version = data
                        .get("version")
                        .map(rf_core::php::to_php_string)
                        .unwrap_or_default();
                    let md = data
                        .get("module_dependencies")
                        .cloned()
                        .filter(rf_core::php::truthy);
                    d.packages.push(PackageAsset {
                        file,
                        dependencies: deps,
                        version,
                        module_dependencies: md,
                    });
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("rf-assets: cannot read script-loader-packages.php: {e:?}"),
        }

        match rf_core::phpdata::read_php_data_file(&inc.join("assets/script-modules-packages.php"))
        {
            Ok(Value::Object(m)) => {
                for (file, data) in m {
                    let deps = match data.get("module_dependencies") {
                        Some(Value::Array(a)) => {
                            a.iter().filter_map(ModuleDependency::from_value).collect()
                        }
                        Some(Value::Object(o)) => o
                            .values()
                            .filter_map(ModuleDependency::from_value)
                            .collect(),
                        _ => Vec::new(),
                    };
                    let version = data.get("version").cloned().unwrap_or(Value::Bool(false));
                    d.modules.push(ModuleAsset {
                        file,
                        version,
                        module_dependencies: deps,
                    });
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("rf-assets: cannot read script-modules-packages.php: {e:?}"),
        }

        let blocks = inc.join("blocks");
        match rf_core::phpdata::read_php_data_file(&blocks.join("blocks-json.php")) {
            Ok(Value::Object(m)) => d.core_blocks_meta = m.into_iter().collect(),
            Ok(_) => {}
            Err(e) => tracing::warn!("rf-assets: cannot read blocks-json.php: {e:?}"),
        }
        if let Ok(rd) = std::fs::read_dir(&blocks) {
            for dir in rd.flatten() {
                if !dir.path().is_dir() {
                    continue;
                }
                let name = dir.file_name().to_string_lossy().into_owned();
                if let Ok(files) = std::fs::read_dir(dir.path()) {
                    for f in files.flatten() {
                        let fname = f.file_name().to_string_lossy().into_owned();
                        if fname.ends_with(".css") && !fname.starts_with('.') {
                            d.block_css_files.insert(format!("{name}/{fname}"));
                        }
                    }
                }
            }
        }

        d.view_transitions_admin_css = std::fs::read_to_string(
            web_root.join(format!("wp-admin/css/view-transitions{suffix}.css")),
        )
        .unwrap_or_default();
        d.emoji_loader =
            std::fs::read_to_string(inc.join(format!("js/wp-emoji-loader{suffix}.js")))
                .unwrap_or_default();
        d
    }
}

/// Per-request initializer for `$wp_scripts` (runs when the instance is created).
pub type ScriptsInit = Arc<dyn Fn(&Ctx, &mut WpScripts) + Send + Sync>;
/// Per-request initializer for `$wp_styles`.
pub type StylesInit = Arc<dyn Fn(&Ctx, &mut WpStyles) + Send + Sync>;
/// Per-request initializer for `$wp_script_modules`.
pub type ModulesInit = Arc<dyn Fn(&Ctx, &mut WpScriptModules) + Send + Sync>;

/// The boot-time asset registry (one per App).
#[derive(Default)]
pub struct AssetsRegistry {
    pub data: Arc<CoreData>,
    /// Template for front-end requests.
    pub front_scripts: Option<WpScripts>,
    /// Template for `is_admin()` requests (adds the admin-only handles).
    pub admin_scripts: Option<WpScripts>,
    pub styles: Option<WpStyles>,
    scripts_inits: Vec<(i32, String, ScriptsInit)>,
    styles_inits: Vec<(i32, String, StylesInit)>,
    modules_inits: Vec<(i32, String, ModulesInit)>,
}

fn insert_sorted<T>(list: &mut Vec<(i32, String, T)>, priority: i32, id: &str, f: T) {
    if let Some(e) = list.iter_mut().find(|e| e.1 == id && e.0 == priority) {
        e.2 = f;
        return;
    }
    let pos = list
        .iter()
        .position(|e| e.0 > priority)
        .unwrap_or(list.len());
    list.insert(pos, (priority, id.to_string(), f));
}

/// Register a `wp_default_scripts` callback (`f(ctx, &mut $wp_scripts)`); defaults run at 10.
pub fn add_scripts_initializer(
    b: &mut AppBuilder,
    id: &str,
    priority: i32,
    f: impl Fn(&Ctx, &mut WpScripts) + Send + Sync + 'static,
) {
    insert_sorted(
        &mut b.registry::<AssetsRegistry>().scripts_inits,
        priority,
        id,
        Arc::new(f) as ScriptsInit,
    );
}

/// Register a `wp_default_styles` callback; defaults run at 10 (classic on-demand at 0).
pub fn add_styles_initializer(
    b: &mut AppBuilder,
    id: &str,
    priority: i32,
    f: impl Fn(&Ctx, &mut WpStyles) + Send + Sync + 'static,
) {
    insert_sorted(
        &mut b.registry::<AssetsRegistry>().styles_inits,
        priority,
        id,
        Arc::new(f) as StylesInit,
    );
}

/// Register a callback run when `$wp_script_modules` is created (defaults at 10).
pub fn add_modules_initializer(
    b: &mut AppBuilder,
    id: &str,
    priority: i32,
    f: impl Fn(&Ctx, &mut WpScriptModules) + Send + Sync + 'static,
) {
    insert_sorted(
        &mut b.registry::<AssetsRegistry>().modules_inits,
        priority,
        id,
        Arc::new(f) as ModulesInit,
    );
}

/// Build the templates and install the default initializers (called by `crate::register`).
pub fn build(b: &mut AppBuilder) {
    let script_debug = b.cfg.constant_bool("SCRIPT_DEBUG", false);
    let sfx = if script_debug { "" } else { ".min" };
    let dsfx = ".min";
    let data = Arc::new(CoreData::load(&b.cfg.web_root.clone(), script_debug));

    let make_scripts = |is_admin: bool| {
        // Same order as the `wp_default_scripts` action: wp_default_scripts, wp_default_packages.
        let mut s = WpScripts::new();
        default_scripts::wp_default_scripts_static(&mut s, sfx, dsfx, is_admin);
        default_packages::wp_default_packages_vendor_static(&mut s, sfx);
        default_packages::wp_register_development_scripts(&mut s, script_debug, false);
        default_packages::wp_register_tinymce_placeholders(&mut s);
        default_packages::wp_default_packages_scripts_static(&mut s, &data, sfx);
        s
    };
    let front = make_scripts(false);
    let admin = make_scripts(true);
    let mut styles = WpStyles::new();
    default_styles::wp_default_styles_static(&mut styles, sfx, &data.abspath);

    {
        let r = b.registry::<AssetsRegistry>();
        r.data = data;
        r.front_scripts = Some(front);
        r.admin_scripts = Some(admin);
        r.styles = Some(styles);
    }

    add_scripts_initializer(b, "wp_default_scripts", 10, |ctx, s| {
        default_scripts::wp_default_scripts_request(ctx, s);
    });
    add_scripts_initializer(b, "wp_default_packages", 10, |ctx, s| {
        default_packages::wp_default_packages_vendor_request(ctx, s);
        default_packages::wp_register_tinymce_scripts(ctx, s, false);
        default_packages::wp_default_packages_scripts_request(ctx, s);
        default_packages::wp_default_packages_inline_scripts(ctx, s);
    });
    add_styles_initializer(
        b,
        "wp_load_classic_theme_block_styles_on_demand",
        0,
        |ctx, _s| {
            crate::loader::wp_load_classic_theme_block_styles_on_demand(ctx);
        },
    );
    add_styles_initializer(b, "wp_default_styles", 10, |ctx, s| {
        default_styles::wp_default_styles_request(ctx, s);
    });
    // `add_action( 'wp_default_scripts', 'wp_default_script_modules' )`: the default modules are
    // registered when `$wp_scripts` is instantiated.
    add_scripts_initializer(b, "wp_default_script_modules", 10, |ctx, _s| {
        let rc = crate::script_modules::wp_script_modules(ctx);
        let Ok(mut m) = rc.try_borrow_mut() else {
            ctx.st::<crate::script_modules::PendingDefaultModules>()
                .borrow_mut()
                .0 = true;
            return;
        };
        wp_default_script_modules(ctx, &mut m);
    });
}

/// The boot data (empty when `register()` was not called).
pub fn core_data(ctx: &Ctx) -> Arc<CoreData> {
    ctx.reg::<AssetsRegistry>()
        .map(|r| r.data.clone())
        .unwrap_or_default()
}

/// A fresh copy of the scripts template for this request.
pub fn scripts_template(ctx: &Ctx) -> WpScripts {
    let Some(r) = ctx.reg::<AssetsRegistry>() else {
        return WpScripts::new();
    };
    let t = if env::is_admin(ctx) {
        &r.admin_scripts
    } else {
        &r.front_scripts
    };
    t.clone().unwrap_or_else(WpScripts::new)
}

/// A fresh copy of the styles template for this request.
pub fn styles_template(ctx: &Ctx) -> WpStyles {
    ctx.reg::<AssetsRegistry>()
        .and_then(|r| r.styles.clone())
        .unwrap_or_default()
}

/// Run the `wp_default_scripts` initializers.
pub fn run_scripts_initializers(ctx: &Ctx, s: &mut WpScripts) {
    let Some(r) = ctx.reg::<AssetsRegistry>() else {
        return;
    };
    for (_, _, f) in &r.scripts_inits {
        f(ctx, s);
    }
}

/// Run the `wp_default_styles` initializers.
pub fn run_styles_initializers(ctx: &Ctx, s: &mut WpStyles) {
    let Some(r) = ctx.reg::<AssetsRegistry>() else {
        return;
    };
    for (_, _, f) in &r.styles_inits {
        f(ctx, s);
    }
}

/// Run the script-module initializers.
pub fn run_modules_initializers(ctx: &Ctx, m: &mut WpScriptModules) {
    let Some(r) = ctx.reg::<AssetsRegistry>() else {
        return;
    };
    for (_, _, f) in &r.modules_inits {
        f(ctx, m);
    }
}

static MODULE_ID_RE: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?:/index)?(?:\.min)?\.js$").unwrap());

/// `wp_default_script_modules()`.
pub fn wp_default_script_modules(ctx: &Ctx, m: &mut WpScriptModules) {
    let suffix = env::wp_scripts_get_suffix(ctx, "");
    let data = core_data(ctx);
    for asset in &data.modules {
        let id = format!("@wordpress/{}", MODULE_ID_RE.replace(&asset.file, ""));
        let mut args = ModuleArgs::default();
        if id.starts_with("@wordpress/interactivity")
            || id.starts_with("@wordpress/block-library")
            || id == "@wordpress/a11y"
        {
            args.fetchpriority = Some("low".into());
            args.in_footer = true;
        }
        if id.starts_with("@wordpress/block-library") {
            crate::script_modules::add_client_navigation_support_to_script_module(ctx, &id);
        }
        let file_name =
            if asset.file.starts_with("vips/") || asset.file == "video-conversion/worker.js" {
                asset.file.replace(".js", ".min.js")
            } else if !suffix.is_empty() {
                asset.file.replace(".js", &format!("{suffix}.js"))
            } else {
                asset.file.clone()
            };
        let path = default_scripts::includes_url_scheme(
            ctx,
            &format!("js/dist/script-modules/{file_name}"),
            None,
        );
        m.register(
            &id,
            &path,
            asset.module_dependencies.clone(),
            asset.version.clone(),
            args,
        );
    }
}

/// Snapshot of a registered dependency (for callers outside the crate).
pub fn registered_script(ctx: &Ctx, handle: &str) -> Option<Dependency> {
    crate::scripts::with_scripts(ctx, None, |s| s.registered(handle).cloned())
}
