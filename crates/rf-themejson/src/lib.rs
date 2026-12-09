//! # rf-themejson — theme.json, global styles and settings, the Style Engine, fonts
//!
//! A 1:1 port of WordPress' theme.json machinery:
//!
//! | WordPress | RustFolio |
//! |---|---|
//! | `WP_Theme_JSON` (class-wp-theme-json.php) | [`theme_json::ThemeJson`], [`theme_json::css`], [`theme_json::selectors`], [`theme_json::consts`] |
//! | `WP_Theme_JSON_Schema` | [`schema::migrate`] |
//! | `WP_Theme_JSON_Resolver`, `WP_Theme_JSON_Data` | [`resolver`] |
//! | global-styles-and-settings.php | [`global_styles`] |
//! | `WP_Style_Engine*` (wp-includes/style-engine) | [`style_engine`] |
//! | `WP_Font_Face_Resolver`, `WP_Font_Face`, fonts.php | [`fonts`] |
//! | block-supports/typography.php (fluid typography) | [`typography`] |
//! | `wp_get_layout_definitions()` | [`layout`] |
//! | `WP_Block_Styles_Registry`, `wp_get_block_css_selector()`, `block_has_support()` | [`blocks`] |
//! | `WP_Duotone` (SVG filters / colour parsing) | [`duotone`] |
//! | `safecss_filter_attr()`, `wp_kses_bad_protocol()` | [`kses`] |
//! | `remove_accents()`, `sanitize_title()`, `esc_url_raw()`, `wp_parse_url()`, `wp_check_filetype()` | [`accents`], [`util`] |
//! | `translate_settings_using_i18n_schema()` (theme-i18n.json) | [`resolver::translate_theme_json`] |
//! | active theme facts (`get_stylesheet()`, `get_theme_file_uri()`, theme supports, …) | [`theme_env`] |
//!
//! ## Public API (main entry points)
//!
//! Global styles and settings:
//! * [`global_styles::wp_get_global_settings`]`(ctx, path: &[&str], &GlobalContext) -> Value`;
//!   [`global_styles::wp_get_global_settings_rc`] borrows the whole tree (no deep copy)
//! * [`global_styles::wp_get_global_styles`]`(ctx, path, &GlobalContext) -> Value`
//! * [`global_styles::wp_get_global_stylesheet`]`(ctx, types: &[&str]) -> String`
//! * [`global_styles::wp_enqueue_global_styles_css`]`(ctx, customizer_css, is_preview) -> String`
//! * [`global_styles::wp_add_global_styles_for_blocks`]`(ctx, on_demand, is_enqueued) -> Vec<BlockGlobalStyles>`
//! * [`global_styles::wp_get_global_styles_custom_css`], [`global_styles::wp_get_global_styles_svg_filters`]
//! * [`global_styles::wp_get_theme_data_custom_templates`], [`global_styles::wp_get_theme_data_template_parts`],
//!   [`global_styles::wp_get_theme_directory_pattern_slugs`], [`global_styles::wp_clean_theme_json_cache`],
//!   [`global_styles::wp_get_block_name_from_theme_json_path`], [`global_styles::wp_filter_out_block_nodes`]
//!
//! Resolver:
//! * [`resolver::get_core_data`], [`resolver::get_block_data`], [`resolver::get_theme_data`]`(ctx, with_supports)`,
//!   [`resolver::get_user_data`], [`resolver::get_merged_data`]`(ctx, origin) -> Rc<ThemeJson>`
//! * [`resolver::get_style_variations`]`(ctx, scope) -> Vec<Value>`, [`resolver::get_user_global_styles_post_id`],
//!   [`resolver::get_user_data_from_wp_global_styles`], [`resolver::resolve_theme_file_uris`],
//!   [`resolver::get_resolved_theme_uris`], [`resolver::clean_cached_data`], [`resolver::ThemeJsonData`]
//! * i18n: [`resolver::translate_theme_json`]`(ctx, Value, domain)`, [`resolver::translate_settings_using_i18n_schema`],
//!   [`resolver::translate_with_gettext_context`]; install the gettext lookup at boot with
//!   [`resolver::set_theme_json_translator`]
//!
//! `WP_Theme_JSON`:
//! * [`theme_json::ThemeJson::new`]`(ctx, &Value, origin)`, `merge`, `get_settings`, `get_raw_data`, `get_data`,
//!   `get_stylesheet(ctx, types, origins, &GetStylesheetOptions)`, `get_styles_for_block`, `get_root_layout_rules`,
//!   `get_layout_styles`, `get_custom_css`, `get_custom_templates`, `get_template_parts`, `get_patterns`,
//!   `get_svg_filters`, `get_styles_block_nodes`, `get_from_editor_settings`, `resolve_variables`,
//!   `remove_insecure_properties`, `scope_selector`, `get_element_class_name`
//! * [`theme_json::get_blocks_metadata`], [`theme_json::get_setting_nodes`], [`theme_json::css::get_style_nodes`],
//!   [`theme_json::css::get_block_nodes`], [`theme_json::css::compute_style_properties`],
//!   [`theme_json::css::compute_preset_vars`], [`theme_json::css::compute_theme_vars`],
//!   [`theme_json::css::compute_preset_classes`], [`theme_json::css::process_blocks_custom_css`],
//!   [`theme_json::compute_spacing_sizes`], [`theme_json::sanitize`], [`theme_json::is_safe_css_declaration`]
//!
//! Typography:
//! * [`typography::wp_get_typography_font_size_value`]`(ctx, preset, settings) -> Value`
//! * [`typography::wp_get_computed_fluid_typography_value`]`(&FluidTypographyArgs) -> Option<String>`
//! * [`typography::wp_get_typography_value_and_unit`]
//!
//! Style engine:
//! * [`style_engine::wp_style_engine_get_styles`]`(ctx, &Value, &StyleEngineOptions) -> StyleEngineOutput`
//! * [`style_engine::wp_style_engine_get_stylesheet_from_css_rules`], [`style_engine::wp_style_engine_get_stylesheet_from_context`]
//! * The request's `WP_Style_Engine_CSS_Rules_Store`s ([`style_engine::StyleEngineStores`]) are
//!   owned here — the only style engine store of RustFolio (rf-assets' `style_engine` module
//!   and its `rf_style_engine_*` bridge hooks store into and print from it):
//!   [`style_engine::store_css_rule`], [`style_engine::store_css_declarations`],
//!   [`style_engine::get_store_rules`], [`style_engine::get_store_names`],
//!   [`style_engine::remove_all_stores`]
//!
//! Fonts:
//! * [`fonts::wp_print_font_faces`]`(ctx, Option<&[Vec<FontFace>]>) -> String`,
//!   [`fonts::wp_print_font_faces_from_style_variations`], [`fonts::get_fonts_from_theme_json`]
//!
//! Theme environment:
//! * [`theme_env::theme_env`], [`theme_env::set_theme_env`], [`theme_env::update_theme_env`],
//!   [`theme_env::wp_theme_has_theme_json`], [`theme_env::wp_is_block_theme`], [`theme_env::get_theme_file_uri`],
//!   [`theme_env::current_theme_supports`] / [`theme_env::current_theme_supports_args`] (with the
//!   `current_theme_supports-{$feature}` filter), [`theme_env::get_theme_support`],
//!   [`theme_env::ThemeEnvCache`] (derived environments are cached at App level per theme),
//!   [`theme_env::wp_theme_get_file_path`] / [`theme_env::wp_theme_parent_get_file_path`] (`WP_Theme::get_file_path()`)
//!
//! Blocks: [`blocks::block_styles_registry`] (= rf-blocks' request `WP_Block_Styles_Registry`,
//! one registry for the whole request), [`blocks::register_block_style`],
//! [`blocks::register_block_style_at_boot`] (registers in rf-blocks' boot registry),
//! [`blocks::register_block_types`], [`blocks::wp_get_block_css_selector`], [`blocks::block_has_support`].
//!
//! ## Hooks
//! Filters honoured: `wp_theme_json_data_{default,blocks,theme,user}` (see
//! [`resolver::ThemeJsonData`]), `wp_theme_json_get_style_nodes`, `safe_style_css`,
//! `safecss_filter_attr_allow_css`, `kses_allowed_protocols`, `theme_file_uri`,
//! `theme_file_path`, `stylesheet_directory_uri`, `template_directory_uri`, `theme_root_uri`,
//! `sanitize_key`, `sanitize_html_class`, `clean_url`, `stylesheet`, `template`, `mime_types`,
//! `upload_mimes`, `gettext_with_context`, `gettext_with_context_{$domain}`.

pub mod accents;
pub mod arr;
pub mod blocks;
pub mod duotone;
pub mod fonts;
pub mod global_styles;
pub mod kses;
pub mod layout;
pub mod resolver;
pub mod schema;
pub mod style_engine;
pub mod theme_env;
pub mod theme_json;
pub mod typography;
pub mod util;

pub use global_styles::{
    GlobalContext, wp_get_global_settings, wp_get_global_settings_rc, wp_get_global_styles, wp_get_global_stylesheet,
};
pub use theme_json::ThemeJson;
pub use theme_json::css::GetStylesheetOptions;

use rf_core::AppBuilder;

/// Install this crate's hooks and registries at boot.
///
/// Registers the core block types list (read lazily from `blocks-json.php`), the capability
/// and translator hook registries, the App-level theme environment cache
/// ([`theme_env::ThemeEnvCache`]) and the font-face printing hooks:
/// `add_action( 'wp_head', 'wp_print_font_faces', 50 )` (default-filters.php) and
/// `add_action( 'admin_print_styles', 'wp_print_font_faces', 50 )` /
/// `add_action( 'admin_print_styles', 'wp_print_font_faces_from_style_variations', 50 )`
/// (admin-filters.php). They echo through `ctx.echo`.
pub fn register(b: &mut AppBuilder) {
    b.registry::<blocks::BootBlockStyles>();
    b.registry::<blocks::BlockTypesRegistry>();
    b.registry::<theme_json::CurrentUserCanHook>();
    b.registry::<resolver::ThemeJsonTranslatorHook>();
    b.registry::<theme_env::ThemeEnvCache>();
    register_font_face_hooks(&mut b.hooks);
}

/// The font-face hooks of default-filters.php / admin-filters.php (see [`register`]).
pub fn register_font_face_hooks(h: &mut rf_core::hooks::Hooks) {
    h.add_action("wp_head", "wp_print_font_faces", 50, |ctx, _| {
        ctx.echo(&fonts::wp_print_font_faces(ctx, None));
    });
    h.add_action("admin_print_styles", "wp_print_font_faces", 50, |ctx, _| {
        ctx.echo(&fonts::wp_print_font_faces(ctx, None));
    });
    h.add_action("admin_print_styles", "wp_print_font_faces_from_style_variations", 50, |ctx, _| {
        ctx.echo(&fonts::wp_print_font_faces_from_style_variations(ctx));
    });
}
