//! # rf-blocks — the WordPress Block API
//!
//! Port of the WordPress 7.1 block runtime: parser, serializer, block type / styles /
//! patterns / bindings registries, `WP_Block` rendering, the Block Hooks API and the
//! block supports framework.
//!
//! ## Boot
//! ```ignore
//! rf_blocks::register(&mut b);         // registries, core patterns/categories/bindings, hooks
//! // ... other crates attach render callbacks / supports / hook points ...
//! rf_blocks::attach_render_callback(&mut b, "core/archives", Arc::new(render_archives));
//! rf_blocks::init(&mut b);             // register core block types, then supports attributes
//! ```
//!
//! ## Public API
//! * Parsing — [`parse_blocks`], [`parse_blocks_json`], [`ParsedBlock`], [`BlockParser`],
//!   [`BlockParserFrame`], [`BlockToken`].
//! * Serialization — [`serialize_block`], [`serialize_blocks`],
//!   [`serialize_block_attributes`], [`get_comment_delimited_block_content`],
//!   [`strip_core_block_namespace`], [`traverse_and_serialize_block`],
//!   [`traverse_and_serialize_blocks`], [`BlockVisitors`], [`remove_serialized_parent_block`],
//!   [`extract_serialized_parent_block`], [`has_blocks`], [`has_block`], [`block_version`].
//! * Block types — [`BlockType`], [`BlockTypeArgs`], [`RenderCallback`],
//!   [`BlockTypeRegistry`], [`register_block_type`], [`unregister_block_type`],
//!   [`attach_render_callback`], [`get_block_type`], [`get_all_block_types`],
//!   [`is_block_type_registered`], [`get_dynamic_block_names`], [`block_has_support`],
//!   request-time [`register_block_type_at_request`] / [`unregister_block_type_at_request`],
//!   [`attach_variation_callback`] (core `variation_callback`s for wave 3). Core dynamic blocks
//!   are `is_dynamic()` from registration ([`BlockType::core_dynamic`]).
//! * Metadata — [`register_block_type_from_metadata`], [`register_block_type_or_metadata`],
//!   [`register_core_block_types`], [`wp_register_block_metadata_collection`],
//!   [`wp_register_block_types_from_metadata_collection`], [`MetadataRegistrar`],
//!   [`wp_migrate_old_typography_shape`], [`wp_mark_auto_generate_control_attributes`].
//! * Assets (data for rf-assets) — [`BlockAssetRegistry`] (registered block styles,
//!   scripts, script modules; `is_core` marks core-block assets, [`BlockAssetRegistry::without_core`]),
//!   [`BlockAssetsUsed`] (per-request queues filled by
//!   [`Block::render`]), [`generate_block_asset_handle`],
//!   [`wp_should_load_separate_core_block_assets`].
//! * Styles / patterns / bindings — boot registries [`BlockStylesRegistry`],
//!   [`BlockPatternsRegistry`], [`BlockPatternCategoriesRegistry`], [`BlockBindingsRegistry`]
//!   ([`register_block_style`], [`register_block_pattern`],
//!   [`register_block_pattern_category`], [`register_block_bindings_source`] take the
//!   `AppBuilder`), and their request views, which every crate should read while handling a
//!   request (seeded from the boot registry, changed by request-time registrations, e.g.
//!   themes switched after boot):
//!   * block styles: [`block_styles_registry`]`(ctx) -> Rc<RefCell<RequestBlockStyles>>`,
//!     [`register_block_style_at_request`], [`unregister_block_style_at_request`] — the
//!     single `WP_Block_Styles_Registry` (rf-themejson's `blocks::block_styles_registry` is
//!     this same registry);
//!   * patterns: [`register_block_pattern_at_request`], [`unregister_block_pattern_at_request`],
//!     [`is_block_pattern_registered`], [`get_registered_block_pattern`] (loads `filePath`
//!     once per request and drops it afterwards, like WordPress),
//!     [`get_all_registered_block_patterns`]`(ctx, outside_init_only)`, used by
//!     [`resolve_pattern_blocks`];
//!   * pattern categories: [`register_block_pattern_category_at_request`],
//!     [`unregister_block_pattern_category_at_request`], [`get_registered_block_pattern_category`],
//!     [`get_all_registered_block_pattern_categories`], [`is_block_pattern_category_registered`];
//!   * bindings: [`register_block_bindings_source_at_request`],
//!     [`unregister_block_bindings_source_at_request`]; [`get_block_bindings_source`] and
//!     [`get_all_registered_block_bindings_sources`] read the request view; also
//!     [`get_block_bindings_supported_attributes`].
//! * Rendering — [`Block`] (`parsed_block_extra` keeps keys a `render_block_data` filter
//!   added, e.g. `parentLayout`; [`Block::parsed_block_value`] is what `render_block`
//!   filters receive), [`rendering_block`] / [`rendering_block_type`] (the `$instance`
//!   whose `render_block` filters run, with its `Arc<BlockType>`), [`block_to_render_value`],
//!   [`BlockList`], [`render_block`], [`do_blocks`],
//!   [`excerpt_remove_blocks`], [`excerpt_remove_footnotes`],
//!   [`register_the_content_wpautop`], [`wpautop_suppressed_take`].
//! * Block hooks — [`get_hooked_blocks`], [`insert_hooked_blocks`],
//!   [`set_ignored_hooked_blocks_metadata`],
//!   [`insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata`],
//!   [`make_before_block_visitor`], [`make_after_block_visitor`],
//!   [`apply_block_hooks_to_content`], [`apply_block_hooks_to_content_from_post_object`],
//!   [`update_ignored_hooked_blocks_postmeta`], [`HookedBlocksCallback`].
//! * Supports — [`BlockSupportsRegistry`], [`register_block_support`],
//!   [`set_block_support_apply`], [`get_block_wrapper_attributes`],
//!   [`apply_block_supports`], [`BlockSupportsState`]; the core supports in WordPress'
//!   order ([`core_supports`]: `align`, `custom-classname`, `generated-classname`,
//!   `aria-label`, `anchor` complete; `register_attribute` of all others),
//!   [`wp_get_block_default_classname`], [`wp_should_skip_block_supports_serialization`].
//! * Integration — [`BlockHookPoints`] (kses, safecss, esc_url, wpautop, HTML API,
//!   theme, global post get/set, post meta, pattern files) with documented fallbacks;
//!   [`hookpoints::esc_url`] (minimal fallback port), [`hookpoints::preserving_global_post`],
//!   [`render::install_wpautop_interplay`] (run by [`init`]).
//! * PHP compatibility helpers — [`php_json`] (PHP `json_encode` and array semantics),
//!   [`schema`] (`rest_validate_value_from_schema`).

pub mod assets;
pub mod bindings;
pub mod block;
pub mod block_hooks;
pub mod block_type;
pub mod core_supports;
pub mod hookpoints;
mod html;
pub mod metadata;
mod overlay;
pub mod parser;
pub mod patterns;
pub mod php_json;
pub mod registry;
pub mod render;
pub mod schema;
pub mod serialize;
pub mod styles;
pub mod supports;

pub use assets::{
    generate_block_asset_handle, wp_should_load_block_assets_on_demand, wp_should_load_separate_core_block_assets, BlockAssetRegistry, BlockAssetsUsed, BlockScriptAsset,
    BlockScriptModuleAsset, BlockStyleAsset,
};
pub use bindings::{
    get_all_registered_block_bindings_sources, get_block_bindings_source, get_block_bindings_supported_attributes, register_block_bindings_source,
    register_block_bindings_source_at_request, set_block_bindings_source_callback, unregister_block_bindings_source, unregister_block_bindings_source_at_request,
    BindingsValueCallback, BlockBindingsRegistry, BlockBindingsSource, BlockBindingsSourceArgs,
};
pub use block::{rendering_block, rendering_block_type, Block, BlockList, RenderingBlock, MAX_RENDER_DEPTH};
pub use block_hooks::{
    apply_block_hooks_to_content, apply_block_hooks_to_content_from_post_object, get_hooked_blocks, insert_hooked_blocks, insert_hooked_blocks_and_set_ignored_hooked_blocks_metadata,
    make_after_block_visitor, make_before_block_visitor, set_ignored_hooked_blocks_metadata, update_ignored_hooked_blocks_postmeta, HookedBlocks, HookedBlocksCallback,
};
pub use block_type::{block_has_support, BlockType, BlockTypeArgs, RenderCallback, VariationCallback};
pub use hookpoints::{BlockAssetKind, BlockAssetQueue, BlockHookPoints};
pub use metadata::{
    register_block_type_from_metadata, register_block_type_or_metadata, register_core_block_types, wp_mark_auto_generate_control_attributes, wp_migrate_old_typography_shape,
    wp_register_block_metadata_collection, wp_register_block_types_from_metadata_collection, MetadataRegistrar,
};
pub use parser::{parse_blocks, parse_blocks_json, BlockParser, BlockParserFrame, BlockToken, ParsedBlock, MAX_BLOCK_DEPTH};
pub use patterns::{
    get_all_registered_block_pattern_categories, get_all_registered_block_patterns, get_registered_block_pattern, get_registered_block_pattern_category,
    is_block_pattern_category_registered, is_block_pattern_registered, register_block_pattern, register_block_pattern_at_request, register_block_pattern_category,
    register_block_pattern_category_at_request, resolve_pattern_blocks, unregister_block_pattern, unregister_block_pattern_at_request, unregister_block_pattern_category,
    unregister_block_pattern_category_at_request, BlockPatternCategoriesRegistry, BlockPatternsRegistry,
};
pub use registry::{
    attach_render_callback, attach_variation_callback, get_all_block_types, get_block_type, get_dynamic_block_names, is_block_type_registered, register_block_type, register_block_type_at_request,
    unregister_block_type, unregister_block_type_at_request, BlockTypeRegistry,
};
pub use render::{do_blocks, excerpt_remove_blocks, excerpt_remove_footnotes, register_the_content_wpautop, render_block, wpautop_suppressed_take};
pub use serialize::{
    block_version, extract_serialized_parent_block, get_comment_delimited_block_content, has_block, has_blocks, remove_serialized_parent_block, serialize_block,
    serialize_block_attributes, serialize_blocks, strip_core_block_namespace, traverse_and_serialize_block, traverse_and_serialize_blocks, BlockVisitors,
};
pub use styles::{
    block_styles_registry, register_block_style, register_block_style_at_request, unregister_block_style, unregister_block_style_at_request, BlockStylesRegistry,
    RequestBlockStyles,
};
pub use supports::{
    apply_block_supports, block_to_render_value, get_block_wrapper_attributes, register_block_support, set_block_support_apply, BlockSupportConfig, BlockSupportsRegistry,
    BlockSupportsState,
};
pub use core_supports::{wp_get_block_default_classname, wp_should_skip_block_supports_serialization};

use rf_core::{AppBuilder, Value};

/// Installs this crate's registries and hooks at boot (the block parts of
/// `default-filters.php` and the `init` registrations of core patterns, pattern
/// categories and block bindings sources). Call [`init`] once every crate/plugin has
/// attached render callbacks and supports.
pub fn register(b: &mut AppBuilder) {
    b.registry::<BlockTypeRegistry>();
    b.registry::<BlockAssetRegistry>();
    b.registry::<BlockStylesRegistry>();
    core_supports::register_core_block_supports(b.registry::<BlockSupportsRegistry>());
    b.registry::<BlockHookPoints>();
    patterns::register_core_block_patterns_and_categories(b, true);
    bindings::register_core_block_bindings_sources(b.registry::<BlockBindingsRegistry>());

    // add_filter( 'block_type_metadata', 'wp_migrate_old_typography_shape' );
    b.hooks.add_filter("block_type_metadata", "wp_migrate_old_typography_shape", 10, |_ctx, v, _args| wp_migrate_old_typography_shape(v));
    // add_filter( 'register_block_type_args', 'wp_mark_auto_generate_control_attributes', 5 );
    b.hooks.add_filter("register_block_type_args", "wp_mark_auto_generate_control_attributes", 5, |_ctx, v, _args| wp_mark_auto_generate_control_attributes(v));
    // add_filter( 'the_content', 'apply_block_hooks_to_content_from_post_object', 8 );
    b.hooks.add_filter("the_content", "apply_block_hooks_to_content_from_post_object", 8, |ctx, v, _args| {
        Value::String(apply_block_hooks_to_content_from_post_object(ctx, &rf_core::php::to_php_string(&v), None, HookedBlocksCallback::Insert, None))
    });
    // add_filter( 'the_content', 'do_blocks', 9 );
    b.hooks.add_filter("the_content", "do_blocks", 9, |ctx, v, _args| Value::String(do_blocks(ctx, &rf_core::php::to_php_string(&v))));
    // add_filter( 'widget_block_content', 'do_blocks', 9 );
    b.hooks.add_filter("widget_block_content", "do_blocks", 9, |ctx, v, _args| Value::String(do_blocks(ctx, &rf_core::php::to_php_string(&v))));
}

/// The `init` part: registers all core block types from `blocks-json.php` (with their
/// style handles), lets block supports register their attributes
/// (`WP_Block_Supports::init`, priority 22) and wires the `do_blocks()`/`wpautop`
/// interplay ([`render::install_wpautop_interplay`]).
pub fn init(b: &mut AppBuilder) {
    register_core_block_types(b);
    block_supports_init(b);
    render::install_wpautop_interplay(b);
}

pub use supports::block_supports_init;
