//! rf-html — the WordPress HTML API (`wp-includes/html-api`) and the server side of the
//! Interactivity API (`wp-includes/interactivity-api`), ported from WordPress 7.1.5.
//!
//! Output is byte-for-byte compatible with PHP (including PHP's quirks on misuse, e.g. seeking
//! an unknown bookmark or overlapping attribute removals); the crate is verified by differential
//! tests that replay operation scripts recorded from the reference WordPress (`tests/fixtures`):
//! hand-written cases plus seeded randomized ones (`tests/gen/make_fuzz_fixtures.py`).
//!
//! # Public API
//!
//! ## HTML API
//! - [`TagProcessor`] — `WP_HTML_Tag_Processor` (complete): `new`, `next_tag(impl IntoTagQuery)`,
//!   `next_token`, `get_tag`, `get_token_type`, `get_token_name`, `is_tag_closer`,
//!   `has_self_closing_flag`, `get_attribute` / `get_attribute_str`,
//!   `get_attribute_names_with_prefix`, `set_attribute(name, impl Into<SetAttributeValue>)`,
//!   `set_attribute_ctx(ctx, name, value)` (filter-aware `esc_url()` for URI attributes),
//!   `remove_attribute`, `add_class`, `remove_class`, `has_class`, `class_list`,
//!   `get_modifiable_text`, `set_modifiable_text`, `get_comment_type`, `get_full_comment_text`,
//!   `get_doctype_info`, `get_namespace`, `change_parsing_namespace`, `get_qualified_tag_name`,
//!   `get_qualified_attribute_name`, `subdivide_text_appropriately`, `set_bookmark`, `seek`,
//!   `release_bookmark`, `has_bookmark`, `get_bookmark`, `add_lexical_update`,
//!   `paused_at_incomplete_token`, `get_updated_html` (also `Display`).
//! - [`HtmlProcessor`] — `WP_HTML_Processor`: `create_fragment(html)`,
//!   `create_fragment_with_context(html, "<body>", "UTF-8")`, `create_full_parser(html, "UTF-8")`,
//!   `normalize(html) -> Option<String>`, `next_tag` (breadcrumb queries), `next_token`, `step`,
//!   `get_breadcrumbs`, `get_current_depth`, `matches_breadcrumbs`, `expects_closer`,
//!   `serialize`, `serialize_token`, `get_last_error`, `get_unsupported_exception`, plus the
//!   virtual-node-aware overrides of the Tag Processor methods and `_`-prefixed bookmarks.
//!   Supporting types live in [`html_processor`]: `HtmlToken`, `StackEvent`, `OpenElements`,
//!   `ActiveFormattingElements`, `ProcessorState`, `InsertionMode`, `UnsupportedException`.
//! - [`types`] — `Span` (`WP_HTML_Span`), `TextReplacement` (`WP_HTML_Text_Replacement`),
//!   `AttributeToken` (`WP_HTML_Attribute_Token`), `TagQuery`, `IntoTagQuery`, `AttributeValue`,
//!   `SetAttributeValue`, `ParserState`, `CommentType`, `CompatMode`, `TextNodeClassification`,
//!   `Namespace`.
//! - [`decoder`] — `WP_HTML_Decoder`: `decode_text_node`, `decode_attribute`, `decode`,
//!   `read_character_reference`, `attribute_starts_with`, `code_point_to_utf8_bytes`, with the
//!   full named character reference table in [`named_refs`].
//! - [`doctype`] — `WP_HTML_Doctype_Info` ([`DoctypeInfo::from_doctype_token`]).
//! - [`elements`] — `is_void`, `is_special`, `is_special_token`, `get_encoding`.
//!
//! ## Interactivity API ([`interactivity`])
//! - Stores (per request, in `ctx.st::<InteractivityApi>()`): `wp_interactivity_state`,
//!   `wp_interactivity_state_derived` (derived state as Rust closures), `wp_interactivity_config`,
//!   `wp_interactivity_get_context`, `wp_interactivity_get_element`,
//!   `wp_interactivity_data_wp_context`.
//! - Rendering: `wp_interactivity_process_directives(ctx, html)` handling
//!   `data-wp-interactive`, `-context`, `-bind`, `-class`, `-style`, `-text`, `-each`
//!   (+ `-each-child`) and `-router-region`, with `evaluate()` (negation, `state.` / `context.`
//!   paths, derived closures).
//! - Client data: `print_client_interactivity_data(ctx)` (the
//!   `<script type="application/json" id="wp-script-module-data-@wordpress/interactivity">` tag),
//!   `filter_script_module_interactivity_data`, `filter_script_module_interactivity_router_data`,
//!   `script_module_data_tag`, `add_client_navigation_support_to_script_module`,
//!   `add_load_on_client_navigation_attribute_to_script_modules`, `get_router_animation_styles`,
//!   `print_router_markup`, `add_hooks`.
//! - `data-wp-router-region` registers/enqueues the `wp-interactivity-router-animations` inline
//!   style through rf-assets' bridge actions (`rf_register_style`, `rf_add_inline_style`,
//!   `rf_enqueue_style`) and fires `rf_interactivity_router_region_processed`: the page renderer
//!   (which owns output buffering) prints [`interactivity::print_router_markup`] in `wp_footer`.
//! - [`interactivity::DirectivesProcessor`] — `WP_Interactivity_API_Directives_Processor`.
//!
//! ## Helpers
//! - [`json`] — PHP-exact `json_encode` (`php_json_encode`, `wp_json_encode`, `JsonFlags`),
//!   `php_json_decode`, float/string conversion (`php_float_format`, `php_to_string`).
//! - [`esc`] — context-free ports of `esc_html`, `esc_attr`, `esc_url`,
//!   `wp_kses_normalize_entities`, `wp_kses_bad_protocol`, … used by the Interactivity API
//!   (overridable process-wide via `set_url_escaper` / `set_uri_attributes_provider`, or per
//!   app with `Ctx`-aware callbacks via `set_url_escaper_ctx` / `set_uri_attributes_provider_ctx`,
//!   used by `esc_url_ctx`, `wp_kses_uri_attributes_ctx` and the processors'
//!   `set_attribute_ctx(ctx, name, value)`); `esc_html_ctx` / `esc_attr_ctx` apply the
//!   `esc_html` / `attribute_escape` filters.
//!
//! [`register`] installs the Interactivity API filters.

pub mod decoder;
pub mod doctype;
pub mod elements;
pub mod esc;
pub mod html_processor;
pub mod interactivity;
pub mod json;
pub mod named_refs;
pub mod tag_processor;
pub mod types;

pub use decoder::{CaseSensitivity, DecodeContext};
pub use doctype::DoctypeInfo;
pub use html_processor::HtmlProcessor;
pub use interactivity::{DirectivesProcessor, InteractivityApi};
pub use tag_processor::TagProcessor;
pub use types::*;

use rf_core::AppBuilder;

/// Install this crate's hooks at boot (`WP_Interactivity_API::add_hooks()`): the filters
/// `script_module_data_@wordpress/interactivity`,
/// `script_module_data_@wordpress/interactivity-router` and `wp_script_attributes`.
pub fn register(b: &mut AppBuilder) {
    interactivity::add_hooks(&mut b.hooks);
}
