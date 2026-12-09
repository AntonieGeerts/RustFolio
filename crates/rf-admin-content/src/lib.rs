//! rf-admin-content (wave 3): the content admin screens of WordPress 7.1.5, built on
//! rf-admin's infrastructure (admin bootstrap, menu, header/footer, screens, list tables,
//! meta boxes, admin-ajax).
//!
//! ## Screens and actions
//!
//! | WordPress | Rust |
//! |---|---|
//! | `wp-admin/edit.php`, `WP_Posts_List_Table`, quick/bulk edit markup | [`edit_screen::edit_php`], [`posts_list`] |
//! | `wp_ajax_inline_save()` | [`post_edit::wp_ajax_inline_save`] |
//! | `wp-admin/post.php` (edit, editpost, trash, untrash, delete, preview, autosave via `post_preview`, toggle-custom-fields, `post_action_{$action}`) | [`post_screen::post_php`] |
//! | `wp-admin/post-new.php` | [`post_screen::post_new_php`] |
//! | `edit-form-blocks.php` (preload through `rest_preload_api_request`, `get_block_editor_settings`, enqueues, `wp_add_iframed_editor_assets_html`) | [`post_screen::edit_form_blocks`], [`block_editor`] |
//! | `edit-form-advanced.php` (classic editor: notices, header, title/permalink, editor, post-body columns, `_local_storage_notice`, `_admin_notice_post_locked`, `edit_form_image_editor`, `attachment_submitbox_metadata`) | [`edit_form_advanced`] |
//! | `wp-admin/includes/meta-boxes.php` (every core classic meta box: submit, format, tags, categories, excerpt, trackbacks, custom fields + `list_meta`/`meta_form`, discussion, comments, slug, author, revisions, page attributes, featured image, ID3) | [`meta_boxes`] |
//! | `post.php?action=post-quickdraft-save` (dashboard Quick Draft), `action=post` (`write_post`) | [`post_screen::post_php`], [`post_edit::write_post`] |
//! | `wp_write_post()`, `write_post()`, `_fix_attachment_links()`, `_wp_upgrade_revisions_of_post()`, `taxonomy_meta_box_sanitize_cb_*()` | [`post_edit`] |
//! | Heartbeat filters of misc.php / admin-filters.php (`wp_check_locked_posts`, `wp_refresh_post_lock`, `wp_refresh_post_nonces`, `wp_refresh_metabox_loader_nonces`, `heartbeat_autosave` + `wp_autosave`), `WP_Privacy_Policy_Content::notice` | [`admin_hooks`] |
//! | `get_sample_permalink()`, `get_sample_permalink_html()`, `wp_ajax_sample_permalink()` | [`post_screen`] |
//! | `wp-admin/upload.php` (grid + list), `WP_Media_List_Table`, `find_posts_div()` | [`media_screens::upload_php`], [`media_list`] |
//! | `wp-admin/media-new.php`, `media_upload_form()`, the uploader bypass links | [`media_screens`] |
//! | `comment.php?action=editcomment` (through rf-admin's slot) | [`comment_edit::comment_edit_screen`] |
//! | `widgets.php`, `nav-menus.php` (checks + slots) | [`theme_screens`] |
//! | Ajax `menu-quick-search`, `dashboard-widgets`, `parse-embed`, `set-post-thumbnail`, `get-post-thumbnail-html`, `save-attachment`, `add-menu-item` | [`ajax_misc`] |
//!
//! `inline-save-tax` is implemented by rf-admin (`terms_screen::wp_ajax_inline_save_tax`).
//!
//! ## Public API
//!
//! * [`register`]: installs everything below into an [`AppBuilder`].
//! * Screen entry points (`fn(&Ctx) -> RfResult<Response>`): [`edit_screen::edit_php`],
//!   [`post_screen::post_php`], [`post_screen::post_new_php`], [`media_screens::upload_php`],
//!   [`media_screens::media_new_php`], [`theme_screens::widgets_php`],
//!   [`theme_screens::nav_menus_php`], [`comment_edit::comment_edit_screen`].
//! * Block editor helpers: [`block_editor::get_block_editor_settings`],
//!   [`block_editor::block_editor_rest_api_preload`], [`block_editor::get_block_categories`],
//!   [`block_editor::get_allowed_block_types`], [`block_editor::wp_get_iframed_editor_assets`],
//!   [`block_editor::get_block_editor_server_block_settings`], [`block_editor::wp_enqueue_editor`],
//!   [`block_editor::BlockEditorContext`].
//! * Post helpers: [`post_edit::edit_post`], [`post_edit::wp_translate_postdata`],
//!   [`post_edit::bulk_edit_posts`], [`post_screen::get_sample_permalink`],
//!   [`post_screen::get_sample_permalink_html`], [`post_screen::wp_create_post_autosave`],
//!   [`post_screen::post_preview`], [`post_screen::redirect_post`], [`post_edit::wp_write_post`],
//!   [`post_edit::write_post`], [`post_edit::add_meta`], [`post_edit::_fix_attachment_links`],
//!   [`post_edit::wp_upgrade_revisions_of_post`], [`post_screen::register_and_do_post_meta_boxes`],
//!   [`post_screen::use_block_editor_for_post`].
//! * Classic editor: [`edit_form_advanced::edit_form_advanced`], [`meta_boxes::meta_box_callback`]
//!   (core meta box id -> callback) and every `*_meta_box` function in [`meta_boxes`].
//! * Heartbeat / admin hooks: the functions in [`admin_hooks`] (filters of the form
//!   `fn(&Ctx, response, data) -> Value`), [`admin_hooks::wp_autosave`],
//!   [`admin_hooks::privacy_policy_notice`].
//! * Media helpers: [`media_screens::wp_edit_attachments_query_vars`],
//!   [`media_screens::media_upload_form`], [`media_list::WpMediaListTable`],
//!   [`media_list::find_posts_div`], [`ajax_misc::_wp_post_thumbnail_html`],
//!   [`ajax_misc::get_upload_iframe_src`].
//! * Ajax handlers: every `wp_ajax_*` function listed above (`fn(&Ctx) -> RfResult<()>`).
//!
//! ## Wiring
//!
//! **Slots exposed** ([`slots::ContentSlots`], a boot registry filled by the integrator with
//! `b.registry::<rf_admin_content::slots::ContentSlots>()`; every slot has a WordPress-plain
//! fallback):
//!
//! * `widgets_screen`: `widgets.php` after its checks (rf-widgets: `widgets-form-blocks.php` /
//!   `widgets-form.php`). Fallback: the admin chrome with the "Widgets" heading.
//! * `nav_menus_screen`: `nav-menus.php` after its checks (rf-widgets). Fallback: the admin
//!   chrome with the "Menus" heading.
//! * `add_menu_item`: the body of `wp_ajax_add_menu_item()` after the nonce/capability
//!   checks (rf-widgets: `wp_save_nav_menu_items()` + `Walker_Nav_Menu_Edit`). Fallback:
//!   `wp_die( 0 )`.
//! * `setup_nav_menu_item`: `wp_setup_nav_menu_item()` (rf-widgets
//!   `nav_menu::wp_setup_nav_menu_item`). Fallback: a local port of the post / term branches.
//! * `rss_output`: `wp_widget_rss_output( $url, $args )` (rf-widgets `widgets::rss`).
//!   Fallback: the HTTP request only (transport errors print PHP's "RSS Error" paragraph).
//!
//! **Slots consumed**: `rf_admin::slots::AdminSlots::comment_edit_screen` is filled with
//! [`comment_edit::comment_edit_screen`]. The hook ids `media_upload_flash_bypass` /
//! `media_upload_html_bypass` are the ones rf-media's media templates temporarily remove.
//!
//! **Ordering**: call [`register`] after `rf_admin::register` (as `boot::register_all_with`
//! does for wave-3 crates). It inserts into rf-admin's `AjaxHandlers` (plain `insert`, so it
//! wins over any `entry().or_insert` default), sets `AdminSlots::comment_edit_screen` and
//! registers its `Routes` scripts, replacing any earlier handler for the same script. The
//! [`slots::ContentSlots`] can be filled before or after [`register`] (it only creates the
//! registry entry), but before `b.build()`.
//!
//! **Hooks added at boot** (WordPress admin-filters.php / default-filters.php):
//! `heartbeat_received` (`wp_check_locked_posts` 10, `wp_refresh_post_lock` 10,
//! `heartbeat_autosave` 500), `wp_refresh_nonces` (`wp_refresh_post_nonces` 10,
//! `wp_refresh_metabox_loader_nonces` 10; rf-admin's `wp_refresh_heartbeat_nonces` is moved
//! after them, as in admin-filters.php), `admin_notices` (`WP_Privacy_Policy_Content::notice`),
//! `attachment_submitbox_misc_actions`, the three `wp_navigation` classic-editor hooks,
//! `admin_print_scripts-post(-new).php`, the uploader bypass links, and an
//! `after_setup_theme`@11 hook that, in admin, re-adds `_wp_footer_scripts` after the
//! script-module printers on `admin_print_footer_scripts` (rf-assets registers it too early).
#![allow(clippy::too_many_arguments)]

use rf_core::AppBuilder;
use rf_core::routes::Routes;
use std::sync::Arc;

pub mod admin_hooks;
pub mod ajax_misc;
pub mod block_editor;
pub mod comment_edit;
pub mod edit_form_advanced;
pub mod edit_screen;
pub mod media_list;
pub mod media_screens;
pub mod meta_boxes;
pub mod post_edit;
pub mod post_helpers;
pub mod post_screen;
pub mod posts_list;
pub mod slots;
pub mod state;
pub mod theme_screens;
pub mod util;

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Install the routes, ajax handlers and slots of the content admin screens.
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    b.registry::<slots::ContentSlots>();
    b.registry::<rf_admin::slots::AdminSlots>().comment_edit_screen = Some(Arc::new(comment_edit::comment_edit_screen));
    {
        let routes = b.registry::<Routes>();
        routes.script("wp-admin/edit.php", Arc::new(edit_screen::edit_php));
        routes.script("wp-admin/post.php", Arc::new(post_screen::post_php));
        routes.script("wp-admin/post-new.php", Arc::new(post_screen::post_new_php));
        routes.script("wp-admin/upload.php", Arc::new(media_screens::upload_php));
        routes.script("wp-admin/media-new.php", Arc::new(media_screens::media_new_php));
        routes.script("wp-admin/widgets.php", Arc::new(theme_screens::widgets_php));
        routes.script("wp-admin/nav-menus.php", Arc::new(theme_screens::nav_menus_php));
    }
    // wp-includes/blocks/post-excerpt.php: `if ( is_admin() ) add_filter( 'excerpt_length',
    // 'block_core_post_excerpt_excerpt_length', PHP_INT_MAX )` (runs at file load in every
    // admin request; rf-blocks registers the block before `is_admin` is known).
    b.hooks.add_action("admin_init", "rf_admin_content::post_excerpt_length", 0, |ctx, _| {
        rf_core::hooks::add_filter(ctx, "excerpt_length", "block_core_post_excerpt_excerpt_length", i32::MAX, |_, _, _| rf_core::json!(101));
    });
    // admin-filters.php: `wp_page_reload_on_back_button_js()`.
    for tag in ["admin_print_scripts-post.php", "admin_print_scripts-post-new.php"] {
        b.hooks.add_action(tag, "wp_page_reload_on_back_button_js", 10, |ctx, _| {
            ctx.echo("\t<script>\n\t\tif ( typeof performance !== 'undefined' && performance.navigation && performance.navigation.type === 2 ) {\n\t\t\tdocument.location.reload( true );\n\t\t}\n\t</script>\n\t");
        });
    }
    admin_hooks::register_hooks(&mut b.hooks);
    // admin-filters.php: `attachment_submitbox_metadata()`.
    b.hooks.add_action("attachment_submitbox_misc_actions", "attachment_submitbox_metadata", 10, |ctx, _| {
        if ctx.is_admin()
            && let Err(err) = edit_form_advanced::attachment_submitbox_metadata(ctx)
        {
            tracing::warn!("attachment_submitbox_metadata: {err:?}");
        }
    });
    // admin-filters.php: the classic editor for `wp_navigation` posts
    // (`_disable_block_editor_for_navigation_post_type()`,
    // `_disable_content_editor_for_navigation_post_type()`,
    // `_enable_content_editor_for_navigation_post_type()`).
    b.hooks.add_filter("use_block_editor_for_post_type", "_disable_block_editor_for_navigation_post_type", 10, |ctx, v, args| {
        if ctx.is_admin() && args.first().and_then(|a| a.as_str()) == Some("wp_navigation") { rf_core::json!(false) } else { v }
    });
    b.hooks.add_action("edit_form_after_title", "_disable_content_editor_for_navigation_post_type", 10, |ctx, args| {
        if ctx.is_admin() && args.first().and_then(|p| p.get("post_type")).and_then(|t| t.as_str()) == Some("wp_navigation") {
            rf_models::post_types::remove_post_type_support(ctx, "wp_navigation", "editor");
        }
    });
    b.hooks.add_action("edit_form_after_editor", "_enable_content_editor_for_navigation_post_type", 10, |ctx, args| {
        if ctx.is_admin() && args.first().and_then(|p| p.get("post_type")).and_then(|t| t.as_str()) == Some("wp_navigation") {
            rf_models::post_types::add_post_type_support(ctx, "wp_navigation", &["editor"], None);
        }
    });
    // wp-admin/includes/admin-filters.php: the uploader bypass links.
    b.hooks.add_action("post-plupload-upload-ui", "media_upload_flash_bypass", 10, |ctx, _| media_screens::media_upload_flash_bypass(ctx));
    b.hooks.add_action("post-html-upload-ui", "media_upload_html_bypass", 10, |ctx, _| media_screens::media_upload_html_bypass(ctx));
    let ajax = rf_admin::ajax::ajax_handlers_mut(b);
    ajax.handlers.insert("inline-save".into(), Arc::new(post_edit::wp_ajax_inline_save));
    ajax.handlers.insert("sample-permalink".into(), Arc::new(post_screen::wp_ajax_sample_permalink));
    ajax.handlers.insert("menu-quick-search".into(), Arc::new(ajax_misc::wp_ajax_menu_quick_search));
    ajax.handlers.insert("dashboard-widgets".into(), Arc::new(ajax_misc::wp_ajax_dashboard_widgets));
    ajax.handlers.insert("parse-embed".into(), Arc::new(ajax_misc::wp_ajax_parse_embed));
    ajax.handlers.insert("set-post-thumbnail".into(), Arc::new(ajax_misc::wp_ajax_set_post_thumbnail));
    ajax.handlers.insert("get-post-thumbnail-html".into(), Arc::new(ajax_misc::wp_ajax_get_post_thumbnail_html));
    ajax.handlers.insert("add-menu-item".into(), Arc::new(ajax_misc::wp_ajax_add_menu_item));
    ajax.handlers.insert("save-attachment".into(), Arc::new(ajax_misc::wp_ajax_save_attachment));
}
