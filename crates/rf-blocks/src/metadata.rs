//! Block type registration from metadata (wp-includes/blocks.php and
//! wp-includes/blocks/index.php): `register_block_type_from_metadata()`,
//! `WP_Block_Metadata_Registry` collections, `register_core_block_types_from_metadata()`,
//! the dynamic core block registrations, `register_legacy_post_comments_block()`,
//! `wp_migrate_old_typography_shape()` and `wp_mark_auto_generate_control_attributes()`.

use crate::assets::{
    realpath, register_block_script_handle, register_block_script_module_id, register_block_style_handle,
    register_core_block_style_handles, wpinc_dir, BlockAssetOptions, BlockAssetRegistry,
};
use crate::block_type::{BlockType, BlockTypeArgs, VariationCallback};
use crate::php_json::{php_empty, php_values, wp_array_set};
use crate::registry::{boot_ctx, doing_it_wrong, BlockTypeRegistry};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{AppBuilder, Config, Ctx, Value};
use serde_json::{json, Map};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Core block types in WordPress 7.1.5 registration order (dynamic blocks registered by
/// `require-dynamic-blocks.php`, then `require-static-blocks.php`). `core/post-comments`
/// is registered last by `register_legacy_post_comments_block()`.
pub const CORE_BLOCK_TYPES: &[&str] = &[
    "core/legacy-widget", "core/widget-group", "core/accordion", "core/accordion-item", "core/archives", "core/avatar",
    "core/block", "core/breadcrumbs", "core/button", "core/calendar", "core/categories", "core/comment-author-name",
    "core/comment-content", "core/comment-date", "core/comment-edit-link", "core/comment-reply-link",
    "core/comment-template", "core/comments", "core/comments-pagination", "core/comments-pagination-next",
    "core/comments-pagination-numbers", "core/comments-pagination-previous", "core/comments-title", "core/cover",
    "core/details", "core/file", "core/footnotes", "core/gallery", "core/heading", "core/home-link", "core/icon",
    "core/image", "core/latest-comments", "core/latest-posts", "core/list", "core/loginout", "core/media-text",
    "core/navigation", "core/navigation-link", "core/navigation-overlay-close", "core/navigation-submenu",
    "core/page-list", "core/page-list-item", "core/paragraph", "core/pattern", "core/playlist", "core/playlist-track",
    "core/post-author", "core/post-author-biography", "core/post-author-name", "core/post-comments-count",
    "core/post-comments-form", "core/post-comments-link", "core/post-content", "core/post-date", "core/post-excerpt",
    "core/post-featured-image", "core/post-navigation-link", "core/post-template", "core/post-terms",
    "core/post-time-to-read", "core/post-title", "core/query", "core/query-no-results", "core/query-pagination",
    "core/query-pagination-next", "core/query-pagination-numbers", "core/query-pagination-previous",
    "core/query-title", "core/query-total", "core/read-more", "core/rss", "core/search", "core/shortcode",
    "core/site-logo", "core/site-tagline", "core/site-title", "core/social-link", "core/tab-list", "core/tab-panel",
    "core/tabs", "core/tag-cloud", "core/template-part", "core/term-count", "core/term-description", "core/term-name",
    "core/term-template", "core/video", "core/accordion-heading", "core/accordion-panel", "core/audio", "core/buttons",
    "core/code", "core/column", "core/columns", "core/embed", "core/freeform", "core/group", "core/html",
    "core/list-item", "core/math", "core/missing", "core/more", "core/nextpage", "core/preformatted", "core/pullquote",
    "core/quote", "core/separator", "core/social-links", "core/spacer", "core/tab-panels", "core/table",
    "core/terms-query", "core/text-columns", "core/verse",
];

/// Core blocks that WordPress registers with a PHP `render_callback` (dynamic blocks).
/// RustFolio crates attach the Rust callbacks with [`crate::attach_render_callback`].
pub const CORE_DYNAMIC_BLOCK_TYPES: &[&str] = &[
    "core/legacy-widget", "core/widget-group", "core/accordion", "core/accordion-item", "core/archives",
    "core/avatar", "core/block", "core/breadcrumbs", "core/button", "core/calendar", "core/categories",
    "core/comment-author-name", "core/comment-content", "core/comment-date", "core/comment-edit-link",
    "core/comment-reply-link", "core/comment-template", "core/comments", "core/comments-pagination",
    "core/comments-pagination-next", "core/comments-pagination-numbers", "core/comments-pagination-previous",
    "core/comments-title", "core/cover", "core/file", "core/footnotes", "core/gallery", "core/heading",
    "core/home-link", "core/icon", "core/image", "core/latest-comments", "core/latest-posts", "core/list",
    "core/loginout", "core/media-text", "core/navigation", "core/navigation-link", "core/navigation-overlay-close",
    "core/navigation-submenu", "core/page-list", "core/pattern", "core/playlist", "core/playlist-track",
    "core/post-author", "core/post-author-biography", "core/post-author-name", "core/post-comments-count",
    "core/post-comments-form", "core/post-comments-link", "core/post-content", "core/post-date", "core/post-excerpt",
    "core/post-featured-image", "core/post-navigation-link", "core/post-template", "core/post-terms",
    "core/post-time-to-read", "core/post-title", "core/query", "core/query-no-results", "core/query-pagination",
    "core/query-pagination-next", "core/query-pagination-numbers", "core/query-pagination-previous",
    "core/query-title", "core/query-total", "core/read-more", "core/rss", "core/search", "core/shortcode",
    "core/site-logo", "core/site-tagline", "core/site-title", "core/social-link", "core/tab-list", "core/tab-panel",
    "core/tabs", "core/tag-cloud", "core/template-part", "core/term-count", "core/term-description", "core/term-name",
    "core/term-template", "core/video",
];

/// Core dynamic blocks registered with `'skip_inner_blocks' => true`.
pub const CORE_SKIP_INNER_BLOCKS: &[&str] = &["core/comment-template", "core/comments", "core/post-template", "core/post-comments"];

/// `WP_Block_Metadata_Registry` — registered block metadata collections
/// (base path → manifest data keyed by block folder name).
#[derive(Debug, Clone, Default)]
pub struct BlockMetadataCollections {
    /// Collection base path (normalized, no trailing slash) → manifest contents.
    pub collections: IndexMap<String, Value>,
}

impl BlockMetadataCollections {
    /// `WP_Block_Metadata_Registry::register_collection( $path, $manifest )` with a parsed manifest.
    pub fn register_collection(&mut self, path: &Path, manifest: Value) -> bool {
        let p = path.to_string_lossy().trim_end_matches('/').to_string();
        self.collections.insert(p, manifest);
        true
    }

    /// `WP_Block_Metadata_Registry::get_metadata( $file_or_folder )`.
    pub fn get_metadata(&self, file_or_folder: &str) -> Option<Value> {
        let (path, meta) = self.collections.iter().find(|(p, _)| file_or_folder.starts_with(&format!("{p}/")) || file_or_folder == *p)?;
        let _ = path;
        let id = default_identifier_callback(file_or_folder);
        meta.get(&id).cloned()
    }

    /// `WP_Block_Metadata_Registry::get_collection_block_metadata_files( $path )`.
    pub fn get_collection_block_metadata_files(&self, path: &Path) -> Vec<PathBuf> {
        let p = path.to_string_lossy().trim_end_matches('/').to_string();
        match self.collections.get(&p).and_then(Value::as_object) {
            Some(m) => m.keys().map(|k| PathBuf::from(format!("{p}/{k}/block.json"))).collect(),
            None => {
                doing_it_wrong(
                    "WP_Block_Metadata_Registry::get_collection_block_metadata_files",
                    "No registered block metadata collection was found for the provided path.",
                    "6.8.0",
                );
                Vec::new()
            }
        }
    }
}

fn default_identifier_callback(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let p = if path.ends_with("block.json") { Path::new(path).parent().map(|p| p.to_path_buf()).unwrap_or_default() } else { PathBuf::from(path) };
    p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `wp_register_block_metadata_collection( $path, $manifest )` at boot (the manifest is
/// a PHP data file such as `blocks-json.php`).
pub fn wp_register_block_metadata_collection(b: &mut AppBuilder, path: &Path, manifest: &Path) -> bool {
    match rf_core::phpdata::read_php_data_file(manifest) {
        Ok(v) => b.registry::<BlockMetadataCollections>().register_collection(path, v),
        Err(e) => {
            tracing::warn!("cannot read block metadata manifest {}: {e}", manifest.display());
            false
        }
    }
}

/// `wp_register_block_types_from_metadata_collection( $path, $manifest )` at boot.
pub fn wp_register_block_types_from_metadata_collection(b: &mut AppBuilder, path: &Path, manifest: Option<&Path>) {
    if let Some(m) = manifest {
        wp_register_block_metadata_collection(b, path, m);
    }
    let files = b.registry::<BlockMetadataCollections>().get_collection_block_metadata_files(path);
    for f in files {
        register_block_type_from_metadata(b, &f, BlockTypeArgs::default());
    }
}

/// Everything `register_block_type_from_metadata()` needs, borrowed from the builder.
pub struct MetadataRegistrar<'a> {
    /// Context for running filters (`block_type_metadata`, `block_type_metadata_settings`,
    /// `register_block_type_args`); `None` skips filters.
    pub ctx: Option<&'a Ctx>,
    /// Configuration (paths).
    pub cfg: &'a Config,
    /// The block type registry.
    pub registry: &'a mut BlockTypeRegistry,
    /// The block asset registry.
    pub assets: &'a mut BlockAssetRegistry,
    /// Asset options.
    pub opts: &'a BlockAssetOptions,
    /// Registered metadata collections (core: `blocks-json.php`).
    pub collections: &'a BlockMetadataCollections,
}

fn normalize_path(p: &str) -> String {
    // wp_normalize_path(): backslashes to slashes, collapse duplicate slashes.
    let s = p.replace('\\', "/");
    let mut out = String::with_capacity(s.len());
    let mut prev_slash = false;
    for (i, c) in s.chars().enumerate() {
        if c == '/' {
            if prev_slash && i > 1 {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        out.push(c);
    }
    out
}

impl MetadataRegistrar<'_> {
    fn filter(&self, tag: &str, v: Value, args: &[Value]) -> Value {
        match self.ctx {
            Some(ctx) if has_filter(ctx, tag) => apply_filters(ctx, tag, v, args),
            _ => v,
        }
    }

    /// `register_block_type_from_metadata( $file_or_folder, $args )`.
    pub fn register_block_type_from_metadata(&mut self, file_or_folder: &Path, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
        let file_or_folder = normalize_path(&file_or_folder.to_string_lossy());
        let metadata_file =
            if !file_or_folder.ends_with("block.json") { format!("{}/block.json", file_or_folder.trim_end_matches(['/', '\\'])) } else { file_or_folder.clone() };
        let wpinc_raw = normalize_path(&self.cfg.includes_dir().to_string_lossy());
        let wpinc_canon = normalize_path(&wpinc_dir(self.cfg).to_string_lossy());
        let is_core_block = file_or_folder.starts_with(&wpinc_raw) || file_or_folder.starts_with(&wpinc_canon);
        let metadata_file_exists = is_core_block || Path::new(&metadata_file).exists();
        let registry_metadata = self.collections.get_metadata(&file_or_folder);

        let mut metadata = if let Some(m) = registry_metadata {
            m
        } else if metadata_file_exists {
            std::fs::read_to_string(&metadata_file).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null)
        } else {
            Value::Object(Map::new())
        };
        let args_name_empty = args.props.get("name").is_none_or(php_empty);
        if !metadata.is_object() || (metadata.get("name").is_none_or(php_empty) && args_name_empty) {
            return None;
        }
        let file_value = if metadata_file_exists {
            Value::String(realpath(Path::new(&metadata_file)).map(|p| normalize_path(&p.to_string_lossy())).unwrap_or_default())
        } else {
            Value::Null
        };
        metadata.as_object_mut().expect("checked").insert("file".into(), file_value);

        // Filters the metadata provided for registering a block type.
        metadata = self.filter("block_type_metadata", metadata, &[]);
        if !metadata.is_object() {
            return None;
        }
        let meta = metadata.as_object_mut().expect("checked");

        // Add `style` and `editor_style` for core blocks if missing.
        if let Some(name) = meta.get("name").filter(|n| !php_empty(n)).map(rf_core::php::to_php_string)
            && let Some(block_name) = name.strip_prefix("core/") {
                let block_name = block_name.to_string();
                if meta.get("style").is_none_or(Value::is_null) {
                    meta.insert("style".into(), Value::String(format!("wp-block-{block_name}")));
                }
                if self.opts.theme_supports_wp_block_styles && self.opts.separate_core_block_assets {
                    let mut list: Vec<Value> = match &meta["style"] {
                        v @ (Value::Array(_) | Value::Object(_)) => php_values(v).into_iter().cloned().collect(),
                        other => vec![other.clone()],
                    };
                    list.push(Value::String(format!("wp-block-{block_name}-theme")));
                    meta.insert("style".into(), Value::Array(list));
                }
                if meta.get("editorStyle").is_none_or(Value::is_null) {
                    meta.insert("editorStyle".into(), Value::String(format!("wp-block-{block_name}-editor")));
                }
            }

        let mut settings = Map::new();
        let property_mappings = [
            ("apiVersion", "api_version"),
            ("name", "name"),
            ("title", "title"),
            ("category", "category"),
            ("parent", "parent"),
            ("ancestor", "ancestor"),
            ("icon", "icon"),
            ("description", "description"),
            ("keywords", "keywords"),
            ("attributes", "attributes"),
            ("providesContext", "provides_context"),
            ("usesContext", "uses_context"),
            ("selectors", "selectors"),
            ("supports", "supports"),
            ("styles", "styles"),
            ("variations", "variations"),
            ("example", "example"),
            ("allowedBlocks", "allowed_blocks"),
        ];
        for (key, mapped) in property_mappings {
            if let Some(v) = meta.get(key).filter(|v| !v.is_null()) {
                // TODO(rf-l10n): translate_settings_using_i18n_schema() for non-English locales.
                settings.insert(mapped.to_string(), v.clone());
            }
        }
        let file = meta.get("file").map(rf_core::php::to_php_string).unwrap_or_default();
        let dir = Path::new(&file).parent().map(Path::to_path_buf).unwrap_or_default();

        if meta.get("render").is_some_and(|r| !php_empty(r)) && args.render_callback.is_none() {
            // PHP render templates (`render: file:./render.php`) cannot run in RustFolio; the
            // owning crate attaches a Rust render callback instead.
            tracing::debug!("block {} declares a PHP render template; attach a Rust render callback", file);
        }

        let mut variation_callback: Option<VariationCallback> = None;
        if let Some(Value::String(vfile)) = meta.get("variations")
            && !vfile.is_empty() {
                let vpath = realpath(&dir.join(crate::assets::remove_block_asset_path_prefix(vfile)));
                if let Some(vpath) = vpath {
                    if let Ok(data) = rf_core::phpdata::read_php_data_file(&vpath) {
                        let list: Vec<Value> = php_values(&data).into_iter().cloned().collect();
                        variation_callback = Some(Arc::new(move |_ctx: &Ctx| list.clone()));
                    }
                    settings.shift_remove("variations");
                }
            }

        // $settings = array_merge( $settings, $args );
        for (k, v) in &args.props {
            settings.insert(k.clone(), v.clone());
        }

        let mut metadata = Value::Object(meta.clone());
        for (field, settings_field) in [("editorScript", "editor_script_handles"), ("script", "script_handles"), ("viewScript", "view_script_handles")] {
            if let Some(v) = settings.get(field).filter(|v| !php_empty(v)) {
                metadata[field] = v.clone();
            }
            if let Some(v) = metadata.get(field).filter(|v| !php_empty(v)).cloned() {
                let mut processed = Vec::new();
                if v.is_array() || v.is_object() {
                    for index in 0..php_values(&v).len() {
                        if let Some(r) = register_block_script_handle(self.assets, &metadata, field, index) {
                            processed.push(Value::String(r));
                        }
                    }
                } else if let Some(r) = register_block_script_handle(self.assets, &metadata, field, 0) {
                    processed.push(Value::String(r));
                }
                settings.insert(settings_field.into(), Value::Array(processed));
            }
        }
        for (field, settings_field) in [("viewScriptModule", "view_script_module_ids")] {
            if let Some(v) = settings.get(field).filter(|v| !php_empty(v)) {
                metadata[field] = v.clone();
            }
            if let Some(v) = metadata.get(field).filter(|v| !php_empty(v)).cloned() {
                let mut processed = Vec::new();
                if v.is_array() || v.is_object() {
                    for index in 0..php_values(&v).len() {
                        if let Some(r) = register_block_script_module_id(self.assets, &metadata, field, index) {
                            processed.push(Value::String(r));
                        }
                    }
                } else if let Some(r) = register_block_script_module_id(self.assets, &metadata, field, 0) {
                    processed.push(Value::String(r));
                }
                settings.insert(settings_field.into(), Value::Array(processed));
            }
        }
        let wpinc = wpinc_dir(self.cfg);
        for (field, settings_field) in [("editorStyle", "editor_style_handles"), ("style", "style_handles"), ("viewStyle", "view_style_handles")] {
            if let Some(v) = settings.get(field).filter(|v| !php_empty(v)) {
                metadata[field] = v.clone();
            }
            if let Some(v) = metadata.get(field).filter(|v| !php_empty(v)).cloned() {
                let mut processed = Vec::new();
                if v.is_array() || v.is_object() {
                    for index in 0..php_values(&v).len() {
                        if let Some(r) = register_block_style_handle(self.assets, self.opts, &wpinc, &metadata, field, index) {
                            processed.push(Value::String(r));
                        }
                    }
                } else if let Some(r) = register_block_style_handle(self.assets, self.opts, &wpinc, &metadata, field, 0) {
                    processed.push(Value::String(r));
                }
                settings.insert(settings_field.into(), Value::Array(processed));
            }
        }

        if let Some(hooks) = metadata.get("blockHooks").filter(|h| !php_empty(h)).and_then(Value::as_object) {
            let own_name = metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default();
            let mut block_hooks = Map::new();
            for (anchor, position) in hooks {
                // Avoid infinite recursion (hooking to itself).
                if *anchor == own_name {
                    doing_it_wrong("register_block_type_from_metadata", "Cannot hook block to itself.", "6.4.0");
                    continue;
                }
                let mapped = match position.as_str() {
                    Some("before") => "before",
                    Some("after") => "after",
                    Some("firstChild") => "first_child",
                    Some("lastChild") => "last_child",
                    _ => continue,
                };
                block_hooks.insert(anchor.clone(), Value::String(mapped.into()));
            }
            settings.insert("block_hooks".into(), Value::Object(block_hooks));
        }

        // Filters the settings determined from the block type metadata.
        let settings = match self.filter("block_type_metadata_settings", Value::Object(settings.clone()), &[metadata.clone()]) {
            Value::Object(m) => m,
            _ => settings,
        };
        let name = match settings.get("name").filter(|n| !php_empty(n)) {
            Some(n) => rf_core::php::to_php_string(n),
            None => metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default(),
        };
        let mut type_args = BlockTypeArgs { props: settings, render_callback: args.render_callback, variation_callback: args.variation_callback };
        if type_args.variation_callback.is_none() {
            type_args.variation_callback = variation_callback;
        }
        let bt = self.registry.register(self.ctx, &name, type_args)?;
        if is_core_block
            && let Some(m) = self.registry.get_mut(&name) {
                m.is_core_block_file = true;
                return Some(Arc::new(m.clone()));
            }
        Some(bt)
    }
}

/// `register_block_type_from_metadata( $file_or_folder, $args )` at boot. Runs the
/// metadata filters with a temporary boot context.
pub fn register_block_type_from_metadata(b: &mut AppBuilder, file_or_folder: &Path, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
    let ctx = boot_ctx(b);
    let cfg = b.cfg.clone();
    let opts = b.registry::<BlockAssetOptionsHolder>().get(&cfg);
    let collections = b.registry::<BlockMetadataCollections>().clone();
    let mut registry = std::mem::take(b.registry::<BlockTypeRegistry>());
    let mut assets = std::mem::take(b.registry::<BlockAssetRegistry>());
    let result = MetadataRegistrar { ctx: Some(&ctx), cfg: &cfg, registry: &mut registry, assets: &mut assets, opts: &opts, collections: &collections }
        .register_block_type_from_metadata(file_or_folder, args);
    *b.registry::<BlockTypeRegistry>() = registry;
    *b.registry::<BlockAssetRegistry>() = assets;
    result
}

/// `register_block_type( $block_type, $args )` at boot: a path to a `block.json` file or
/// folder registers from metadata, anything else by name.
pub fn register_block_type_or_metadata(b: &mut AppBuilder, block_type: &str, args: BlockTypeArgs) -> Option<Arc<BlockType>> {
    if Path::new(block_type).exists() {
        return register_block_type_from_metadata(b, Path::new(block_type), args);
    }
    crate::registry::register_block_type(b, block_type, args)
}

/// Boot-time holder for [`BlockAssetOptions`] (override before `init()` to change
/// `SCRIPT_DEBUG`/separate-assets assumptions).
#[derive(Debug, Clone, Default)]
pub struct BlockAssetOptionsHolder(pub Option<BlockAssetOptions>);

impl BlockAssetOptionsHolder {
    /// The configured options or defaults from the config.
    pub fn get(&self, cfg: &Config) -> BlockAssetOptions {
        self.0.clone().unwrap_or_else(|| BlockAssetOptions::from_config(cfg))
    }
}

/// Registers all core block types and core block style handles at boot — the `init`
/// work of wp-includes/blocks/index.php, the dynamic block files and
/// `register_legacy_post_comments_block()`. Render callbacks attached with
/// [`crate::attach_render_callback`] (before or after) are applied.
pub fn register_core_block_types(b: &mut AppBuilder) {
    let cfg = b.cfg.clone();
    let blocks_path = cfg.includes_dir().join("blocks");
    let manifest = blocks_path.join("blocks-json.php");
    let core_meta = match rf_core::phpdata::read_php_data_file(&manifest) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("cannot read {}: {e}", manifest.display());
            return;
        }
    };
    // wp_register_core_block_metadata_collection() (init, 9).
    b.registry::<BlockMetadataCollections>().register_collection(&blocks_path, core_meta.clone());
    let ctx = boot_ctx(b);
    let opts = b.registry::<BlockAssetOptionsHolder>().get(&cfg);
    let collections = b.registry::<BlockMetadataCollections>().clone();
    let mut registry = std::mem::take(b.registry::<BlockTypeRegistry>());
    let mut assets = std::mem::take(b.registry::<BlockAssetRegistry>());

    // register_core_block_style_handles() (init, 9).
    let filter_ctx = &ctx;
    register_core_block_style_handles(&mut assets, &opts, &blocks_path, &core_meta, |m| {
        if has_filter(filter_ctx, "block_type_metadata") { apply_filters(filter_ctx, "block_type_metadata", m, &[]) } else { m }
    });

    {
        let mut r = MetadataRegistrar { ctx: Some(&ctx), cfg: &cfg, registry: &mut registry, assets: &mut assets, opts: &opts, collections: &collections };
        for name in CORE_BLOCK_TYPES {
            let folder = name.trim_start_matches("core/");
            let mut args = BlockTypeArgs::default();
            if CORE_SKIP_INNER_BLOCKS.contains(name) {
                args.props.insert("skip_inner_blocks".into(), Value::Bool(true));
            }
            if r.register_block_type_from_metadata(&blocks_path.join(folder), args).is_none() {
                tracing::warn!("failed to register core block type {name}");
            }
        }
    }

    // register_legacy_post_comments_block() (init, 21).
    if registry.is_registered("core/post-comments") {
        registry.unregister("core/post-comments");
    }
    let mut metadata = json!({
        "name": "core/post-comments",
        "category": "theme",
        "attributes": {"textAlign": {"type": "string"}},
        "uses_context": ["postId", "postType"],
        "supports": {
            "html": false,
            "align": ["wide", "full"],
            "typography": {
                "fontSize": true,
                "lineHeight": true,
                "__experimentalFontStyle": true,
                "__experimentalFontWeight": true,
                "__experimentalLetterSpacing": true,
                "__experimentalTextTransform": true,
                "__experimentalDefaultControls": {"fontSize": true}
            },
            "color": {
                "gradients": true,
                "link": true,
                "__experimentalDefaultControls": {"background": true, "text": true}
            },
            "inserter": false
        },
        "style": ["wp-block-post-comments", "wp-block-buttons", "wp-block-button"],
        "skip_inner_blocks": true
    });
    if has_filter(&ctx, "block_type_metadata") {
        metadata = apply_filters(&ctx, "block_type_metadata", metadata, &[]);
    }
    let props = metadata.as_object().cloned().unwrap_or_default();
    let mut args = BlockTypeArgs::from_props(props);
    // Same render callback as core/comments (render_block_core_comments).
    if let Some(cb) = registry.get_registered("core/comments").and_then(|c| c.render_callback.clone()) {
        args.render_callback = Some(cb);
    }
    registry.register(Some(&ctx), "core/post-comments", args);
    // Every core dynamic block is registered with a PHP render callback in WordPress.
    for name in CORE_DYNAMIC_BLOCK_TYPES.iter().chain(std::iter::once(&"core/post-comments")) {
        if let Some(bt) = registry.get_mut(name) {
            bt.core_dynamic = true;
        }
    }

    *b.registry::<BlockTypeRegistry>() = registry;
    *b.registry::<BlockAssetRegistry>() = assets;
}

/// `wp_migrate_old_typography_shape( $metadata )` — moves typography supports declared
/// directly under `supports` into `supports.typography`.
pub fn wp_migrate_old_typography_shape(metadata: Value) -> Value {
    let mut metadata = metadata;
    let Some(supports) = metadata.get("supports").filter(|s| !s.is_null()).cloned() else {
        return metadata;
    };
    let mut supports = supports;
    let keys = [
        "__experimentalFontFamily",
        "__experimentalFontStyle",
        "__experimentalFontWeight",
        "__experimentalLetterSpacing",
        "__experimentalTextDecoration",
        "__experimentalTextTransform",
        "fontSize",
        "lineHeight",
    ];
    let mut changed = false;
    for key in keys {
        let Some(v) = supports.get(key).filter(|v| !v.is_null()).cloned() else { continue };
        let name = metadata.get("name").map(rf_core::php::to_php_string).unwrap_or_default();
        doing_it_wrong(
            "register_block_type_from_metadata()",
            &format!(
                "Block \"{name}\" is declaring <code>{key}</code> support in <code>block.json</code> file under <code>supports.{key}</code>. <code>{key}</code> support is now declared under <code>supports.typography.{key}</code>."
            ),
            "5.8.0",
        );
        wp_array_set(&mut supports, &["typography", key], v);
        if let Some(m) = supports.as_object_mut() {
            m.shift_remove(key);
        }
        changed = true;
    }
    if changed {
        metadata["supports"] = supports;
    }
    metadata
}

/// `wp_mark_auto_generate_control_attributes( $args )` — marks attributes of blocks with
/// `supports.autoRegister` for automatic control generation.
pub fn wp_mark_auto_generate_control_attributes(args: Value) -> Value {
    let mut args = args;
    let has_attrs = args.get("attributes").is_some_and(|a| (a.is_object() || a.is_array()) && !php_empty(a));
    if !has_attrs {
        return args;
    }
    let has_auto_register = args.get("supports").and_then(|s| s.get("autoRegister")).is_some_and(|v| !php_empty(v));
    if !has_auto_register {
        return args;
    }
    if let Some(attrs) = args.get_mut("attributes").and_then(Value::as_object_mut) {
        for (_, schema) in attrs.iter_mut() {
            if schema.get("source").is_some_and(|s| !php_empty(s)) {
                continue;
            }
            if schema.get("role").and_then(Value::as_str) == Some("local") {
                continue;
            }
            let ty = schema.get("type").and_then(Value::as_str);
            if !matches!(ty, Some("string" | "number" | "integer" | "boolean")) {
                continue;
            }
            if let Some(m) = schema.as_object_mut() {
                m.insert("autoGenerateControl".into(), Value::Bool(true));
            }
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typography_migration() {
        let m = json!({"name": "my/b", "supports": {"fontSize": true, "color": true}});
        let out = wp_migrate_old_typography_shape(m);
        assert_eq!(out, json!({"name": "my/b", "supports": {"color": true, "typography": {"fontSize": true}}}));
    }

    #[test]
    fn auto_generate() {
        let a = json!({"attributes": {"a": {"type": "string"}, "b": {"type": "string", "source": "html"}, "c": {"type": "object"}}, "supports": {"autoRegister": true}});
        let out = wp_mark_auto_generate_control_attributes(a);
        assert_eq!(out["attributes"]["a"]["autoGenerateControl"], json!(true));
        assert!(out["attributes"]["b"].get("autoGenerateControl").is_none());
        assert!(out["attributes"]["c"].get("autoGenerateControl").is_none());
    }
}
