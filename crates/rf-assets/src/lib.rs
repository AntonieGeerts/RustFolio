//! # rf-assets — scripts, styles and script modules (WordPress 7.1.5 port)
//!
//! Ports `class-wp-dependencies.php`, `class-wp-dependency.php`, `class-wp-scripts.php`,
//! `class-wp-styles.php`, `class-wp-script-modules.php`, `functions.wp-scripts.php`,
//! `functions.wp-styles.php`, `script-modules.php` and `script-loader.php`.
//!
//! ## Architecture
//! * Boot: [`register`] reads the core asset data (`script-loader-packages.php`,
//!   `script-modules-packages.php`, `blocks/blocks-json.php`, the block CSS file list, the
//!   emoji loader, the view-transitions CSS) and prebuilds `WP_Scripts` templates (front-end
//!   and admin) and a `WP_Styles` template into [`registry::AssetsRegistry`].
//! * Request: [`scripts::wp_scripts`] / [`styles::wp_styles`] / [`script_modules::wp_script_modules`]
//!   clone the template into `ctx.st::<…>()` and run the initializers (the
//!   `wp_default_scripts` / `wp_default_styles` actions): localizations, nonces, URLs,
//!   translations, inline scripts. Other crates add initializers with
//!   [`registry::add_scripts_initializer`], [`registry::add_styles_initializer`],
//!   [`registry::add_modules_initializer`].
//! * Output goes through the request's own output (`ctx.echo`, `ctx.ob_start`,
//!   `ctx.capture`): [`output`] keeps the old function names as thin wrappers
//!   (nothing is buffered separately; [`output::take_output`] is a compatibility shim).
//! * Theme/auth/l10n facts come from [`env::AssetProviders`] (install with
//!   [`env::providers_mut`]; [`env::providers`] borrows them, no per-call copy); the nonce
//!   provider (`create_nonce`) is wired to rf-auth by the server. Request facts (`is_admin`,
//!   …) via [`env::set_request_flags`]; the block editor screen via
//!   [`env::set_block_editor_screen`] or the `block_editor_screen` provider.
//! * Block types and block styles are read from rf-blocks ([`env::block_types`],
//!   [`env::block_styles`]: the request block-styles registry) unless a provider overrides
//!   them.
//! * The style engine: one set of `WP_Style_Engine_CSS_Rules_Store`s per request, owned by
//!   rf-themejson; [`style_engine`] is a facade over it and `wp_enqueue_stored_styles()`
//!   prints from it (`AssetProviders::style_engine_stores` is deprecated and ignored).
//!   `$editor_styles` through `AssetProviders::editor_styles`.
//! * `register_core_block_style_handles()` copies registrations built once per App
//!   ([`default_styles::CoreBlockStyleTemplates`]).
//!
//! ## Public API (main entry points)
//! * Scripts ([`scripts`]): `wp_register_script(ctx, handle, src, deps, ver, ScriptArgs)`,
//!   `wp_enqueue_script`, `wp_enqueue_script_handle`, `wp_dequeue_script`,
//!   `wp_deregister_script`, `wp_script_is`, `wp_script_add_data`, `wp_add_inline_script`,
//!   `wp_localize_script`, `wp_set_script_translations`, `wp_print_scripts`, `wp_scripts`,
//!   `with_scripts`, struct `WpScripts` (`do_items`, `do_item`, `print_translations`, …).
//! * Styles ([`styles`]): `wp_register_style(ctx, handle, src, deps, ver, media)`,
//!   `wp_enqueue_style`, `wp_enqueue_style_handle`, `wp_dequeue_style`, `wp_deregister_style`,
//!   `wp_style_is`, `wp_style_add_data`, `wp_add_inline_style`, `wp_print_styles`,
//!   `wp_styles`, `with_styles`, struct `WpStyles`.
//! * Script modules ([`script_modules`]): `wp_register_script_module`,
//!   `wp_enqueue_script_module`, `wp_enqueue_script_module_id`, `wp_dequeue_script_module`,
//!   `wp_deregister_script_module`, `wp_set_script_module_translations`,
//!   `wp_script_modules`, `with_script_modules`, struct `WpScriptModules` (import map,
//!   modulepreload links, module data, translations, a11y HTML).
//! * Loader ([`loader`]): `print_head_scripts`, `print_footer_scripts`,
//!   `wp_print_head_scripts`, `_wp_footer_scripts`, `wp_print_footer_scripts`,
//!   `wp_enqueue_scripts`, `print_admin_styles`, `print_late_styles`, `_print_styles`,
//!   `script_concat_settings`, `set_concatenate_scripts`, `wp_common_block_scripts_and_styles`,
//!   `wp_enqueue_global_styles`, `wp_should_load_separate_core_block_assets`,
//!   `wp_should_load_block_assets_on_demand`, `wp_should_load_block_editor_scripts_and_styles`,
//!   `wp_enqueue_registered_block_scripts_and_styles`, `enqueue_block_styles_assets`,
//!   `enqueue_editor_block_styles_assets`, `wp_maybe_inline_styles`,
//!   `_wp_normalize_relative_css_links`, `wp_enqueue_stored_styles`,
//!   `wp_enqueue_block_support_styles`, `wp_enqueue_block_style(ctx, block, BlockStyleArgs)`,
//!   `wp_enqueue_classic_theme_styles`, `wp_enqueue_command_palette_assets`,
//!   `wp_load_classic_theme_block_styles_on_demand`, emoji (`wp_enqueue_emoji_styles`,
//!   `print_emoji_detection_script`, `_print_emoji_detection_script`, `print_emoji_styles`),
//!   `load_scripts_response`, `load_styles_response`.
//! * Defaults: [`default_scripts`] (`wp_default_scripts_*`, `wp_just_in_time_script_localization`,
//!   `wp_localize_jquery_ui_datepicker`), [`default_packages`] (vendor/packages/TinyMCE,
//!   `wp_default_packages_inline_scripts`, `wp_tinymce_inline_scripts`,
//!   `wp_get_script_polyfill`), [`default_styles`] (`wp_default_styles_*`,
//!   `register_core_block_style_handles`, `register_admin_color_schemes`,
//!   `wp_admin_css_color`, `wp_style_loader_src`), [`registry::wp_default_script_modules`].
//! * Tags ([`tags`]): `wp_get_script_tag`, `wp_print_script_tag`, `wp_get_inline_script_tag`,
//!   `wp_print_inline_script_tag`, `wp_sanitize_script_attributes`,
//!   `wp_remove_surrounding_empty_script_tags`, `wp_js_dataset_name`,
//!   `wp_html_custom_data_attribute_name`.
//! * Late style hoisting ([`hoist`]): `wp_hoist_late_printed_styles` (classic themes with
//!   on-demand block styles; hooked on `wp_template_enhancement_output_buffer_started` by
//!   `wp_load_classic_theme_block_styles_on_demand`, rewrites the
//!   `wp_template_enhancement_output_buffer`), with a small HTML tag scanner.
//! * Style engine store ([`style_engine`]): `store_css_rule`,
//!   `wp_style_engine_get_stylesheet_from_context`,
//!   `wp_style_engine_get_stylesheet_from_css_rules`, `safecss_filter_attr`.
//! * Translations ([`l10n`]): `load_script_textdomain`, `load_script_module_textdomain`,
//!   `load_script_translations`.
//! * Resource hints ([`resource_hints`]): `wp_resource_hints`, `get_resource_hints`,
//!   `wp_dependencies_unique_hosts` (hooked on `wp_head` @2, `login_head` @8,
//!   `admin_print_styles` @1, `customize_controls_print_styles` @1).
//! * Escaping helpers ([`esc`]): `esc_url`, `esc_url_protocols`, `esc_url_raw`, `esc_js`,
//!   `wp_make_link_relative`.
//!
//! ## Bridge hooks for crates that cannot depend on rf-assets
//! Actions: `rf_register_script` / `rf_enqueue_script` `(handle, src, deps[], ver, args)`,
//! `rf_register_style` / `rf_enqueue_style` `(handle, src, deps[], ver, media)`,
//! `rf_add_inline_script` `(handle, data, position)`, `rf_add_inline_style` `(handle, css)`,
//! `rf_localize_script` `(handle, object_name, l10n)`,
//! `rf_register_script_module` / `rf_enqueue_script_module` `(id, src, deps[], version, args)`,
//! `rf_style_engine_store_css_rule` `(store, selector, {prop: value}, rules_group)`,
//! `rf_enqueue_block_support_styles` `(css, priority)`.
//! Filters: `rf_script_is` / `rf_style_is` (`false`, handle, status) → bool,
//! `rf_style_engine_get_stylesheet_from_context` (`""`, context) → CSS.

#![recursion_limit = "256"]

pub mod default_packages;
pub mod default_scripts;
pub mod default_styles;
pub mod dependencies;
pub mod env;
pub mod esc;
pub mod hoist;
pub mod l10n;
pub mod loader;
pub mod output;
pub mod registry;
pub mod resource_hints;
pub mod script_modules;
pub mod scripts;
pub mod style_engine;
pub mod styles;
pub mod tags;

use rf_core::hooks::Hooks;
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Value, json};

/// Install this crate's hooks and registries at boot.
pub fn register(b: &mut AppBuilder) {
    registry::build(b);
    b.registry::<default_styles::CoreBlockStyleTemplates>();
    // wp-admin/load-scripts.php / load-styles.php: the concatenated core scripts/styles
    // every admin screen links to (`$concatenate_scripts`). PHP runs them without loading
    // WordPress; the server skips the bootstrap for them (rustfolio::dispatch).
    let routes = b.registry::<rf_core::routes::Routes>();
    routes.script("wp-admin/load-scripts.php", std::sync::Arc::new(|ctx: &Ctx| Ok(loader::load_scripts_response(ctx))));
    routes.script("wp-admin/load-styles.php", std::sync::Arc::new(|ctx: &Ctx| Ok(loader::load_styles_response(ctx))));
    let h = &mut b.hooks;
    install_default_hooks(h);
    install_bridge_hooks(h);
}

fn act(h: &mut Hooks, tag: &str, id: &str, priority: i32, f: fn(&Ctx)) {
    h.add_action(tag, id, priority, move |ctx, _| f(ctx));
}

fn install_default_hooks(h: &mut Hooks) {
    // wp_resource_hints() (default-filters.php / admin-filters.php).
    act(h, "wp_head", "wp_resource_hints", 2, resource_hints::wp_resource_hints);
    act(h, "login_head", "wp_resource_hints", 8, resource_hints::wp_resource_hints);
    act(h, "customize_controls_print_styles", "wp_resource_hints", 1, resource_hints::wp_resource_hints);
    // `if ( ! is_customize_preview() ) add_action( 'admin_print_styles', ... )`.
    act(h, "admin_print_styles", "wp_resource_hints", 1, |ctx| {
        if !env::is_customize_preview(ctx) {
            resource_hints::wp_resource_hints(ctx);
        }
    });
    // wp_head / wp_footer (default-filters.php).
    act(
        h,
        "wp_head",
        "wp_enqueue_scripts",
        1,
        loader::wp_enqueue_scripts,
    );
    act(
        h,
        "wp_head",
        "wp_maybe_inline_styles",
        1,
        loader::wp_maybe_inline_styles,
    );
    act(
        h,
        "wp_head",
        "print_emoji_detection_script",
        7,
        loader::print_emoji_detection_script,
    );
    act(h, "wp_head", "wp_print_styles", 8, |ctx| {
        styles::wp_print_styles(ctx, None);
    });
    act(h, "wp_head", "wp_print_head_scripts", 9, |ctx| {
        loader::wp_print_head_scripts(ctx);
    });
    act(
        h,
        "wp_footer",
        "wp_enqueue_global_styles",
        1,
        loader::wp_enqueue_global_styles,
    );
    act(h, "wp_footer", "wp_enqueue_stored_styles", 1, |ctx| {
        loader::wp_enqueue_stored_styles(ctx, None)
    });
    act(
        h,
        "wp_footer",
        "wp_maybe_inline_styles",
        1,
        loader::wp_maybe_inline_styles,
    );
    act(
        h,
        "wp_footer",
        "wp_print_footer_scripts",
        20,
        loader::wp_print_footer_scripts,
    );
    act(
        h,
        "wp_print_footer_scripts",
        "_wp_footer_scripts",
        10,
        loader::_wp_footer_scripts,
    );

    act(
        h,
        "wp_enqueue_scripts",
        "wp_enqueue_emoji_styles",
        10,
        loader::wp_enqueue_emoji_styles,
    );
    act(
        h,
        "wp_print_styles",
        "print_emoji_styles",
        10,
        loader::print_emoji_styles,
    );
    act(
        h,
        "wp_enqueue_scripts",
        "wp_localize_jquery_ui_datepicker",
        1000,
        default_scripts::wp_localize_jquery_ui_datepicker,
    );
    act(
        h,
        "wp_enqueue_scripts",
        "wp_common_block_scripts_and_styles",
        10,
        loader::wp_common_block_scripts_and_styles,
    );
    act(
        h,
        "wp_enqueue_scripts",
        "wp_enqueue_classic_theme_styles",
        10,
        loader::wp_enqueue_classic_theme_styles,
    );
    act(
        h,
        "wp_enqueue_scripts",
        "wp_enqueue_global_styles",
        10,
        loader::wp_enqueue_global_styles,
    );
    act(
        h,
        "wp_enqueue_scripts",
        "wp_enqueue_stored_styles",
        10,
        |ctx| loader::wp_enqueue_stored_styles(ctx, None),
    );

    // Login.
    act(h, "login_head", "wp_print_head_scripts", 9, |ctx| {
        loader::wp_print_head_scripts(ctx);
    });
    act(h, "login_head", "print_admin_styles", 9, |ctx| {
        loader::print_admin_styles(ctx);
    });
    act(
        h,
        "login_footer",
        "wp_print_footer_scripts",
        20,
        loader::wp_print_footer_scripts,
    );

    // Admin (default-filters.php, then admin-filters.php).
    act(
        h,
        "admin_enqueue_scripts",
        "wp_localize_jquery_ui_datepicker",
        1000,
        default_scripts::wp_localize_jquery_ui_datepicker,
    );
    act(
        h,
        "admin_enqueue_scripts",
        "wp_common_block_scripts_and_styles",
        10,
        loader::wp_common_block_scripts_and_styles,
    );
    act(
        h,
        "admin_enqueue_scripts",
        "wp_enqueue_command_palette_assets",
        10,
        loader::wp_enqueue_command_palette_assets,
    );
    act(
        h,
        "admin_enqueue_scripts",
        "wp_enqueue_view_transitions_admin_css",
        10,
        loader::wp_enqueue_view_transitions_admin_css,
    );
    act(
        h,
        "admin_init",
        "register_admin_color_schemes",
        1,
        default_styles::register_admin_color_schemes,
    );
    act(
        h,
        "admin_print_scripts",
        "print_emoji_detection_script",
        10,
        loader::print_emoji_detection_script,
    );
    act(h, "admin_print_scripts", "print_head_scripts", 20, |ctx| {
        loader::print_head_scripts(ctx);
    });
    act(
        h,
        "admin_print_footer_scripts",
        "_wp_footer_scripts",
        10,
        loader::_wp_footer_scripts,
    );
    act(
        h,
        "admin_enqueue_scripts",
        "wp_enqueue_emoji_styles",
        10,
        loader::wp_enqueue_emoji_styles,
    );
    act(
        h,
        "admin_print_styles",
        "print_emoji_styles",
        10,
        loader::print_emoji_styles,
    );
    act(h, "admin_print_styles", "print_admin_styles", 20, |ctx| {
        loader::print_admin_styles(ctx);
    });

    // Block assets.
    act(
        h,
        "enqueue_block_assets",
        "wp_enqueue_classic_theme_styles",
        10,
        loader::wp_enqueue_classic_theme_styles,
    );
    act(
        h,
        "enqueue_block_assets",
        "wp_enqueue_registered_block_scripts_and_styles",
        10,
        loader::wp_enqueue_registered_block_scripts_and_styles,
    );
    act(
        h,
        "enqueue_block_assets",
        "enqueue_block_styles_assets",
        30,
        loader::enqueue_block_styles_assets,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "wp_enqueue_registered_block_scripts_and_styles",
        10,
        loader::wp_enqueue_registered_block_scripts_and_styles,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "enqueue_editor_block_styles_assets",
        10,
        loader::enqueue_editor_block_styles_assets,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "wp_enqueue_editor_block_directory_assets",
        10,
        loader::wp_enqueue_editor_block_directory_assets,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "wp_enqueue_editor_format_library_assets",
        10,
        loader::wp_enqueue_editor_format_library_assets,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "wp_enqueue_block_editor_script_modules",
        10,
        script_modules::wp_enqueue_block_editor_script_modules,
    );
    act(
        h,
        "enqueue_block_editor_assets",
        "wp_enqueue_global_styles_css_custom_properties",
        10,
        loader::wp_enqueue_global_styles_css_custom_properties,
    );
    act(
        h,
        "init",
        "register_core_block_style_handles",
        9,
        default_styles::register_core_block_style_handles,
    );

    // Embeds.
    act(
        h,
        "embed_head",
        "print_emoji_detection_script",
        10,
        loader::print_emoji_detection_script,
    );
    act(h, "embed_head", "wp_print_head_scripts", 20, |ctx| {
        loader::wp_print_head_scripts(ctx);
    });
    act(h, "embed_head", "wp_print_styles", 20, |ctx| {
        styles::wp_print_styles(ctx, None);
    });
    act(
        h,
        "enqueue_embed_scripts",
        "wp_enqueue_emoji_styles",
        10,
        loader::wp_enqueue_emoji_styles,
    );
    act(
        h,
        "embed_footer",
        "wp_print_footer_scripts",
        20,
        loader::wp_print_footer_scripts,
    );

    // Scripts.
    act(
        h,
        "wp_print_scripts",
        "wp_just_in_time_script_localization",
        10,
        default_scripts::wp_just_in_time_script_localization,
    );
    h.add_filter(
        "print_scripts_array",
        "wp_prototype_before_jquery",
        10,
        |_, v, _| {
            let list: Vec<String> = match &v {
                Value::Array(a) => a.iter().map(to_php_string).collect(),
                _ => return v,
            };
            json!(loader::wp_prototype_before_jquery(list))
        },
    );
    h.add_filter(
        "style_loader_src",
        "wp_style_loader_src",
        10,
        default_styles::style_loader_src_filter,
    );
    h.add_filter(
        "heartbeat_settings",
        "wp_heartbeat_settings",
        10,
        default_scripts::wp_heartbeat_settings,
    );
    // `wp_heartbeat_set_suspension` (admin-filters.php) is not hooked: in WordPress it is added
    // after `$wp_scripts` was instantiated during `init`, so it never affects heartbeatSettings.
    h.add_filter(
        "wp_script_attributes",
        "add_load_on_client_navigation_attribute_to_script_modules",
        10,
        |ctx, v, _| {
            script_modules::add_load_on_client_navigation_attribute_to_script_modules(ctx, v)
        },
    );

    // Script modules (`wp_script_modules()->add_hooks()` on after_setup_theme).
    act(
        h,
        "after_setup_theme",
        "WP_Script_Modules::add_hooks",
        10,
        script_modules_add_hooks,
    );
}

/// `WP_Script_Modules::add_hooks()`.
pub fn script_modules_add_hooks(ctx: &Ctx) {
    use rf_core::hooks::add_action;
    use script_modules::with_script_modules as m;
    let block_theme = env::wp_is_block_theme(ctx);
    let position = if block_theme { "wp_head" } else { "wp_footer" };
    add_action(
        ctx,
        position,
        "WP_Script_Modules::print_import_map",
        10,
        |ctx, _| m(ctx, (), |s| s.print_import_map(ctx)),
    );
    if block_theme {
        add_action(
            ctx,
            "wp_head",
            "WP_Script_Modules::print_head_enqueued_script_modules",
            10,
            |ctx, _| m(ctx, (), |s| s.print_head_enqueued_script_modules(ctx)),
        );
    }
    add_action(
        ctx,
        "wp_footer",
        "WP_Script_Modules::print_enqueued_script_modules",
        10,
        |ctx, _| m(ctx, (), |s| s.print_enqueued_script_modules(ctx)),
    );
    add_action(
        ctx,
        position,
        "WP_Script_Modules::print_script_module_preloads",
        10,
        |ctx, _| m(ctx, (), |s| s.print_script_module_preloads(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_import_map",
        9,
        |ctx, _| m(ctx, (), |s| s.print_import_map(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_enqueued_script_modules",
        10,
        |ctx, _| m(ctx, (), |s| s.print_enqueued_script_modules(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_script_module_preloads",
        10,
        |ctx, _| m(ctx, (), |s| s.print_script_module_preloads(ctx)),
    );
    add_action(
        ctx,
        "wp_footer",
        "WP_Script_Modules::print_script_module_translations",
        21,
        |ctx, _| m(ctx, (), |s| s.print_script_module_translations(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_script_module_translations",
        11,
        |ctx, _| m(ctx, (), |s| s.print_script_module_translations(ctx)),
    );
    add_action(
        ctx,
        "wp_footer",
        "WP_Script_Modules::print_script_module_data",
        10,
        |ctx, _| m(ctx, (), |s| s.print_script_module_data(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_script_module_data",
        10,
        |ctx, _| m(ctx, (), |s| s.print_script_module_data(ctx)),
    );
    add_action(
        ctx,
        "wp_footer",
        "WP_Script_Modules::print_a11y_script_module_html",
        20,
        |ctx, _| m(ctx, (), |s| s.print_a11y_script_module_html(ctx)),
    );
    add_action(
        ctx,
        "admin_print_footer_scripts",
        "WP_Script_Modules::print_a11y_script_module_html",
        20,
        |ctx, _| m(ctx, (), |s| s.print_a11y_script_module_html(ctx)),
    );
}

fn arg_str(a: &[Value], i: usize) -> String {
    a.get(i).map(to_php_string).unwrap_or_default()
}

fn arg_list(a: &[Value], i: usize) -> Vec<String> {
    match a.get(i) {
        Some(Value::Array(v)) => v.iter().map(to_php_string).collect(),
        Some(Value::Object(m)) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

fn arg_ver(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Bool(false))
}

fn install_bridge_hooks(h: &mut Hooks) {
    fn script(ctx: &Ctx, a: &[Value], enqueue: bool) {
        let deps = arg_list(a, 2);
        let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
        let args = scripts::ScriptArgs::from_value(a.get(4).unwrap_or(&Value::Null));
        if enqueue {
            scripts::wp_enqueue_script(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                &deps,
                arg_ver(a, 3),
                args,
            );
        } else {
            scripts::wp_register_script(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                &deps,
                arg_ver(a, 3),
                args,
            );
        }
    }
    fn style(ctx: &Ctx, a: &[Value], enqueue: bool) {
        let deps = arg_list(a, 2);
        let deps: Vec<&str> = deps.iter().map(String::as_str).collect();
        let media = a
            .get(4)
            .map(to_php_string)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "all".into());
        if enqueue {
            styles::wp_enqueue_style(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                &deps,
                arg_ver(a, 3),
                &media,
            );
        } else {
            styles::wp_register_style(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                &deps,
                arg_ver(a, 3),
                &media,
            );
        }
    }
    fn module(ctx: &Ctx, a: &[Value], enqueue: bool) {
        let deps: Vec<script_modules::ModuleDependency> = match a.get(2) {
            Some(Value::Array(v)) => v
                .iter()
                .filter_map(script_modules::ModuleDependency::from_value)
                .collect(),
            _ => Vec::new(),
        };
        let mut args = script_modules::ModuleArgs::default();
        if let Some(Value::Object(m)) = a.get(4) {
            args.in_footer = m.get("in_footer").is_some_and(rf_core::php::truthy);
            args.fetchpriority = m.get("fetchpriority").map(to_php_string);
        }
        if enqueue {
            script_modules::wp_enqueue_script_module(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                deps,
                arg_ver(a, 3),
                args,
            );
        } else {
            script_modules::wp_register_script_module(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                deps,
                arg_ver(a, 3),
                args,
            );
        }
    }
    h.add_action("rf_register_script", "rf-assets", 10, |ctx, a| {
        script(ctx, a, false)
    });
    h.add_action("rf_enqueue_script", "rf-assets", 10, |ctx, a| {
        script(ctx, a, true)
    });
    h.add_action("rf_register_style", "rf-assets", 10, |ctx, a| {
        style(ctx, a, false)
    });
    h.add_action("rf_enqueue_style", "rf-assets", 10, |ctx, a| {
        style(ctx, a, true)
    });
    h.add_action("rf_register_script_module", "rf-assets", 10, |ctx, a| {
        module(ctx, a, false)
    });
    h.add_action("rf_enqueue_script_module", "rf-assets", 10, |ctx, a| {
        module(ctx, a, true)
    });
    h.add_action("rf_add_inline_script", "rf-assets", 10, |ctx, a| {
        let pos = a
            .get(2)
            .map(to_php_string)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "after".into());
        scripts::wp_add_inline_script(ctx, &arg_str(a, 0), &arg_str(a, 1), &pos);
    });
    h.add_action("rf_add_inline_style", "rf-assets", 10, |ctx, a| {
        styles::wp_add_inline_style(ctx, &arg_str(a, 0), &arg_str(a, 1));
    });
    h.add_action("rf_localize_script", "rf-assets", 10, |ctx, a| {
        scripts::wp_localize_script(
            ctx,
            &arg_str(a, 0),
            &arg_str(a, 1),
            a.get(2).cloned().unwrap_or(Value::Null),
        );
    });
    h.add_action(
        "rf_style_engine_store_css_rule",
        "rf-assets",
        10,
        |ctx, a| {
            let decls = style_engine::CssDeclarations::from_value(a.get(2).unwrap_or(&Value::Null));
            style_engine::store_css_rule(
                ctx,
                &arg_str(a, 0),
                &arg_str(a, 1),
                &decls,
                &arg_str(a, 3),
            );
        },
    );
    h.add_action(
        "rf_enqueue_block_support_styles",
        "rf-assets",
        10,
        |ctx, a| {
            let priority = a
                .get(1)
                .map(rf_core::php::value_intval)
                .filter(|p| *p != 0)
                .unwrap_or(10) as i32;
            loader::wp_enqueue_block_support_styles(ctx, &arg_str(a, 0), priority);
        },
    );
    h.add_filter("rf_script_is", "rf-assets", 10, |ctx, _, a| {
        let status = a
            .get(1)
            .map(to_php_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "enqueued".into());
        json!(scripts::wp_script_is(ctx, &arg_str(a, 0), &status))
    });
    h.add_filter("rf_style_is", "rf-assets", 10, |ctx, _, a| {
        let status = a
            .get(1)
            .map(to_php_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "enqueued".into());
        json!(styles::wp_style_is(ctx, &arg_str(a, 0), &status))
    });
    h.add_filter(
        "rf_style_engine_get_stylesheet_from_context",
        "rf-assets",
        10,
        |ctx, _, a| {
            json!(style_engine::wp_style_engine_get_stylesheet_from_context(
                ctx,
                &arg_str(a, 0),
                &Default::default()
            ))
        },
    );
}
