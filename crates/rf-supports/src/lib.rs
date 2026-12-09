//! # rf-supports — wp-includes/block-supports/* and `WP_Duotone` (WordPress 7.1.5)
//!
//! The style-producing block supports: the `apply` callbacks that turn block attributes into
//! wrapper classes/inline styles (picked up by [`rf_blocks::get_block_wrapper_attributes`]),
//! and the `render_block` / `render_block_data` / `pre_render_block` filters that post-process
//! rendered block markup and generate the `core-block-supports` stylesheet.
//!
//! | PHP file | Module |
//! |---|---|
//! | block-supports/colors.php | [`colors`] |
//! | block-supports/typography.php (+ fluid typography from rf-themejson) | [`typography`] |
//! | block-supports/border.php | [`border`] |
//! | block-supports/spacing.php | [`spacing`] |
//! | block-supports/dimensions.php | [`dimensions`] |
//! | block-supports/shadow.php | [`shadow`] |
//! | block-supports/layout.php | [`layout`] |
//! | block-supports/position.php | [`position`] |
//! | block-supports/background.php | [`background`] |
//! | block-supports/elements.php | [`elements`] |
//! | block-supports/settings.php | [`settings`] |
//! | block-supports/duotone.php + class-wp-duotone.php | [`duotone`] |
//! | block-supports/block-style-variations.php | [`block_style_variations`] |
//! | block-supports/block-visibility.php | [`block_visibility`] |
//! | block-supports/custom-css.php | [`custom_css`] |
//! | block-supports/states.php | [`states`] |
//! | deprecated.php (block-supports wrappers: `wp_skip_*_serialization`, `wp_get_duotone_filter_*` ...) | [`deprecated`] |
//! | comment.php `wp_strip_inline_note_markers` (a `render_block` filter ordered between them) | [`notes`] |
//! | block-supports/utils.php (`wp_should_skip_block_supports_serialization`) | re-exported from rf-blocks |
//!
//! `align`, `anchor`, `aria-label`, `custom-classname`, `generated-classname`,
//! `auto-register` and every `register_attribute` callback are ported in rf-blocks
//! (`rf_blocks::core_supports`); this crate attaches the remaining `apply` callbacks with
//! [`rf_blocks::supports::set_block_support_apply`].
//!
//! ## Generated CSS
//! Every support stores its rules in rf-themejson's style engine (`block-supports` context,
//! [`rf_themejson::style_engine::StyleEngineStores`]). rf-assets reads those stores directly,
//! so `wp_enqueue_stored_styles()` prints them as the `core-block-supports` inline style.
//!
//! ## Parsed-block extras
//! rf-blocks keeps the keys a `render_block_data` callback adds (`parentLayout`) in
//! `Block::parsed_block_extra` and passes them to the `render_block` filters, so the filters
//! here see the same `$block` as in PHP. [`util::ParsedBlockStack`] is no longer used.

//! ## Integrator wiring
//! * Call [`register`] before `rf_blocks::init` (it attaches support `apply`s).
//! * Pluggable slot [`util::UniqueIdSlot`]: PHP's `wp_unique_id()` has ONE per-request counter
//!   shared by every caller. Point `b.registry::<rf_supports::util::UniqueIdSlot>().wp_unique_id`
//!   at the shared counter (once one exists outside this crate) so `wp-container-N`,
//!   `is-style-x--N` and `wp-duotone-…-N` interleave with other crates' ids like in PHP.
//!   Fallback: this crate's own per-request counter ([`util::UniqueIdCounters`]).
//! * `wp_strip_inline_note_markers` (comment.php) is registered here, at its default-filters.php
//!   position on `render_block`; nobody else needs to register it.

pub mod background;
pub mod block_style_variations;
pub mod block_visibility;
pub mod border;
pub mod colors;
pub mod custom_css;
pub mod deprecated;
pub mod dimensions;
pub mod duotone;
pub mod elements;
pub mod layout;
pub mod notes;
pub mod position;
pub mod settings;
pub mod shadow;
pub mod spacing;
pub mod states;
pub mod typography;
pub mod util;

pub use rf_blocks::wp_should_skip_block_supports_serialization;

use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

type RenderFn = fn(&Ctx, &str, &Value) -> String;

/// Shared `null` for absent filter arguments (borrowed instead of allocating a copy).
static NULL: Value = Value::Null;

/// Adds a `render_block`-style filter (`$block_content`, `$block`) that sees the effective
/// parsed block (see [`util::effective_block`]).
fn add_render_filter(b: &mut AppBuilder, tag: &str, id: &str, f: RenderFn) {
    b.hooks.add_filter(tag, id, 10, move |ctx, v, args| {
        let block = util::effective_block(ctx, args.first().unwrap_or(&NULL));
        match &v {
            Value::String(content) => Value::String(f(ctx, content, &block)),
            _ => Value::String(f(ctx, &to_php_string(&v), &block)),
        }
    });
}

/// Registers the block supports (call before `rf_blocks::init`, which runs
/// `WP_Block_Supports::init()` and applies `block_type_metadata_settings`).
///
/// * `apply` callbacks: `colors`, `typography`, `border`, `spacing`, `dimensions`, `shadow`.
/// * `render_block` (priority 10, PHP order): `wp_render_typography_support`,
///   `wp_strip_inline_note_markers` (comment.php), `_wp_add_block_level_presets_class`, `wp_render_elements_class_name`,
///   `wp_render_layout_support_flag`, `wp_render_position_support`,
///   `wp_render_dimensions_support`, `WP_Duotone::render_duotone_support`,
///   `wp_render_background_support`, `wp_render_block_style_variation_class_name`,
///   `wp_render_block_visibility_support`, `wp_render_custom_css_class_name`,
///   `wp_render_block_states_support`.
/// * `render_block_data` (10): `wp_render_elements_support_styles`,
///   `wp_add_parent_layout_to_parsed_block`, `wp_render_block_style_variation_support_styles`,
///   `wp_render_custom_css_support_styles`.
/// * `pre_render_block` (10): `_wp_add_block_level_preset_styles`.
/// * `render_block_core/group`: `wp_restore_group_inner_container`;
///   `render_block_core/image`: `wp_restore_image_outer_container`,
///   `WP_Duotone::restore_image_outer_container`.
/// * `wp_enqueue_scripts`: `wp_enqueue_block_style_variation_styles` (1),
///   `wp_enqueue_block_custom_css` (1), `WP_Duotone::output_block_styles` (9),
///   `WP_Duotone::output_global_styles` (11); `wp_footer`: `WP_Duotone::output_footer_assets`.
/// * `block_editor_settings_all`: `WP_Duotone::add_editor_settings`;
///   `block_type_metadata_settings`: `WP_Duotone::migrate_experimental_duotone_support_flag`.
/// * `init` (20) / `set_current_user`: `wp_custom_css_kses_init`;
///   `force_filtered_html_on_import` (999): `wp_custom_css_force_filtered_html_on_import_filter`.
/// * Internal: `rf_supports_capture_parsed_block` (`render_block_data`, `i32::MAX`) and
///   `rf_supports_release_parsed_block` (`render_block`, `i32::MAX`).
pub fn register(b: &mut AppBuilder) {
    use rf_blocks::supports::set_block_support_apply;

    // WP_Block_Supports::register( ..., array( 'apply' => ... ) ).
    set_block_support_apply(b, "colors", Arc::new(colors::wp_apply_colors_support));
    set_block_support_apply(
        b,
        "typography",
        Arc::new(typography::wp_apply_typography_support),
    );
    set_block_support_apply(b, "border", Arc::new(border::wp_apply_border_support));
    set_block_support_apply(b, "spacing", Arc::new(spacing::wp_apply_spacing_support));
    set_block_support_apply(
        b,
        "dimensions",
        Arc::new(dimensions::wp_apply_dimensions_support),
    );
    set_block_support_apply(b, "shadow", Arc::new(shadow::wp_apply_shadow_support));

    // render_block (default-filters.php: typography; then the block-supports/* include order).
    add_render_filter(
        b,
        "render_block",
        "wp_render_typography_support",
        typography::wp_render_typography_support,
    );
    // default-filters.php: add_filter( 'render_block', 'wp_strip_inline_note_markers' ).
    b.hooks.add_filter(
        "render_block",
        "wp_strip_inline_note_markers",
        10,
        |_ctx, v, _| Value::String(notes::wp_strip_inline_note_markers(&to_php_string(&v))),
    );
    add_render_filter(
        b,
        "render_block",
        "_wp_add_block_level_presets_class",
        settings::_wp_add_block_level_presets_class,
    );
    b.hooks.add_filter(
        "pre_render_block",
        "_wp_add_block_level_preset_styles",
        10,
        |ctx, _v, args| {
            settings::_wp_add_block_level_preset_styles(ctx, args.first().unwrap_or(&NULL))
        },
    );
    add_render_filter(
        b,
        "render_block",
        "wp_render_elements_class_name",
        |_ctx, c, blk| elements::wp_render_elements_class_name(c, blk),
    );
    b.hooks.add_filter(
        "render_block_data",
        "wp_render_elements_support_styles",
        10,
        |ctx, v, _| elements::wp_render_elements_support_styles(ctx, v),
    );
    b.hooks.add_filter(
        "render_block_data",
        "wp_add_parent_layout_to_parsed_block",
        10,
        |_ctx, v, args| {
            layout::wp_add_parent_layout_to_parsed_block(v, args.get(1).unwrap_or(&NULL))
        },
    );
    add_render_filter(
        b,
        "render_block",
        "wp_render_layout_support_flag",
        layout::wp_render_layout_support_flag,
    );
    add_render_filter(
        b,
        "render_block_core/group",
        "wp_restore_group_inner_container",
        layout::wp_restore_group_inner_container,
    );
    add_render_filter(
        b,
        "render_block_core/image",
        "wp_restore_image_outer_container",
        layout::wp_restore_image_outer_container,
    );
    add_render_filter(
        b,
        "render_block",
        "wp_render_position_support",
        position::wp_render_position_support,
    );
    add_render_filter(
        b,
        "render_block",
        "wp_render_dimensions_support",
        dimensions::wp_render_dimensions_support,
    );

    // duotone.php
    add_render_filter(
        b,
        "render_block",
        "WP_Duotone::render_duotone_support",
        duotone::render_duotone_support,
    );
    b.hooks.add_filter(
        "render_block_core/image",
        "WP_Duotone::restore_image_outer_container",
        10,
        |ctx, v, _| {
            Value::String(duotone::restore_image_outer_container(
                ctx,
                &to_php_string(&v),
            ))
        },
    );
    b.hooks.add_action(
        "wp_enqueue_scripts",
        "WP_Duotone::output_block_styles",
        9,
        |ctx, _| duotone::output_block_styles(ctx),
    );
    b.hooks.add_action(
        "wp_enqueue_scripts",
        "WP_Duotone::output_global_styles",
        11,
        |ctx, _| duotone::output_global_styles(ctx),
    );
    b.hooks.add_action(
        "wp_footer",
        "WP_Duotone::output_footer_assets",
        10,
        |ctx, _| duotone::output_footer_assets(ctx),
    );
    b.hooks.add_filter(
        "block_editor_settings_all",
        "WP_Duotone::add_editor_settings",
        10,
        |ctx, v, _| duotone::add_editor_settings(ctx, v),
    );
    b.hooks.add_filter(
        "block_type_metadata_settings",
        "WP_Duotone::migrate_experimental_duotone_support_flag",
        10,
        |_ctx, v, args| {
            let metadata = args.first().cloned().unwrap_or(Value::Null);
            duotone::migrate_experimental_duotone_support_flag(v, &metadata)
        },
    );

    add_render_filter(
        b,
        "render_block",
        "wp_render_background_support",
        background::wp_render_background_support,
    );

    // block-style-variations.php
    b.hooks.add_filter(
        "render_block_data",
        "wp_render_block_style_variation_support_styles",
        10,
        |ctx, v, _| block_style_variations::wp_render_block_style_variation_support_styles(ctx, v),
    );
    add_render_filter(
        b,
        "render_block",
        "wp_render_block_style_variation_class_name",
        |_ctx, c, blk| block_style_variations::wp_render_block_style_variation_class_name(c, blk),
    );
    b.hooks.add_action(
        "wp_enqueue_scripts",
        "wp_enqueue_block_style_variation_styles",
        1,
        |ctx, _| block_style_variations::wp_enqueue_block_style_variation_styles(ctx),
    );

    add_render_filter(
        b,
        "render_block",
        "wp_render_block_visibility_support",
        block_visibility::wp_render_block_visibility_support,
    );

    // custom-css.php
    add_render_filter(
        b,
        "render_block",
        "wp_render_custom_css_class_name",
        |_ctx, c, blk| custom_css::wp_render_custom_css_class_name(c, blk),
    );
    b.hooks.add_filter(
        "render_block_data",
        "wp_render_custom_css_support_styles",
        10,
        |ctx, v, _| custom_css::wp_render_custom_css_support_styles(ctx, v),
    );
    b.hooks.add_action(
        "wp_enqueue_scripts",
        "wp_enqueue_block_custom_css",
        1,
        |ctx, _| custom_css::wp_enqueue_block_custom_css(ctx),
    );
    b.hooks
        .add_action("init", "wp_custom_css_kses_init", 20, |ctx, _| {
            custom_css::wp_custom_css_kses_init(ctx)
        });
    b.hooks.add_action(
        "set_current_user",
        "wp_custom_css_kses_init",
        10,
        |ctx, _| custom_css::wp_custom_css_kses_init(ctx),
    );
    b.hooks.add_filter(
        "force_filtered_html_on_import",
        "wp_custom_css_force_filtered_html_on_import_filter",
        999,
        |ctx, v, _| custom_css::wp_custom_css_force_filtered_html_on_import_filter(ctx, v),
    );

    add_render_filter(
        b,
        "render_block",
        "wp_render_block_states_support",
        states::wp_render_block_states_support,
    );

    // Parsed-block extras: rf-blocks passes `render_block` filters the filtered parsed block
    // with its extra keys (`Block::parsed_block_extra`), so no bookkeeping is needed here.

    // Block supports CSS lives in rf-themejson's style engine stores, which rf-assets reads
    // directly (no `AssetProviders::style_engine_stores` provider is needed).
}
