//! `wp_default_styles()`, `register_core_block_style_handles()`, the admin color schemes
//! and `wp_style_loader_src()`.

use crate::env::{self, _x};
use crate::styles::WpStyles;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};

/// `wp_default_styles()` package styles: package → deps.
const PACKAGE_STYLES: &[(&str, &[&str])] = &[
    ("block-editor", &["wp-components", "wp-preferences"]),
    ("block-library", &[]),
    ("block-directory", &[]),
    ("theme", &[]),
    ("base-styles", &[]),
    ("components", &["wp-theme"]),
    ("commands", &["wp-components"]),
    (
        "edit-post",
        &[
            "wp-components",
            "wp-block-editor",
            "wp-editor",
            "wp-edit-blocks",
            "wp-block-library",
            "wp-commands",
            "wp-preferences",
        ],
    ),
    (
        "editor",
        &[
            "wp-components",
            "wp-block-editor",
            "wp-reusable-blocks",
            "wp-patterns",
            "wp-preferences",
            "wp-media-utils",
        ],
    ),
    ("format-library", &[]),
    ("list-reusable-blocks", &["wp-components"]),
    ("media-utils", &["wp-components"]),
    ("reusable-blocks", &["wp-components"]),
    ("patterns", &["wp-components"]),
    ("preferences", &["wp-components"]),
    ("nux", &["wp-components"]),
    ("widgets", &["wp-components"]),
    (
        "edit-widgets",
        &[
            "wp-widgets",
            "wp-block-editor",
            "wp-editor",
            "wp-edit-blocks",
            "wp-block-library",
            "wp-patterns",
            "wp-preferences",
        ],
    ),
    (
        "customize-widgets",
        &[
            "wp-widgets",
            "wp-block-editor",
            "wp-editor",
            "wp-edit-blocks",
            "wp-block-library",
            "wp-patterns",
            "wp-preferences",
        ],
    ),
    (
        "edit-site",
        &[
            "wp-components",
            "wp-block-editor",
            "wp-editor",
            "wp-edit-blocks",
            "wp-commands",
            "wp-preferences",
        ],
    ),
];

/// Handles that get `rtl => replace` (+ `suffix`).
pub const RTL_STYLES: &[&str] = &[
    "common",
    "forms",
    "admin-menu",
    "dashboard",
    "list-tables",
    "edit",
    "revisions",
    "media",
    "themes",
    "about",
    "nav-menus",
    "widgets",
    "site-icon",
    "l10n",
    "install",
    "wp-color-picker",
    "customize-controls",
    "customize-widgets",
    "customize-nav-menus",
    "customize-preview",
    "login",
    "site-health",
    "wp-empty-template-alert",
    "buttons",
    "admin-bar",
    "wp-auth-check",
    "editor-buttons",
    "media-views",
    "wp-pointer",
    "wp-jquery-ui-dialog",
    "wp-block-template-skip-link",
    "wp-reset-editor-styles",
    "wp-editor-classic-layout-styles",
    "wp-block-library-theme",
    "wp-theme",
    "wp-edit-blocks",
    "wp-block-editor",
    "wp-block-library",
    "wp-block-directory",
    "wp-commands",
    "wp-components",
    "wp-customize-widgets",
    "wp-edit-post",
    "wp-edit-site",
    "wp-edit-widgets",
    "wp-editor",
    "wp-format-library",
    "wp-list-reusable-blocks",
    "wp-media-utils",
    "wp-reusable-blocks",
    "wp-patterns",
    "wp-nux",
    "wp-widgets",
    "deprecated-media",
    "farbtastic",
];

/// The request-independent part of `wp_default_styles()`.
pub fn wp_default_styles_static(st: &mut WpStyles, suffix: &str, abspath: &str) {
    st.default_dirs = vec!["/wp-admin/".into(), "/wp-includes/css/".into()];
    st.default_version = env::wp_version().to_string();
    st.add(
        "colors",
        Value::Bool(true),
        &["wp-admin", "buttons"],
        Value::Bool(false),
        Value::Null,
    );

    let a = |st: &mut WpStyles, h: &str, src: String, deps: &[&str]| {
        st.add_simple(h, &src, deps, None);
    };
    a(
        st,
        "wp-tooltip",
        format!("/wp-admin/css/wp-tooltip{suffix}.css"),
        &["dashicons"],
    );
    for (h, f) in [
        ("common", "common"),
        ("forms", "forms"),
        ("admin-menu", "admin-menu"),
        ("dashboard", "dashboard"),
        ("list-tables", "list-tables"),
        ("edit", "edit"),
        ("revisions", "revisions"),
        ("media", "media"),
        ("themes", "themes"),
        ("about", "about"),
        ("nav-menus", "nav-menus"),
    ] {
        a(st, h, format!("/wp-admin/css/{f}{suffix}.css"), &[]);
    }
    a(
        st,
        "widgets",
        format!("/wp-admin/css/widgets{suffix}.css"),
        &["wp-pointer"],
    );
    a(
        st,
        "site-icon",
        format!("/wp-admin/css/site-icon{suffix}.css"),
        &[],
    );
    a(st, "l10n", format!("/wp-admin/css/l10n{suffix}.css"), &[]);
    a(
        st,
        "code-editor",
        format!("/wp-admin/css/code-editor{suffix}.css"),
        &["wp-codemirror"],
    );
    a(
        st,
        "site-health",
        format!("/wp-admin/css/site-health{suffix}.css"),
        &[],
    );
    st.add_simple(
        "wp-admin",
        "",
        &[
            "dashicons",
            "common",
            "forms",
            "admin-menu",
            "dashboard",
            "list-tables",
            "edit",
            "revisions",
            "media",
            "themes",
            "about",
            "nav-menus",
            "widgets",
            "site-icon",
            "l10n",
            "wp-base-styles",
            "wp-tooltip",
        ],
        None,
    );
    a(
        st,
        "login",
        format!("/wp-admin/css/login{suffix}.css"),
        &[
            "dashicons",
            "buttons",
            "forms",
            "l10n",
            "wp-base-styles",
            "wp-tooltip",
        ],
    );
    a(
        st,
        "install",
        format!("/wp-admin/css/install{suffix}.css"),
        &["dashicons", "buttons", "forms", "l10n", "wp-base-styles"],
    );
    a(
        st,
        "wp-color-picker",
        format!("/wp-admin/css/color-picker{suffix}.css"),
        &[],
    );
    a(
        st,
        "customize-controls",
        format!("/wp-admin/css/customize-controls{suffix}.css"),
        &["wp-admin", "colors", "imgareaselect"],
    );
    a(
        st,
        "customize-widgets",
        format!("/wp-admin/css/customize-widgets{suffix}.css"),
        &["wp-admin", "colors"],
    );
    a(
        st,
        "customize-nav-menus",
        format!("/wp-admin/css/customize-nav-menus{suffix}.css"),
        &["wp-admin", "colors"],
    );

    a(
        st,
        "buttons",
        format!("/wp-includes/css/buttons{suffix}.css"),
        &[],
    );
    a(
        st,
        "dashicons",
        format!("/wp-includes/css/dashicons{suffix}.css"),
        &[],
    );

    a(
        st,
        "admin-bar",
        format!("/wp-includes/css/admin-bar{suffix}.css"),
        &["dashicons"],
    );
    a(
        st,
        "wp-auth-check",
        format!("/wp-includes/css/wp-auth-check{suffix}.css"),
        &["dashicons"],
    );
    a(
        st,
        "editor-buttons",
        format!("/wp-includes/css/editor{suffix}.css"),
        &["dashicons"],
    );
    a(
        st,
        "media-views",
        format!("/wp-includes/css/media-views{suffix}.css"),
        &["buttons", "dashicons", "wp-mediaelement"],
    );
    a(
        st,
        "wp-pointer",
        format!("/wp-includes/css/wp-pointer{suffix}.css"),
        &["dashicons"],
    );
    a(
        st,
        "customize-preview",
        format!("/wp-includes/css/customize-preview{suffix}.css"),
        &["dashicons"],
    );
    a(
        st,
        "wp-empty-template-alert",
        format!("/wp-includes/css/wp-empty-template-alert{suffix}.css"),
        &[],
    );
    let skip = format!("wp-includes/css/wp-block-template-skip-link{suffix}.css");
    a(st, "wp-block-template-skip-link", format!("/{skip}"), &[]);
    st.add_data(
        "wp-block-template-skip-link",
        "path",
        json!(format!("{abspath}{skip}")),
    );

    st.add_simple(
        "imgareaselect",
        "/wp-includes/js/imgareaselect/imgareaselect.css",
        &[],
        Some("0.9.8"),
    );
    a(
        st,
        "wp-jquery-ui-dialog",
        format!("/wp-includes/css/jquery-ui-dialog{suffix}.css"),
        &["dashicons"],
    );
    st.add_simple(
        "mediaelement",
        "/wp-includes/js/mediaelement/mediaelementplayer-legacy.min.css",
        &[],
        Some("4.2.17"),
    );
    a(
        st,
        "wp-mediaelement",
        format!("/wp-includes/js/mediaelement/wp-mediaelement{suffix}.css"),
        &["mediaelement"],
    );
    st.add_simple(
        "thickbox",
        "/wp-includes/js/thickbox/thickbox.css",
        &["dashicons"],
        None,
    );
    st.add_simple(
        "wp-codemirror",
        "/wp-includes/js/codemirror/codemirror.min.css",
        &[],
        Some("5.65.20"),
    );

    a(
        st,
        "deprecated-media",
        format!("/wp-admin/css/deprecated-media{suffix}.css"),
        &[],
    );
    st.add_simple(
        "farbtastic",
        &format!("/wp-admin/css/farbtastic{suffix}.css"),
        &[],
        Some("1.3u1"),
    );
    st.add_simple(
        "jcrop",
        "/wp-includes/js/jcrop/jquery.Jcrop.min.css",
        &[],
        Some("0.9.15"),
    );
    st.add_simple("colors-fresh", "", &["wp-admin", "buttons"], None);
    // `open-sans` and `wp-editor-font` sources depend on translations: set per request.
    st.add_simple("open-sans", "", &[], None);
    st.add_simple("wp-embed-template-ie", "", &[], None);
    st.add_data(
        "wp-embed-template-ie",
        "conditional",
        json!("_required-conditional-dependency_"),
    );
    st.add_simple("wp-editor-font", "", &[], None);
    let theme = format!("wp-includes/css/dist/block-library/theme{suffix}.css");
    a(st, "wp-block-library-theme", format!("/{theme}"), &[]);
    st.add_data(
        "wp-block-library-theme",
        "path",
        json!(format!("{abspath}{theme}")),
    );
    let classic = format!("wp-includes/css/classic-themes{suffix}.css");
    a(st, "classic-theme-styles", format!("/{classic}"), &[]);
    st.add_data(
        "classic-theme-styles",
        "path",
        json!(format!("{abspath}{classic}")),
    );
    a(
        st,
        "wp-reset-editor-styles",
        format!("/wp-includes/css/dist/block-library/reset{suffix}.css"),
        &["common", "forms"],
    );
    a(
        st,
        "wp-editor-classic-layout-styles",
        format!("/wp-includes/css/dist/edit-post/classic{suffix}.css"),
        &[],
    );
    a(
        st,
        "wp-block-editor-content",
        format!("/wp-includes/css/dist/block-editor/content{suffix}.css"),
        &["wp-components"],
    );
    // `wp-edit-blocks` deps depend on the theme: completed per request.
    a(
        st,
        "wp-edit-blocks",
        format!("/wp-includes/css/dist/block-library/editor{suffix}.css"),
        &[],
    );
    st.add_simple("wp-view-transitions-admin", "", &[], None);

    for (package, deps) in PACKAGE_STYLES {
        let handle = format!("wp-{package}");
        let path = match *package {
            "base-styles" => format!("/wp-includes/css/dist/base-styles/admin-schemes{suffix}.css"),
            "theme" => format!("/wp-includes/css/dist/theme/design-tokens{suffix}.css"),
            _ => format!("/wp-includes/css/dist/{package}/style{suffix}.css"),
        };
        a(st, &handle, path.clone(), deps);
        st.add_data(&handle, "path", json!(format!("{abspath}{path}")));
    }

    for h in RTL_STYLES {
        st.add_data(h, "rtl", json!("replace"));
        if !suffix.is_empty() {
            st.add_data(h, "suffix", json!(suffix));
        }
    }
}

/// The request-dependent part of `wp_default_styles()`.
pub fn wp_default_styles_request(ctx: &Ctx, st: &mut WpStyles) {
    let suffix = env::wp_scripts_get_suffix(ctx, "");
    let abspath = crate::registry::core_data(ctx).abspath.clone();
    st.base_url = rf_core::links::site_url(ctx, "");
    st.content_url = ctx
        .cfg()
        .constant("WP_CONTENT_URL")
        .unwrap_or("")
        .to_string();
    st.default_version = env::wp_version().to_string();
    st.text_direction = if env::is_rtl(ctx) {
        "rtl".into()
    } else {
        "ltr".into()
    };
    st.default_dirs = vec!["/wp-admin/".into(), "/wp-includes/css/".into()];

    // Open Sans.
    let mut open_sans = String::new();
    if _x(ctx, "on", "Open Sans font: on or off") != "off" {
        let mut subsets = "latin,latin-ext".to_string();
        match _x(
            ctx,
            "no-subset",
            "Open Sans font: add new subset (greek, cyrillic, vietnamese)",
        )
        .as_str()
        {
            "cyrillic" => subsets.push_str(",cyrillic,cyrillic-ext"),
            "greek" => subsets.push_str(",greek,greek-ext"),
            "vietnamese" => subsets.push_str(",vietnamese"),
            _ => {}
        }
        open_sans = format!(
            "https://fonts.googleapis.com/css?family=Open+Sans:300italic,400italic,600italic,300,400,600&subset={subsets}&display=fallback"
        );
    }
    set_src(st, "open-sans", &open_sans);

    let font_family = _x(
        ctx,
        "Noto Serif:400,400i,700,700i",
        "Google Font Name and Variants",
    );
    let fonts_url = if font_family != "off" {
        format!(
            "https://fonts.googleapis.com/css?family={}",
            rf_core::util::urlencode(&font_family)
        )
    } else {
        String::new()
    };
    set_src(st, "wp-editor-font", &fonts_url);

    let mut edit_blocks = vec![
        "wp-theme",
        "wp-base-styles",
        "wp-components",
        "wp-reset-editor-styles",
        "wp-block-library",
        "wp-block-editor-content",
    ];
    if !env::wp_theme_has_theme_json(ctx) {
        edit_blocks.push("wp-editor-classic-layout-styles");
    }
    if env::current_theme_supports(ctx, "wp-block-styles") && !env::has_editor_styles(ctx) {
        edit_blocks.push("wp-block-library-theme");
    }
    if let Some(d) = st.deps.get_mut("wp-edit-blocks") {
        d.deps = edit_blocks.iter().map(|s| s.to_string()).collect();
    }

    let css = crate::registry::core_data(ctx)
        .view_transitions_admin_css
        .clone();
    st.add_inline_style("wp-view-transitions-admin", &css);

    if crate::loader::wp_should_load_separate_core_block_assets(ctx) {
        let path = format!("/wp-includes/css/dist/block-library/common{suffix}.css");
        set_src(st, "wp-block-library", &path);
        st.add_data(
            "wp-block-library",
            "path",
            json!(format!("{abspath}{path}")),
        );
    }
}

fn set_src(st: &mut WpStyles, handle: &str, src: &str) {
    if let Some(d) = st.deps.get_mut(handle) {
        d.src = if src.is_empty() {
            Value::Bool(false)
        } else {
            json!(src)
        };
    }
}

/// One `register_style()` call of `register_core_block_style_handles()`: the item a fresh
/// registration inserts (with its data), and the `wp_style_add_data()` calls to replay
/// when the handle was already registered.
#[derive(Debug, Clone)]
struct CoreBlockStyleOp {
    handle: String,
    dep: std::sync::Arc<crate::dependencies::Dependency>,
    data: Vec<(&'static str, Value)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CoreBlockStylesKey {
    blocks_url: String,
    suffix: String,
    rtl: bool,
    abspath: String,
}

/// App-level cache of the registrations `register_core_block_style_handles()` makes,
/// keyed by everything they depend on (blocks URL, script suffix, text direction,
/// `ABSPATH`): built on the first request and copied (shared items) on every later one.
/// Registered by [`crate::register`]; without it every call builds the list afresh.
#[derive(Default)]
pub struct CoreBlockStyleTemplates {
    cache: std::sync::Mutex<std::collections::HashMap<CoreBlockStylesKey, std::sync::Arc<Vec<CoreBlockStyleOp>>>>,
}

impl CoreBlockStyleTemplates {
    /// Drop the cached registrations (e.g. after the core block metadata changed).
    pub fn clear(&self) {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether `block_type_metadata` holds only callbacks that leave `style`/`editorStyle`
/// unchanged (core's `wp_migrate_old_typography_shape`), so the unfiltered metadata gives
/// the same handles.
fn block_type_metadata_is_style_neutral(ctx: &Ctx) -> bool {
    ctx.hooks
        .borrow()
        .callback_ids("block_type_metadata")
        .iter()
        .all(|(id, _)| id == "wp_migrate_old_typography_shape")
}

fn build_core_block_style_ops(ctx: &Ctx, key: &CoreBlockStylesKey, filter_meta: bool) -> Vec<CoreBlockStyleOp> {
    let data = crate::registry::core_data(ctx);
    let CoreBlockStylesKey { blocks_url, suffix, rtl, abspath } = key;
    let blocks_path = format!("{abspath}wp-includes/blocks/");
    let mut ops: Vec<CoreBlockStyleOp> = Vec::new();
    let mut array_handles: Vec<(String, Option<Value>, Option<Value>)> = Vec::new();
    let mut register_style = |name: &str, filename: &str, handle: &str| {
        let style_path = format!("{name}/{filename}{suffix}.css");
        if !data.block_css_files.contains(&style_path) {
            let dep = crate::dependencies::Dependency::new(handle, Value::Bool(false), vec![], Value::Bool(false), Value::Null);
            ops.push(CoreBlockStyleOp { handle: handle.to_string(), dep: std::sync::Arc::new(dep), data: vec![] });
            return;
        }
        let mut dep = crate::dependencies::Dependency::new(
            handle,
            json!(format!("{blocks_url}{style_path}")),
            vec![],
            Value::Bool(false),
            Value::Null,
        );
        let path = format!("{blocks_path}{style_path}");
        let mut data_ops: Vec<(&'static str, Value)> = vec![("path", json!(path))];
        let rtl_file = format!("{name}/{filename}-rtl{suffix}.css");
        if *rtl && data.block_css_files.contains(&rtl_file) {
            data_ops.push(("rtl", json!("replace")));
            data_ops.push(("suffix", json!(suffix)));
            data_ops.push(("path", json!(path.replace(&format!("{suffix}.css"), &format!("-rtl{suffix}.css")))));
        }
        for (k, v) in &data_ops {
            dep.add_data(k, v.clone());
        }
        ops.push(CoreBlockStyleOp { handle: handle.to_string(), dep: std::sync::Arc::new(dep), data: data_ops });
    };
    for (name, schema) in &data.core_blocks_meta {
        let filtered;
        let schema = if filter_meta {
            filtered = apply_filters(ctx, "block_type_metadata", schema.clone(), &[]);
            &filtered
        } else {
            schema
        };
        let style = schema.get("style").cloned().unwrap_or_else(|| json!(format!("wp-block-{name}")));
        let editor_style = schema
            .get("editorStyle")
            .cloned()
            .unwrap_or_else(|| json!(format!("wp-block-{name}-editor")));
        register_style(name, "theme", &format!("wp-block-{name}-theme"));
        for (handle, filename) in [(style, "style"), (editor_style, "editor")] {
            if handle.is_array() || handle.is_object() {
                continue;
            }
            register_style(name, filename, &rf_core::php::to_php_string(&handle));
        }
        array_handles.push((name.clone(), schema.get("style").cloned(), schema.get("editorStyle").cloned()));
    }
    // A core block whose `style`/`editorStyle` is an array is skipped above; its first
    // item is registered later by `register_block_style_handle( $metadata, $field, 0 )`
    // (block registration, `init`@10) under the generated handle with the block's own
    // stylesheet (e.g. core/post-comments-form → `wp-block-post-comments-form`).
    let mut via_wp_register_style = Vec::new();
    for (name, style, editor_style) in array_handles {
        for (field, filename, suffix) in [(style, "style", ""), (editor_style, "editor", "-editor")] {
            let Some(Value::Array(items)) = field else { continue };
            let Some(first) = items.first().filter(|v| rf_core::php::truthy(v)) else { continue };
            if rf_core::php::to_php_string(first).starts_with("file:") {
                continue; // "Allow only passing style handles for core blocks."
            }
            let handle = format!("wp-block-{name}{suffix}");
            register_style(&name, filename, &handle);
            via_wp_register_style.push(handle);
        }
    }
    // wp_register_style()'s default `$media = 'all'` (WP_Styles::add() above passes none).
    for op in ops.iter_mut().filter(|o| via_wp_register_style.contains(&o.handle)) {
        std::sync::Arc::make_mut(&mut op.dep).args = json!("all");
    }
    ops
}

/// `register_core_block_style_handles()` (hooked to `init` at priority 9).
///
/// The registrations are built once per App (see [`CoreBlockStyleTemplates`]) and copied
/// into the request's `$wp_styles` (shared, copy-on-write items), unless a
/// `block_type_metadata` filter other than core's is present (then every block's metadata
/// is filtered, as in WordPress).
pub fn register_core_block_style_handles(ctx: &Ctx) {
    if !crate::loader::wp_should_load_separate_core_block_assets(ctx) {
        return;
    }
    sync_core_block_css_files_transient(ctx);
    let key = CoreBlockStylesKey {
        blocks_url: crate::default_scripts::includes_url_scheme(ctx, "blocks/", None),
        suffix: env::wp_scripts_get_suffix(ctx, "").to_string(),
        rtl: env::is_rtl(ctx),
        abspath: crate::registry::core_data(ctx).abspath.clone(),
    };
    let cacheable = !has_filter(ctx, "block_type_metadata") || block_type_metadata_is_style_neutral(ctx);
    let ops = match ctx.reg::<CoreBlockStyleTemplates>().filter(|_| cacheable) {
        Some(templates) => {
            let cached = templates.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
            match cached {
                Some(ops) => ops,
                None => {
                    let ops = std::sync::Arc::new(build_core_block_style_ops(ctx, &key, false));
                    templates.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, ops.clone());
                    ops
                }
            }
        }
        None => std::sync::Arc::new(build_core_block_style_ops(ctx, &key, has_filter(ctx, "block_type_metadata"))),
    };
    crate::styles::with_styles(ctx, (), |st| {
        for op in ops.iter() {
            if st.deps.add_shared(&op.handle, op.dep.clone()) {
                continue;
            }
            // wp_register_style() returned false: the wp_style_add_data() calls still
            // apply to the existing registration.
            for (k, v) in &op.data {
                st.add_data(&op.handle, k, v.clone());
            }
        }
    });
}

/// The `wp_core_block_css_files` transient of `register_core_block_style_handles()`: read,
/// and written when missing or stale (`version` ≠ `$wp_version`), outside the `core`
/// development mode — the same database side effect as PHP (the transient shows up in
/// options.php and in Site Health's autoloaded-options size). RustFolio checks the style
/// files on disk itself, so only the write matters.
fn sync_core_block_css_files_transient(ctx: &Ctx) {
    const NAME: &str = "wp_core_block_css_files";
    if rf_themejson::theme_env::wp_is_development_mode(ctx, "core") {
        return;
    }
    let cached = rf_core::options::get_transient(ctx, NAME);
    let valid = cached.get("version").and_then(Value::as_str) == Some(rf_core::WP_VERSION)
        && cached.get("files").is_some_and(|f| !f.is_null() && rf_core::php::truthy(f));
    if valid {
        return;
    }
    let files = core_block_css_files(&crate::registry::core_data(ctx).abspath);
    let _ = rf_core::options::set_transient(ctx, NAME, json!({"version": rf_core::WP_VERSION, "files": *files}), 0);
}

/// `glob( BLOCKS_PATH . '**/**.css' )` relative to `BLOCKS_PATH` (sorted like glob(3) in
/// the C locale), cached per web root.
fn core_block_css_files(abspath: &str) -> std::sync::Arc<Vec<String>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Vec<String>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(abspath) {
        return v.clone();
    }
    let base = std::path::Path::new(abspath).join("wp-includes/blocks");
    let mut files = Vec::new();
    for dir in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let dname = dir.file_name().to_string_lossy().into_owned();
        if dname.starts_with('.') || !dir.path().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let fname = f.file_name().to_string_lossy().into_owned();
            if !fname.starts_with('.') && fname.ends_with(".css") {
                files.push(format!("{dname}/{fname}"));
            }
        }
    }
    files.sort();
    let v = Arc::new(files);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(abspath.to_string(), v.clone());
    v
}

/// An admin color scheme (`$_wp_admin_css_colors[ $key ]`).
#[derive(Debug, Clone, Default)]
pub struct AdminColorScheme {
    pub key: String,
    pub name: String,
    /// `false` → empty.
    pub url: String,
    pub colors: Vec<String>,
    pub icon_colors: Vec<(String, String)>,
}

/// Per-request `$_wp_admin_css_colors`.
#[derive(Default, Debug, Clone)]
pub struct AdminColors(pub Vec<AdminColorScheme>);

/// `wp_admin_css_color()`.
pub fn wp_admin_css_color(
    ctx: &Ctx,
    key: &str,
    name: &str,
    url: &str,
    colors: &[&str],
    icons: &[(&str, &str)],
) {
    let scheme = AdminColorScheme {
        key: key.into(),
        name: name.into(),
        url: url.into(),
        colors: colors.iter().map(|s| s.to_string()).collect(),
        icon_colors: icons
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    };
    let st = ctx.st::<AdminColors>();
    let mut list = st.borrow_mut();
    if let Some(e) = list.0.iter_mut().find(|e| e.key == key) {
        *e = scheme;
    } else {
        list.0.push(scheme);
    }
}

/// `$_wp_admin_css_colors` (registered schemes, in registration order).
pub fn admin_css_colors(ctx: &Ctx) -> Vec<AdminColorScheme> {
    ctx.st::<AdminColors>().borrow().0.clone()
}

/// `register_admin_color_schemes()` (hooked to `admin_init` at priority 1).
pub fn register_admin_color_schemes(ctx: &Ctx) {
    let mut suffix = if env::is_rtl(ctx) {
        "-rtl".to_string()
    } else {
        String::new()
    };
    suffix.push_str(env::wp_scripts_get_suffix(ctx, ""));
    let url = |name: &str| {
        rf_core::links::admin_url(ctx, &format!("css/colors/{name}/colors{suffix}.css"))
    };
    wp_admin_css_color(
        ctx,
        "modern",
        &_x(ctx, "Default", "admin color scheme"),
        &url("modern"),
        &["#1e1e1e", "#3858e9", "#7b90ff"],
        &[("base", "#f3f1f1"), ("focus", "#fff"), ("current", "#fff")],
    );
    wp_admin_css_color(
        ctx,
        "fresh",
        &_x(ctx, "Fresh", "admin color scheme"),
        "",
        &["#1d2327", "#2c3338", "#2271b1", "#72aee6"],
        &[
            ("base", "#a7aaad"),
            ("focus", "#72aee6"),
            ("current", "#fff"),
        ],
    );
    let rest: [(&str, &str, [&str; 4], [&str; 3]); 7] = [
        (
            "light",
            "Light",
            ["#e5e5e5", "#6a6a6a", "#c64606", "#007cba"],
            ["#999", "#ccc", "#ccc"],
        ),
        (
            "blue",
            "Blue",
            ["#183751", "#245278", "#437aa8", "#e1a948"],
            ["#e5f8ff", "#fff", "#fff"],
        ),
        (
            "midnight",
            "Midnight",
            ["#232a2e", "#333c42", "#69a8bb", "#cf4339"],
            ["#f1f2f3", "#fff", "#fff"],
        ),
        (
            "sunrise",
            "Sunrise",
            ["#6f2724", "#8a312d", "#ad631e", "#ccaf0b"],
            ["#f3f1f1", "#fff", "#fff"],
        ),
        (
            "ectoplasm",
            "Ectoplasm",
            ["#392751", "#4a3369", "#646c3e", "#d46f15"],
            ["#ece6f6", "#fff", "#fff"],
        ),
        (
            "ocean",
            "Ocean",
            ["#2b3f44", "#39535a", "#567958", "#aa9d88"],
            ["#f2fcff", "#fff", "#fff"],
        ),
        (
            "coffee",
            "Coffee",
            ["#382e27", "#5c4c40", "#916745", "#9ea476"],
            ["#f3f2f1", "#fff", "#fff"],
        ),
    ];
    for (key, name, colors, icons) in rest {
        wp_admin_css_color(
            ctx,
            key,
            &_x(ctx, name, "admin color scheme"),
            &url(key),
            &colors,
            &[
                ("base", icons[0]),
                ("focus", icons[1]),
                ("current", icons[2]),
            ],
        );
    }
}

/// `wp_style_loader_src( $src, $handle )` (the `style_loader_src` filter). `None` = `false`.
pub fn wp_style_loader_src(ctx: &Ctx, src: &str, handle: &str) -> Option<String> {
    if env::wp_installing(ctx) {
        static RE: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"^wp-admin/").unwrap());
        return Some(RE.replace(src, "./").into_owned());
    }
    if handle == "colors" {
        let colors = admin_css_colors(ctx);
        let uid = ctx.current_user_id();
        let mut color = env::get_user_option(ctx, "admin_color", uid)
            .map(|v| rf_core::php::to_php_string(&v))
            .unwrap_or_default();
        if color.is_empty() || !colors.iter().any(|c| c.key == color) {
            color = "modern".into();
        }
        let url = colors
            .iter()
            .find(|c| c.key == color)
            .map(|c| c.url.clone())
            .unwrap_or_default();
        if url.is_empty() {
            return None;
        }
        let query = src
            .split_once('?')
            .map(|(_, q)| q.split('#').next().unwrap_or(""))
            .unwrap_or("");
        if !query.is_empty() {
            let mut url = url;
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let k = rf_core::util::urldecode(k);
                let v = rf_core::util::urldecode(v);
                url = rf_core::util::add_query_arg(&[(&k, Some(&v))], &url);
            }
            return Some(url);
        }
        return Some(url);
    }
    Some(src.to_string())
}

/// The `style_loader_src` filter callback wrapping [`wp_style_loader_src`].
pub fn style_loader_src_filter(ctx: &Ctx, v: Value, args: &[Value]) -> Value {
    if v == Value::Bool(false) {
        return v;
    }
    let src = rf_core::php::to_php_string(&v);
    let handle = args
        .first()
        .map(rf_core::php::to_php_string)
        .unwrap_or_default();
    match wp_style_loader_src(ctx, &src, &handle) {
        Some(s) => json!(s),
        None => Value::Bool(false),
    }
}
