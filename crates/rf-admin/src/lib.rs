//! # rf-admin — wp-admin (WordPress 7.1.5 port)
//!
//! The wp-admin framework (bootstrap, menu, header/footer, `WP_Screen`, Toolbar,
//! `WP_List_Table`, template helpers, Settings API, admin-ajax/admin-post) and the
//! non-editor admin screens, byte-compatible with PHP WordPress 7.1.5.
//!
//! ## Wiring (integrator)
//!
//! ```ignore
//! rf_admin::register(&mut builder);              // in boot.rs, after the wave-1 crates
//! // optional: fill the wave-2 slots
//! let s = builder.registry::<rf_admin::slots::AdminSlots>();
//! s.term_link = Some(Arc::new(|ctx, id, tax| rf_rewrite::get_term_link(ctx, id, tax)));
//! ```
//!
//! [`register`] installs:
//! * **Routes** (`rf_core::routes::Routes::script`, see [`routes::admin_routes`]):
//!   `wp-admin/admin.php`, `admin-ajax.php`, `admin-post.php`, `index.php` (Dashboard),
//!   `options.php`, `options-general.php`, `options-writing.php`, `options-reading.php`,
//!   `options-discussion.php`, `options-media.php`, `options-permalink.php`,
//!   `options-privacy.php`, `privacy-policy-guide.php`, `users.php`, `user-new.php`,
//!   `user-edit.php`, `profile.php`, `authorize-application.php`, `edit-tags.php`,
//!   `term.php`, `edit-comments.php`, `comment.php`, `moderation.php`, `tools.php`,
//!   `import.php`, `export.php`, `privacy.php`, `freedoms.php`, `contribute.php`,
//!   `credits.php`, `my-sites.php`, `link-manager.php`, `link-add.php`, `link.php`.
//! * **Boot hooks**: `admin_enqueue_scripts` → `wp_auth_check_load` (+ re-ordering of the
//!   rf-assets callbacks to PHP's `default-filters.php` order); Toolbar hooks
//!   (`admin_bar_init`, `admin_bar_menu` nodes, `wp_body_open`/`in_admin_header` render,
//!   bump/header styles — [`admin_bar::register_hooks`]: `template_redirect`/`admin_init`
//!   → `_wp_admin_bar_init`, `wp_body_open`/`wp_footer`/`in_admin_header` →
//!   `wp_admin_bar_render`); admin header hooks ([`header::register_hooks`]: `admin_head`
//!   canonical/viewport/site icon/color scheme, `admin_init` headers + password-nag
//!   handler, `admin_notices` nags, `admin_print_styles` font faces, `update_footer`,
//!   `heartbeat_send`/`heartbeat_nopriv_send` → `wp_auth_check`); Settings API
//!   (`rest_api_init` → `register_initial_settings` — WP 7.1.5 no longer hooks it on
//!   `init` —, `allowed_options` → `option_update_filter`; [`settings::register_hooks`]);
//!   `wp_refresh_nonces` / `heartbeat_settings` ([`ajax::register_hooks`]); privacy policy
//!   hooks ([`privacy::register_hooks`]); `admin_page_access_denied` →
//!   `wp_link_manager_disabled_message`; `user_register` →
//!   `WP_Internal_Pointers::dismiss_pointers_for_new_users`; `admin_color_scheme_picker`;
//!   `rss2_head` → `the_generator` (WXR export; a feed crate registering the same id
//!   replaces it); `welcome_panel` → [`dashboard::wp_welcome_panel`].
//! * **Registries**: [`ajax::AjaxHandlers`] (action name → handler, pre-filled with the core
//!   handlers by [`ajax::register_core_handlers`]: heartbeat, logged-in, rest-nonce,
//!   wp-compression-test, generate-password, closed-postboxes, hidden-columns,
//!   meta-box-order, update-welcome-panel, dismiss-wp-pointer, save-user-color-scheme,
//!   date_format, time_format, autocomplete-user, destroy-sessions, add-tag, delete-tag,
//!   inline-save-tax, dim-comment, delete-comment, health-check-site-status-result; other
//!   crates add theirs with `ajax_handlers_mut(b).handlers.insert(..)` or hook
//!   `wp_ajax_{action}` directly); [`plugins::PluginFilePages`] (plugin admin pages served
//!   by file path); [`slots::AdminSlots`] (see below).
//! * **Providers**: `rf_assets::env::Providers::admin_menu_commands` = [`menu::admin_menu_commands`]
//!   (command-palette menu items).
//!
//! ### Slots ([`slots::AdminSlots`], all optional, each with an exact fallback)
//! `loading_optimization_attributes` (rf-media), `queried_object` (rf-query, front-end
//! Toolbar "Edit" node), `current_template_id` (rf-theme), `shortlink`, `term_link`,
//! `author_posts_url`, `post_type_archive_link`, `preview_post_link`, `flush_rewrite_rules`
//! (rf-rewrite), `comment_link` (comment Ajax responses), `customize_url`,
//! `has_customize_register`, `theme_name` (rf-theme; Dashboard "At a Glance"),
//! `enqueue_media` (rf-media; Site Icon / profile), `comment_edit_screen` (editor crate;
//! `comment.php?action=editcomment|editedcomment`), `profile_email_override` (rf-login).
//!
//! ### Front end
//! The Toolbar on the front end needs nothing more than the boot hooks above: rf-theme
//! only has to fire `template_redirect`, `wp_enqueue_scripts`, `wp_body_open` and
//! `wp_footer` (the queried object comes from the `queried_object` slot).
//!
//! ### Tests
//! `tests/*.rs` include the integrator's `crates/rustfolio/src/{glue,bootstrap,dispatch}.rs`
//! by `#[path]` and compare every response byte-for-byte (after nonce/time normalisation)
//! with the PHP oracle (`reference/wp-php`) on fresh `rf_test_admin_*` databases.
//!
//! ## Public API (by module)
//! * [`bootstrap`]: `admin_bootstrap(ctx)` (admin.php), `run_screen(ctx, body)`,
//!   `finish(ctx) -> Response`, `redirect_exit`, `safe_redirect_exit`, `die`, `die_status`,
//!   `check_admin_referer`, `set_screen_options`, `flush_rewrite_rules`.
//! * [`menu`]: `add_menu_page`, `add_submenu_page`, `add_{dashboard,posts,media,links,pages,
//!   comments,theme,plugins,users,management,options}_page`, `remove_menu_page`,
//!   `remove_submenu_page`, `menu_page_url`, `get_admin_page_parent`, `get_admin_page_title`,
//!   `get_plugin_page_hook(name)`, `user_can_access_admin_page`, `build_admin_menu` (menu.php),
//!   `_wp_menu_output`, `wp_get_update_data`, `admin_menu_commands`.
//! * [`header`]: `admin_header(ctx)` (admin-header.php), `admin_footer(ctx)`
//!   (admin-footer.php), nags, `wp_auth_check*`, `core_update_footer`.
//! * [`screen`]: `WpScreen` (help tabs, options, screen-reader content, columns),
//!   `wp_screen_get`, `set_current_screen`, `get_current_screen`, `convert_to_screen`,
//!   `add_screen_option`, `get_column_headers`, `get_hidden_columns`,
//!   `get_hidden_meta_boxes`, `render_screen_meta`.
//! * [`admin_bar`]: `WpAdminBar` (`add_node`/`add_menu`/`add_group`/`get_node(s)`/
//!   `remove_node`/`render`), `with_admin_bar`, `is_admin_bar_showing`, `show_admin_bar`,
//!   `_wp_admin_bar_init`, `wp_admin_bar_render`, every core `wp_admin_bar_*_menu`.
//! * [`list_table`]: trait `ListTable` (`WP_List_Table`: `display`, `views`, `search_box`,
//!   `bulk_actions`, `pagination`, `print_column_headers`, `single_row_columns`,
//!   `set_pagination_args`, `get_pagenum`, `get_items_per_page`, `current_action`, …),
//!   `ListTableBase`, `row_actions`, `get_views_links`, `Cell`.
//! * [`users_screen`]: `WpUsersListTable`, `users_php`, `wp_is_large_user_count`.
//! * [`terms_screen`]: `WpTermsListTable`, `edit_tags_php`, `term_php`, `edit_tag_message`,
//!   `wp_ajax_add_tag`, `wp_ajax_inline_save_tax`.
//! * [`settings`]: `register_setting`, `unregister_setting`, `get_registered_settings`,
//!   `register_initial_settings`, `add_allowed_options`, `remove_allowed_options`,
//!   `options_php` (options.php incl. All Settings).
//! * [`template`]: meta boxes (`add_meta_box`, `remove_meta_box`, `do_meta_boxes`),
//!   Settings API rendering (`add_settings_section`, `add_settings_field`,
//!   `do_settings_sections`, `do_settings_fields`, `add_settings_error`,
//!   `get_settings_errors`, `settings_errors`, `settings_fields`), `submit_button`,
//!   `get_submit_button`, `wp_admin_notice`, `wp_get_admin_notice`, `wp_dropdown_roles`,
//!   `wp_get_tooltip`, `wp_admin_html_begin`.
//! * [`options_screens`]: `options_general`, `options_media`, `options_writing`,
//!   `options_reading`, `options_discussion`, `options_permalink`, `got_url_rewrite`;
//!   [`privacy`]: `options_privacy`, `privacy_policy_guide_php`, `PolicyContent`,
//!   `wp_add_privacy_policy_content`; [`simple_screens`]: `tools_php`, `privacy_php`,
//!   `freedoms_php`, `contribute_php`, `credits_php` (`wp_credits`), `moderation_php`,
//!   `my_sites_php`, `link_manager_php`.
//! * [`dashboard`]: `index_php`, `wp_dashboard_setup`, `wp_add_dashboard_widget`,
//!   `wp_dashboard`, `wp_dashboard_right_now`, `update_right_now_message`,
//!   `wp_dashboard_site_activity`, `wp_dashboard_recent_posts`,
//!   `wp_dashboard_recent_comments` (+ row), `wp_dashboard_quick_press`,
//!   `wp_dashboard_recent_drafts`, `wp_dashboard_site_health`, `wp_dashboard_events_news`,
//!   `wp_print_community_events_markup`/`_templates`, `wp_localize_community_events`,
//!   `wp_welcome_panel`, `get_comment_author_link`, `comment_excerpt`.
//! * [`user_edit`]: `profile_php`, `user_edit_php`, `user_new_php`, `edit_user`,
//!   `add_user`, `admin_color_scheme_picker`; [`app_passwords`]:
//!   `WpApplicationPasswordsListTable`; [`authorize_application`]:
//!   `authorize_application_php`, `wp_is_authorize_application_password_request_valid`,
//!   `wp_is_authorize_application_redirect_url_valid`.
//! * [`comments_screen`]: `WpCommentsListTable`, `edit_comments_php`, `comment_php`,
//!   `wp_comment_reply`, `wp_comment_trashnotice`, comment-template helpers.
//! * [`import_screen`]: `import_php`, `register_importer`, `get_importers`,
//!   `wp_get_popular_importers`; [`export_screen`]: `export_php`; [`export`]: `export_wp`
//!   (WXR 1.2) and the `wxr_*` helpers.
//! * [`editor`]: `wp_editor` (Quicktags only), `wp_link_dialog`; [`timezone`]:
//!   `wp_timezone_choice`.
//! * [`ajax`]: `admin_ajax`, `admin_post`, `wp_send_json(_success/_error)`,
//!   `WpAjaxResponse`/`AjaxResponseItem` (`WP_Ajax_Response`), `send_origin_headers`,
//!   `get_allowed_http_origins`, `is_allowed_http_origin`, the core `wp_ajax_*` handlers.
//! * [`dropdowns`]: `wp_dropdown_categories`, `wp_dropdown_pages`, `wp_dropdown_users` (local ports; rf-query
//!   is wave 2). [`links`]: `get_edit_post_link`, `get_edit_term_link`, `get_edit_user_link`,
//!   `get_edit_profile_url`, `get_dashboard_url`, `get_permalink`, `get_term_link`, ….
//!   [`avatar`]: `get_avatar`, `get_avatar_url`, `get_avatar_data`.
//!   [`usersettings`]: `get_user_setting`, `set_user_setting`, `wp_user_settings`, ….
//! * [`state`]: per-request admin globals (`$menu`, `$submenu`, `$parent_file`,
//!   `$submenu_file`, `$title`, `$plugin_page`, rewritten `REQUEST_URI`).
#![allow(clippy::too_many_arguments)]
#![allow(clippy::type_complexity, clippy::if_same_then_else)]

use std::sync::Arc;

pub mod admin_bar;
pub mod ajax;
pub mod app_passwords;
pub mod authorize_application;
pub mod avatar;
pub mod bootstrap;
pub mod comments_screen;
pub mod dashboard;
pub mod dropdowns;
pub mod editor;
pub mod export;
pub mod export_screen;
pub mod header;
pub mod import_screen;
pub mod links;
pub mod list_table;
pub mod menu;
pub mod options_js;
pub mod options_screens;
pub mod plugins;
pub mod privacy;
pub mod routes;
pub mod rustfolio_about;
pub mod screen;
pub mod settings;
pub mod simple_screens;
pub mod slots;
pub mod state;
pub mod template;
pub mod timezone;
pub mod terms_screen;
pub mod users;
pub mod users_screen;
pub mod user_edit;
pub mod usersettings;
pub mod util;

/// A page/importer callback (`callable` in PHP): echoes into the context.
pub type ActionCallback = Arc<dyn Fn(&rf_core::Ctx) + Send + Sync>;

/// Re-add hook callbacks (same priority) at the end of their priority group, to reproduce
/// WordPress' `add_action()` order across crates that register at boot independently.
fn move_to_end(h: &mut rf_core::hooks::Hooks, tag: &str, ids: &[&str]) {
    for id in ids {
        if let Some((prio, cb)) = h.get_callback(tag, id) {
            h.remove_filter(tag, id, Some(prio));
            h.add_filter_arc(tag, id, prio, cb);
        }
    }
}

/// Install rf-admin's registries, hooks and routes.
pub fn register(b: &mut rf_core::AppBuilder) {
    // default-filters.php order: wp_auth_check_load is hooked before the script-loader and
    // Toolbar callbacks (the enqueue order decides the concatenation order).
    b.hooks.add_action("admin_enqueue_scripts", "wp_auth_check_load", 10, |ctx, _| header::wp_auth_check_load(ctx));
    admin_bar::register_hooks(&mut b.hooks);
    header::register_hooks(&mut b.hooks);
    move_to_end(
        &mut b.hooks,
        "admin_enqueue_scripts",
        &[
            "wp_common_block_scripts_and_styles",
            "wp_enqueue_command_palette_assets",
            "wp_enqueue_view_transitions_admin_css",
            "wp_enqueue_admin_bar_header_styles",
            "wp_enqueue_emoji_styles",
        ],
    );
    settings::register_hooks(&mut b.hooks);
    privacy::register_hooks(&mut b.hooks);
    b.hooks.add_action("admin_page_access_denied", "wp_link_manager_disabled_message", 10, |ctx, _| {
        simple_screens::wp_link_manager_disabled_message(ctx)
    });
    // `WP_Internal_Pointers::dismiss_pointers_for_new_users()` (admin-filters.php, which is
    // only loaded for admin requests).
    b.hooks.add_action("user_register", "WP_Internal_Pointers::dismiss_pointers_for_new_users", 10, |ctx, args| {
        if !ctx.is_admin() {
            return;
        }
        let uid = args.first().map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
        let _ = rf_models::users::add_user_meta(ctx, uid, "dismissed_wp_pointers", rf_core::Value::String(String::new()), false);
    });
    b.hooks.add_action("admin_color_scheme_picker", "admin_color_scheme_picker", 10, |ctx, args| {
        let uid = args.first().map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
        user_edit::admin_color_scheme_picker(ctx, uid);
    });
    // default-filters.php: `add_action( 'rss2_head', 'the_generator' )` (fired by the WXR
    // export). Same id as a feed crate would use, so its registration replaces this one.
    b.hooks.add_action("rss2_head", "the_generator", 10, |ctx, _| export::rss2_head_generator(ctx));
    // default-filters.php: `add_action( 'welcome_panel', 'wp_welcome_panel' )`.
    b.hooks.add_action("welcome_panel", "wp_welcome_panel", 10, |ctx, _| dashboard::wp_welcome_panel(ctx));
    ajax::register_hooks(&mut b.hooks);
    ajax::register_core_handlers(b);
    rf_assets::env::providers_mut(b).admin_menu_commands = Some(Arc::new(menu::admin_menu_commands));
    routes::register_routes(b);
}
