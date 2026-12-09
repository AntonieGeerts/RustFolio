//! # rf-media — media, uploads, images and embeds (wave 2)
//!
//! A port of the media layer of WordPress 7.1.5. It aims for byte-identical output.
//!
//! | WordPress source | module |
//! |---|---|
//! | wp-includes/media.php (sizes, `image_downsize` helpers) | [`sizes`] |
//! | wp-includes/media.php (`<img>` markup, srcset/sizes, content tags, loading optimization) | [`img`] |
//! | wp-includes/media.php (caption / gallery / playlist / audio / video shortcodes, attachment links, galleries in content, personal data exporter) | [`shortcodes`] |
//! | wp-includes/media.php (`wp_prepare_attachment_for_js`, `wp_enqueue_media`, `wp_plupload_default_settings`) + wp-admin `get_compat_media_markup` / `get_media_states` | [`js`] |
//! | wp-includes/media-template.php | [`templates`] (slot, see TODO) |
//! | class-wp-image-editor.php + class-wp-image-editor-gd.php (`image` crate), `wp_get_image_editor`, output-format filters | [`editor`] |
//! | `getimagesize()` / `wp_getimagesize()` / `wp_get_image_mime()` / WebP info | [`imagesize`] |
//! | libmagic `finfo_file()` emulation (real MIME sniffing) | [`finfo`] |
//! | `exif_read_data()` / `iptcparse()` / `wp_read_image_metadata()` | [`exif`] |
//! | wp-admin/includes/image.php (+ `wp_read_audio_metadata` / `wp_read_video_metadata`) | [`admin_image`] |
//! | wp-includes/ID3 (getID3: MPEG audio, ID3v1/v2, RIFF/WAVE, FLAC, Ogg Vorbis/Opus, QuickTime/MP4) | `getid3` (crate-private) |
//! | wp-admin/includes/image-edit.php (`wp_save_image`, `wp_restore_image`, `image_edit_apply_changes`, `stream_preview_image`) | [`image_edit`] |
//! | wp-admin/includes/file.php uploads (`wp_handle_upload`, `wp_check_filetype_and_ext`, `wp_unique_filename`, `wp_upload_bits`, `wp_max_upload_size`) + `media_handle_upload` / `media_handle_sideload` | [`upload`] |
//! | MIME helpers (`wp_get_mime_types`, `wp_get_ext_types`, `wp_get_default_extension_for_mime_type` ...) | [`mime`] |
//! | class-wp-embed.php + embed.php | [`embed`] |
//! | embed.php template helpers + theme-compat/embed*.php (the embed iframe page) | [`embed_template`] |
//! | class-wp-oembed.php (fetching through rf-core's `wp_safe_remote_get()`) | [`oembed`] |
//! | wp-admin/async-upload.php + `wp_ajax_upload_attachment()` | [`async_upload`] |
//! | Slots for facts owned by same-wave crates and per-request media state | [`bridges`] |
//! | Small PHP helpers | [`php`] |
//!
//! ## Main public API (each item's doc names the PHP function it ports)
//!
//! * Images: `img::wp_get_attachment_image(ctx, id, &ImageSize, icon, &attr)`,
//!   `img::get_image_tag`, `img::wp_calculate_image_srcset`, `img::wp_calculate_image_sizes`,
//!   `img::wp_get_attachment_image_srcset/_sizes`, `img::wp_filter_content_tags(ctx, html, context)`,
//!   `img::wp_get_loading_optimization_attributes`, `img::wp_img_tag_add_*`.
//! * Shortcodes: `shortcodes::img_caption_shortcode`, `gallery_shortcode`, `wp_playlist_shortcode`,
//!   `wp_audio_shortcode`, `wp_video_shortcode`, `get_post_galleries`, `get_attached_media`,
//!   `wp_get_attachment_link`, `prepend_attachment`.
//! * Editor: `editor::wp_get_image_editor(ctx, path, &args) -> Result<ImageEditor, WpError>` with
//!   `resize`, `multi_resize`, `make_subsize`, `crop`, `rotate`, `flip`, `maybe_exif_rotate`, `save`,
//!   `stream`, `set_quality`, `get_output_format`. `editor::wp_image_editor_supports`.
//! * Uploads: `upload::wp_handle_upload` / `wp_handle_sideload` / `_wp_handle_upload`,
//!   `upload::wp_check_filetype_and_ext`, `upload::wp_unique_filename`, `upload::wp_upload_bits`,
//!   `upload::wp_max_upload_size`, `upload::media_handle_upload(ctx, &mut FileUpload, post_id, &post_data, &overrides)`,
//!   `upload::media_handle_sideload`.
//! * Metadata: `admin_image::wp_generate_attachment_metadata`, `wp_create_image_subsizes`,
//!   `wp_update_image_subsizes`, `wp_maybe_generate_attachment_metadata`, `wp_crop_image`,
//!   `exif::wp_read_image_metadata`.
//! * JS: `js::wp_prepare_attachment_for_js(ctx, id) -> RfResult<Option<Value>>`,
//!   `js::wp_enqueue_media(ctx, post)`, `js::wp_plupload_default_settings(ctx)`.
//! * Audio/video: `admin_image::wp_read_audio_metadata(ctx, file)`, `admin_image::wp_read_video_metadata(ctx, file)`.
//! * Embed iframe: `embed_template::embed_template(ctx, posts)`, `header_embed`, `embed_content`, `embed_404`,
//!   `footer_embed`, `print_embed_*`, `the_embed_site_title`, `the_excerpt_embed`.
//! * Embeds: `embed::run_shortcode`, `embed::autoembed`, `embed::shortcode`, `embed::wp_oembed_get`,
//!   `embed::wp_embed_register_handler` (request) / `embed::register_embed_handler` (boot),
//!   `embed::get_post_embed_url`, `embed::get_post_embed_html`, `embed::get_oembed_response_data(_rich)`,
//!   `embed::get_oembed_endpoint_url`, `embed::wp_oembed_add_discovery_links`, `embed::_oembed_create_xml`,
//!   `oembed::wp_oembed_add_provider(_early)`, `oembed::get_html`, `oembed::get_provider`, `oembed::discover`.
//!
//! ## Integrator wiring
//!
//! Call [`register`] once at boot. It installs:
//!
//! * Registries: [`editor::ImageEditorRegistry`] (the GD-compatible editor),
//!   [`upload::UploadLimits`] (`upload_max_filesize` / `post_max_size`, 2M / 8M),
//!   [`bridges::MediaBridges`], [`admin_image::MediaMetadataReader`] (getID3 slot),
//!   [`embed::EmbedHandlerRegistry`], [`oembed::EarlyOEmbedProviders`],
//!   [`async_upload::AsyncUploadBridges`].
//! * Shortcodes: `caption`, `wp_caption`, `gallery`, `playlist`, `audio`, `video`, `embed`.
//! * Filters and actions, as in default-filters.php:
//!   * `the_content`: `run_shortcode` @8, `autoembed` @8, then `wp_filter_content_tags` @12. The same `wp_filter_content_tags` @12 is on `the_excerpt`, `widget_text_content` and `widget_block_content` (the widget filters also get `run_shortcode` / `autoembed` @8).
//!   * `wp_head`:
//!     * `wp_enqueue_img_auto_sizes_contain_css_fix` @0
//!     * `wp_print_auto_sizes_contain_css_fix` @1
//!     * `wp_oembed_add_discovery_links` @4 and @10
//!     * `wp_oembed_add_host_js`
//!   * Post thumbnails: the `begin_fetch_post_thumbnail_html` / `end_fetch_post_thumbnail_html` class and context filters.
//!   * Scripts and settings:
//!     * `wp_playlist_scripts`
//!     * `customize_controls_enqueue_scripts` → `wp_plupload_default_settings`
//!     * `admin_init` → `wp_set_client_side_media_processing_flag`
//!     * `load-{post,post-new,site-editor,widgets}.php` → `wp_set_up_cross_origin_isolation`
//!   * `wp_privacy_personal_data_exporters`.
//!   * oEmbed:
//!     * `oembed_dataparse`: @5 `wp_filter_oembed_iframe_title_attribute`, @10 `wp_filter_oembed_result` and `_strip_newlines`
//!     * `oembed_response_data` → `get_oembed_response_data_rich`
//!     * `pre_oembed_result` → `wp_filter_pre_oembed_result`
//!     * `embed_oembed_html` → `wp_maybe_enqueue_oembed_host_js`
//!   * Embed output and back-compat:
//!     * `excerpt_more` @20
//!     * `the_excerpt_embed` → `wp_embed_excerpt_attachment`
//!     * `the_content_feed` → `_oembed_filter_feed_content`
//!     * `pre_option_embed_autourls`
//!     * `edit_form_advanced` / `edit_page_form` → `maybe_run_ajax_cache`
//!   * Embed template (default-filters.php): `embed_head` → `enqueue_embed_scripts` @1, `wp_enqueue_embed_styles` @9,
//!     `print_embed_styles` @10; `embed_content_meta` → `print_embed_comments_button`, `print_embed_sharing_button`;
//!     `embed_footer` → `print_embed_sharing_dialog`, `print_embed_scripts`.
//! * Route: `wp-admin/async-upload.php` → [`async_upload::async_upload_php`].
//!
//! ### Pluggable slots for same-wave crates (fill at boot, each has a fallback)
//!
//! * `b.registry::<rf_media::bridges::MediaBridges>()`:
//!   * Query state: `current_post_id` (global `$post`), `is_feed`, `is_embed`, `is_singular`, `is_attachment`, `loop_state` (in-the-loop / before-main-loop) — rf-query.
//!   * Theme: `content_width`, `current_theme_supports` — rf-theme / rf-supports.
//!   * Links: `get_edit_post_link`, `get_edit_user_link`, `url_to_postid`, `get_author_posts_url`, `user_trailingslashit` — rf-rewrite / rf-admin.
//!   * Content: `get_the_title`, `get_media_states`, `print_media_templates`.
//!   * Embed template: `is_404` (rf-query), `get_the_excerpt`, `get_permalink` (rf-rewrite),
//!     `get_language_attributes`, `wp_get_document_title`, `body_class`, `post_class` (rf-theme).
//! * `b.registry::<rf_media::async_upload::AsyncUploadBridges>()`:
//!   * `admin_bootstrap` (wp-admin/admin.php)
//!   * `get_media_item` (legacy `fetch=1|2`) — rf-admin
//! * `b.registry::<rf_media::admin_image::MediaMetadataReader>().read` — optional replacement for the
//!   built-in getID3 port (formats it does not port fall back to fileformat / filesize / mime_type).
//! * `b.registry::<rf_media::upload::UploadLimits>()` — the server's upload limits.
//!
//! ### What sibling crates use from here
//!
//! * rf-theme slots: `filter_content_tags` → [`img::wp_filter_content_tags`],
//!   `embed_run_shortcode` → [`embed::run_shortcode`], `embed_autoembed` → [`embed::autoembed`],
//!   `attachment_image` → [`img::wp_get_attachment_image`],
//!   `image_srcset` → [`img::wp_calculate_image_srcset`].
//! * rf-rest: [`js::wp_prepare_attachment_for_js`], [`embed::get_oembed_response_data_for_url`],
//!   [`embed::_oembed_create_xml`] and [`upload::wp_handle_sideload`].
//! * rf-admin: [`js::wp_enqueue_media`], [`image_edit::wp_save_image`], [`image_edit::stream_preview_image`],
//!   [`embed::cache_oembed`] (`wp_ajax_oembed_cache`).

#![allow(clippy::result_large_err, clippy::type_complexity)]

pub mod admin_image;
pub mod async_upload;
pub mod bridges;
pub mod editor;
pub mod embed;
pub mod embed_template;
pub mod exif;
pub mod finfo;
pub(crate) mod getid3;
pub mod image_edit;
pub mod img;
pub mod imagesize;
pub mod js;
pub mod mime;
pub mod oembed;
pub mod php;
pub mod shortcodes;
pub mod sizes;
pub mod templates;
pub mod upload;

pub use bridges::{LoopState, MediaBridges};
pub use editor::{ImageEditor, wp_get_image_editor};

use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Value, json};
use std::sync::Arc;

fn s(v: &Value) -> String {
    to_php_string(v)
}

/// Install the registries, default hooks, shortcodes and routes of this crate.
pub fn register(b: &mut AppBuilder) {
    b.registry::<editor::ImageEditorRegistry>();
    b.registry::<upload::UploadLimits>();
    b.registry::<bridges::MediaBridges>();
    b.registry::<admin_image::MediaMetadataReader>();
    b.registry::<embed::EmbedHandlerRegistry>();
    b.registry::<oembed::EarlyOEmbedProviders>();
    b.registry::<async_upload::AsyncUploadBridges>();

    shortcodes::register(b);
    embed::register(b);
    embed_template::register(b);

    b.registry::<rf_core::routes::Routes>().script("wp-admin/async-upload.php", Arc::new(async_upload::async_upload_php));

    let h = &mut b.hooks;
    for tag in ["the_content", "the_excerpt", "widget_text_content", "widget_block_content"] {
        h.add_filter(tag, "wp_filter_content_tags", 12, |ctx, v, _| json!(img::wp_filter_content_tags(ctx, &s(&v), None)));
    }
    h.add_action("wp_head", "wp_enqueue_img_auto_sizes_contain_css_fix", 0, |ctx, _| img::wp_enqueue_img_auto_sizes_contain_css_fix(ctx));
    h.add_action("wp_head", "wp_print_auto_sizes_contain_css_fix", 1, |ctx, _| img::wp_print_auto_sizes_contain_css_fix(ctx));
    h.add_action("begin_fetch_post_thumbnail_html", "_wp_post_thumbnail_class_filter_add", 10, |ctx, _| img::_wp_post_thumbnail_class_filter_add(ctx));
    h.add_action("end_fetch_post_thumbnail_html", "_wp_post_thumbnail_class_filter_remove", 10, |ctx, _| img::_wp_post_thumbnail_class_filter_remove(ctx));
    h.add_action("begin_fetch_post_thumbnail_html", "_wp_post_thumbnail_context_filter_add", 10, |ctx, _| img::_wp_post_thumbnail_context_filter_add(ctx));
    h.add_action("end_fetch_post_thumbnail_html", "_wp_post_thumbnail_context_filter_remove", 10, |ctx, _| img::_wp_post_thumbnail_context_filter_remove(ctx));
    h.add_action("wp_playlist_scripts", "wp_playlist_scripts", 10, |ctx, _| shortcodes::wp_playlist_scripts(ctx));
    h.add_action("customize_controls_enqueue_scripts", "wp_plupload_default_settings", 10, |ctx, _| js::wp_plupload_default_settings(ctx));
    h.add_action("admin_init", "wp_set_client_side_media_processing_flag", 10, |ctx, _| img::wp_set_client_side_media_processing_flag(ctx));
    for tag in ["load-post.php", "load-post-new.php", "load-site-editor.php", "load-widgets.php"] {
        h.add_action(tag, "wp_set_up_cross_origin_isolation", 10, |ctx, _| img::wp_set_up_cross_origin_isolation(ctx));
    }
    h.add_filter("wp_privacy_personal_data_exporters", "wp_register_media_personal_data_exporter", 10, |ctx, v, _| {
        shortcodes::wp_register_media_personal_data_exporter(ctx, v)
    });
}
