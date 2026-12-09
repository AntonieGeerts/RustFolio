//! # rf-theme — themes, theme supports, theme mods, block templates and theme patterns
//!
//! A port of WordPress 7.1.5's `class-wp-theme.php`, `theme.php`, `theme-templates.php`,
//! `block-template.php`, `block-template-utils.php`, `class-wp-block-template.php`,
//! `class-wp-block-templates-registry.php`, the theme parts of `block-patterns.php`,
//! `template-canvas.php`, the custom-logo functions of `general-template.php`, and the
//! bundled themes' `functions.php`.
//!
//! ## Public API (by module)
//! * [`theme`] — [`theme::WpTheme`] (`WP_Theme`: discovery, `style.css` headers, parent/
//!   child, errors, `get()`/`display()`, directories/URIs, screenshots, files, page/post
//!   templates incl. block themes' `customTemplates`, `is_block_theme()`,
//!   `get_block_patterns()` with its transient cache, `get_block_template_folders()`),
//!   `get_theme_feature_list()`.
//! * [`themes`] — `wp_get_themes()`, `wp_get_theme()`, `wp_clean_themes_cache()`,
//!   `switch_theme()`, `validate_current_theme()`, `validate_theme_requirements()`,
//!   `check_theme_switched()`, `wp_default_theme()`.
//! * [`dirs`] — theme roots and directories: `register_theme_directory()`,
//!   `search_theme_directories()`, `get_theme_root(_uri)()`, `get_raw_theme_root()`,
//!   `get_stylesheet()`, `get_template()` (+ filters), `get_stylesheet_directory(_uri)()`,
//!   `get_template_directory(_uri)()`, `get_stylesheet_uri()`, `get_locale_stylesheet_uri()`,
//!   `locale_stylesheet()`, `get_theme_file_uri/path()`, `get_parent_theme_file_uri/path()`,
//!   `is_child_theme()`, `wp_get_active_and_valid_themes()`.
//! * [`supports`] — `add_theme_support()`, `get_theme_support()`/`get_theme_support_arg()`,
//!   `remove_theme_support()`, `current_theme_supports()`, `register_theme_feature()`,
//!   `get_registered_theme_feature(s)()`, `create_initial_theme_features()`,
//!   `_add_default_theme_supports()`, `wp_setup_widgets_block_editor()`,
//!   `wp_enable_block_templates()`, `_custom_header_background_just_in_time()`,
//!   `_custom_logo_header_styles()`, runtime `define()`/`defined()`, and
//!   [`supports::sync_theme_env`] (pushes the theme facts into rf-themejson's `ThemeEnv`).
//! * [`mods`] — `get_theme_mods()`, `get_theme_mod()`, `set_theme_mod()`,
//!   `remove_theme_mod(s)()`, custom header (`get_header_image()`, `get_header_image_tag()`,
//!   `get_custom_header()`, random/default/uploaded headers, header video), custom
//!   background (`get_background_image/color()`, `_custom_background_cb()`), custom CSS
//!   (`wp_get_custom_css(_post)()`, `wp_custom_css_cb()`), editor styles
//!   (`add_editor_style()`, `remove_editor_styles()`, `get_editor_stylesheets()`), custom
//!   logo (`has_custom_logo()`, `get_custom_logo()`, `the_custom_logo()`,
//!   `wp_get_attachment_image()` fallback), `wp_update_custom_css_post()`,
//!   `_delete_attachment_theme_mod()`, `wp_customize_url()`, and https-migration.php's
//!   `wp_is_using_https()` / `wp_should_replace_insecure_home_url()` /
//!   `wp_replace_insecure_home_url()`.
//! * [`block_templates`] — [`block_templates::WpBlockTemplate`], the templates registry
//!   (`register_block_template()`, `register_block_template_at_boot()` ...),
//!   `get_block_templates()`, `get_block_template()`, `get_block_file_template()`,
//!   `_build_block_template_result_from_file/post()`, `get_default_block_template_types()`,
//!   `get_allowed_block_template_part_areas()`, `_flatten_blocks()`,
//!   `get_template_hierarchy()`, `inject_ignored_hooked_blocks_metadata_attributes()`,
//!   `block_template_part()`, `block_header_area()`, `block_footer_area()`, the deprecated
//!   `_inject/_remove_theme_attribute_in_block_template_content()`.
//! * [`export`] — `wp_generate_block_templates_export_file()` (Site Editor export ZIP) and
//!   [`export::block_templates_export_entries`] (the archive entries, for streaming).
//! * [`template_loader`] — `locate_block_template()`, `resolve_block_template()`,
//!   `get_the_block_template_html()`, `_block_template_add_skip_link()`, title/viewport
//!   tags, `wp_enqueue_block_template_skip_link()`, `template_canvas()`,
//!   `_resolve_template_for_new_post()` (decision helper for rf-query's `pre_get_posts`).
//! * [`previews`] — theme-previews.php (`?wp_theme_preview=`): `wp_get_theme_preview_path()`,
//!   `wp_initialize_theme_preview_hooks()`, `wp_attach_theme_preview_middleware()`,
//!   `wp_block_theme_activate_nonce()`.
//! * [`patterns`] — `_register_theme_block_patterns()`, request-time pattern/category
//!   registration over rf-blocks' boot registries, remote pattern loaders.
//! * [`php_template`] — the safe PHP-subset interpreter used for `patterns/*.php`.
//! * [`functions`] — [`functions::ThemeFunctions`] (a theme's functions.php in Rust), its
//!   registry, `load_theme_functions()` and the bundled Twenty Twenty-Five/-Four ports.
//! * [`slots`] — pluggable integration points for sibling crates (main query facts,
//!   media, embeds, rewrite, REST pattern directory, widgets ...), plus faithful fallbacks
//!   for `wp_get_loading_optimization_attributes()` (with its media-count/high-priority
//!   state) and `wp_get_document_title()`.
//! * Root: [`wp_is_block_theme`], [`wp_settings_theme_setup`],
//!   [`wp_theme_get_element_class_name`].
//!
//! ## Integrator wiring
//! 1. Boot: call [`register`] **after** `rf_blocks::register`, `rf_themejson::register`
//!    and `rf_assets::register` (it fills hook points of those crates when unset, registers
//!    the default theme hooks of default-filters.php and the boot-active theme's patterns,
//!    pattern categories and block bindings sources). Optionally install
//!    [`slots::ThemeSlots`] implementations via [`slots::slots_mut`].
//! 2. Per request, in wp-settings.php order: [`wp_settings_theme_setup`] (runs
//!    `setup_theme`, includes the active themes' functions, runs `after_setup_theme`), then
//!    the integrator's `init` / `wp_loaded` actions (this crate's default hooks run there).
//! 3. Front end: call [`template_loader::locate_block_template`] from the template loader
//!    with the candidate templates; on [`template_loader::LocatedTemplate::Canvas`] render
//!    [`template_loader::template_canvas`] with [`template_loader::default_canvas_callbacks`]
//!    (or your own `wp_head`/`body_class` implementations).
//! 4. After a theme switch at request time ([`themes::switch_theme`]) the next request
//!    should be served by an app rebuilt at boot (rf-blocks' pattern registries are boot-only).
//! 5. Plugins/integrations that add theme directories call
//!    [`dirs::register_theme_directory`] at boot **before** [`register`] (the default
//!    `wp-content/themes` root always stays first, like wp-settings.php).
//! 6. Slots to connect ([`slots::ThemeSlots`]): rf-query → `query_facts` (incl.
//!    `in_the_loop`/`is_main_query`/`before_loop`), `singular_loop`, `document_title`
//!    (`wp_get_document_title`), `body_class`; rf-media → `filter_content_tags`,
//!    `embed_run_shortcode`, `embed_autoembed`, `attachment_image`, `image_srcset`,
//!    `image_sizes`, `loading_attributes` (share one loading-optimization state with the
//!    content filters); rf-rewrite → `edit_post_link`, `flush_rewrite_rules`; rf-rest →
//!    `remote_patterns`; widgets → `registered_sidebars`, `sidebars_widgets`; customizer →
//!    `is_customize_preview`. For `_wp-find-template` requests, rf-query calls
//!    [`template_loader::_resolve_template_for_new_post`] from `pre_get_posts` when
//!    [`template_loader::_add_template_loader_filters`] returned true.
//! 7. `pre_wp_unique_post_slug` and `save_post_wp_template_part` are hooked by
//!    `rf_models::register` (this crate keeps the functions as API only).

// `WpError` is the error type of the WordPress API surface throughout the workspace.
#![allow(clippy::result_large_err)]

pub mod block_templates;
mod bundled_css;
pub mod dirs;
pub mod export;
pub mod functions;
pub mod mods;
pub mod patterns;
pub mod php_template;
pub mod previews;
pub mod slots;
pub mod sprintf;
pub mod supports;
pub mod template_loader;
pub mod theme;
pub mod themes;
pub mod util;

pub use block_templates::{
    TemplateQuery, WpBlockTemplate, get_block_file_template, get_block_template, get_block_templates, register_block_template,
    register_block_template_at_boot,
};
pub use dirs::{get_stylesheet, get_stylesheet_directory, get_stylesheet_directory_uri, get_template, get_template_directory, get_template_directory_uri};
pub use mods::{get_custom_logo, get_theme_mod, get_theme_mods, remove_theme_mod, set_theme_mod};
pub use supports::{add_theme_support, current_theme_supports, get_theme_support, remove_theme_support};
pub use template_loader::{get_the_block_template_html, locate_block_template, resolve_block_template};
pub use theme::WpTheme;
pub use themes::{switch_theme, wp_get_theme, wp_get_themes};

use rf_core::hooks::action_fn;
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

/// `wp_is_block_theme()`.
pub fn wp_is_block_theme(ctx: &Ctx) -> bool {
    themes::wp_get_theme(ctx, "", "").is_block_theme(ctx)
}

/// `wp_theme_get_element_class_name( $element )`: the class name theme.json uses for an
/// element (`button` → `wp-element-button`), empty when the element has none.
pub fn wp_theme_get_element_class_name(element: &str) -> String {
    rf_themejson::theme_json::ThemeJson::get_element_class_name(element).to_string()
}

/// The theme part of wp-settings.php for one request: `do_action( 'setup_theme' )`,
/// `wp_set_template_globals()`, syncing rf-themejson's theme environment, including the active themes' functions.php
/// ([`functions::load_theme_functions`]) and `do_action( 'after_setup_theme' )`.
pub fn wp_settings_theme_setup(ctx: &Ctx) {
    rf_core::hooks::do_action(ctx, "setup_theme", &[]);
    // Define the template related constants and globals.
    dirs::wp_set_template_globals(ctx);
    supports::sync_theme_env(ctx);
    functions::load_theme_functions(ctx);
    rf_core::hooks::do_action(ctx, "after_setup_theme", &[]);
    supports::sync_theme_env(ctx);
}

fn add_boot_action(b: &mut AppBuilder, tag: &str, id: &str, priority: i32, f: impl Fn(&Ctx) + Send + Sync + 'static) {
    b.hooks.add_filter_arc(tag, id, priority, action_fn(move |ctx, _| f(ctx)));
}

/// Installs the crate at boot: registries, hook points in rf-blocks/rf-assets (only those
/// still unset), the bundled themes' functions, the boot-active theme's patterns and the
/// theme hooks of default-filters.php:
///
/// | hook | callback | priority |
/// |---|---|---|
/// | `plugins_loaded` | `wp_initialize_theme_preview_hooks` | 1 |
/// | `setup_theme` | `create_initial_theme_features` | 0 |
/// | `after_setup_theme` | `_add_default_theme_supports`, `wp_setup_widgets_block_editor`, `wp_enable_block_templates` | 1 |
/// | `init` | `_register_theme_block_patterns` | 10 |
/// | `init` | `check_theme_switched` | 99 |
/// | `wp_loaded` | `_custom_header_background_just_in_time`, `_add_template_loader_filters` | 10 |
/// | `wp_head` | `locale_stylesheet`, `_custom_logo_header_styles` | 10 |
/// | `wp_head` | `wp_custom_css_cb` | 101 |
/// | `embed_head` | `locale_stylesheet` | 30 |
/// | `wp_get_custom_css` | `wp_replace_insecure_home_url` | 10 |
/// | `theme_wp_navigation_templates` | `__return_empty_array` | 10 |
/// | `switch_theme`, `start_previewing_theme` | `wp_clean_theme_json_cache` | 10 |
/// | `delete_attachment` | `_delete_attachment_theme_mod` | 10 |
/// | `render_block_context` | `_block_template_render_without_post_block_context` | 10 |
/// | `wp_enqueue_scripts` | `wp_enqueue_block_template_skip_link` | 10 |
/// | `wp_footer` | `the_block_template_skip_link` | 10 |
/// | `rest_pre_insert_wp_template(_part)` | `inject_ignored_hooked_blocks_metadata_attributes` | 10 |
pub fn register(b: &mut AppBuilder) {
    b.registry::<slots::ThemeSlots>();
    b.registry::<block_templates::BootBlockTemplates>();
    b.registry::<supports::InitialThemeFeaturesCache>();
    {
        let cbs = b.registry::<supports::ThemeCallbacks>();
        cbs.callbacks.entry("_custom_background_cb".into()).or_insert_with(|| {
            Arc::new(|ctx: &Ctx| {
                mods::_custom_background_cb(ctx);
                Value::Null
            })
        });
        cbs.callbacks
            .entry("is_front_page".into())
            .or_insert_with(|| Arc::new(|ctx: &Ctx| Value::Bool(slots::query_facts(ctx).is_front_page)));
    }
    functions::register_bundled_theme_functions(b);

    // rf-blocks hook points.
    {
        let hp = b.registry::<rf_blocks::BlockHookPoints>();
        if hp.load_pattern_file.is_none() {
            hp.load_pattern_file = Some(Arc::new(php_template::load_pattern_file));
        }
        if hp.get_stylesheet.is_none() {
            hp.get_stylesheet = Some(Arc::new(dirs::get_stylesheet));
        }
    }
    // rf-assets providers.
    {
        let p = rf_assets::env::providers_mut(b);
        if p.is_block_theme.is_none() {
            p.is_block_theme = Some(Arc::new(wp_is_block_theme));
        }
        if p.theme_has_theme_json.is_none() {
            p.theme_has_theme_json = Some(Arc::new(rf_themejson::theme_env::wp_theme_has_theme_json));
        }
        if p.current_theme_supports.is_none() {
            p.current_theme_supports = Some(Arc::new(|ctx: &Ctx, f: &str| supports::current_theme_supports(ctx, f, &[])));
        }
        if p.editor_styles.is_none() {
            p.editor_styles = Some(Arc::new(mods::editor_styles));
        }
        if p.custom_css.is_none() {
            p.custom_css = Some(Arc::new(|ctx: &Ctx| mods::wp_get_custom_css(ctx, "")));
        }
        if p.theme_root_name.is_none() {
            p.theme_root_name = Some(Arc::new(|ctx: &Ctx| util::basename(&dirs::get_theme_root(ctx, ""))));
        }
    }

    // Boot-time registrations of the active theme (needs the options table).
    let active = b.with_ctx(|ctx| {
        if !ctx.app.has_db() {
            return None;
        }
        Some(dirs::wp_get_active_and_valid_themes(ctx).iter().map(|d| util::basename(d)).collect::<Vec<_>>())
    });
    if let Some(active) = active {
        let funcs = b.registry::<functions::ThemeFunctionsRegistry>().clone();
        for slug in active.iter().rev() {
            if let Some(f) = funcs.themes.get(slug) {
                f.boot(b);
            }
        }
        patterns::register_theme_block_patterns_at_boot(b);
    }

    // default-filters.php (theme parts).
    add_boot_action(b, "plugins_loaded", "wp_initialize_theme_preview_hooks", 1, previews::wp_initialize_theme_preview_hooks);
    add_boot_action(b, "setup_theme", "create_initial_theme_features", 0, supports::create_initial_theme_features);
    add_boot_action(b, "after_setup_theme", "_add_default_theme_supports", 1, supports::_add_default_theme_supports);
    add_boot_action(b, "after_setup_theme", "wp_setup_widgets_block_editor", 1, supports::wp_setup_widgets_block_editor);
    add_boot_action(b, "after_setup_theme", "wp_enable_block_templates", 1, supports::wp_enable_block_templates);
    add_boot_action(b, "init", "_register_theme_block_patterns", 10, patterns::_register_theme_block_patterns);
    add_boot_action(b, "init", "check_theme_switched", 99, themes::check_theme_switched);
    add_boot_action(b, "wp_loaded", "_custom_header_background_just_in_time", 10, supports::_custom_header_background_just_in_time);
    add_boot_action(b, "wp_loaded", "_add_template_loader_filters", 10, |ctx| {
        template_loader::_add_template_loader_filters(ctx);
    });
    add_boot_action(b, "wp_head", "locale_stylesheet", 10, dirs::locale_stylesheet);
    add_boot_action(b, "wp_head", "_custom_logo_header_styles", 10, supports::_custom_logo_header_styles);
    add_boot_action(b, "wp_head", "wp_custom_css_cb", 101, mods::wp_custom_css_cb);
    add_boot_action(b, "embed_head", "locale_stylesheet", 30, dirs::locale_stylesheet);
    b.hooks.add_filter("wp_get_custom_css", "wp_replace_insecure_home_url", 10, |ctx, v, _| {
        Value::String(mods::wp_replace_insecure_home_url(ctx, &rf_core::php::to_php_string(&v)))
    });
    b.hooks.add_filter("theme_wp_navigation_templates", "__return_empty_array", 10, |_, _, _| Value::Array(Vec::new()));
    for tag in ["switch_theme", "start_previewing_theme"] {
        add_boot_action(b, tag, "wp_clean_theme_json_cache", 10, rf_themejson::global_styles::wp_clean_theme_json_cache);
    }
    b.hooks.add_filter_arc(
        "delete_attachment",
        "_delete_attachment_theme_mod",
        10,
        action_fn(|ctx, args| {
            let id = args.first().map(rf_core::php::value_intval).unwrap_or(0);
            if id > 0
                && let Err(e) = mods::_delete_attachment_theme_mod(ctx, id as u64)
            {
                tracing::warn!("_delete_attachment_theme_mod: {e}");
            }
        }),
    );
    b.hooks.add_filter("render_block_context", "_block_template_render_without_post_block_context", 10, |_, v, _| {
        template_loader::_block_template_render_without_post_block_context(v)
    });
    add_boot_action(b, "wp_enqueue_scripts", "wp_enqueue_block_template_skip_link", 10, template_loader::wp_enqueue_block_template_skip_link);
    add_boot_action(b, "wp_footer", "the_block_template_skip_link", 10, template_loader::the_block_template_skip_link);
    // `pre_wp_unique_post_slug` → `wp_filter_wp_template_unique_post_slug` and
    // `save_post_wp_template_part` → `wp_set_unique_slug_on_create_template_part` are
    // registered by rf-models (`rf_models::register`); the ports here are kept as API.
    for tag in ["rest_pre_insert_wp_template", "rest_pre_insert_wp_template_part"] {
        b.hooks.add_filter(tag, "inject_ignored_hooked_blocks_metadata_attributes", 10, |ctx, v, _| {
            match block_templates::inject_ignored_hooked_blocks_metadata_attributes(ctx, v.clone()) {
                Ok(v) => v,
                Err(e) => rf_core::json!({"code": e.get_error_codes().first().cloned().unwrap_or_default(), "message": e.get_error_message()}),
            }
        });
    }
}
