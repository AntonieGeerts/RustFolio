//! # rf-widgets — classic widgets, sidebars and nav menus
//!
//! Port of WordPress 7.1.5:
//!
//! * `wp-includes/widgets.php` — sidebars and widget registration, `dynamic_sidebar()`,
//!   `is_active_sidebar()`, `wp_get/set_sidebars_widgets()`, `retrieve_widgets()`,
//!   `wp_map_sidebars_widgets()`, `the_widget()`, `wp_render_widget()` … ([`api`]);
//! * `class-wp-widget.php` / `class-wp-widget-factory.php` ([`widget`]);
//! * every core widget of `wp-includes/widgets/*.php` ([`widgets`]);
//! * `nav-menu.php` ([`nav_menu`]), `nav-menu-template.php` and `class-walker-nav-menu.php`
//!   ([`nav_menu_template`]);
//! * the `core/legacy-widget` and `core/widget-group` blocks ([`blocks`]);
//! * the widget parts of `wp-admin/includes/widgets.php` ([`admin`]).
//!
//! PHP globals (`$wp_registered_sidebars`, `$wp_registered_widgets`, `$wp_widget_factory`,
//! `$_wp_sidebars_widgets`, `$sidebars_widgets`, `$_wp_registered_nav_menus`, the
//! `static`s of the widget classes …) live in the per-request [`state::WidgetsState`].
//!
//! ## Public API
//! * Sidebars: [`api::register_sidebar`], [`api::register_sidebars`],
//!   [`api::unregister_sidebar`], [`api::is_registered_sidebar`],
//!   [`api::registered_sidebars`], [`api::wp_get_sidebar`], [`api::dynamic_sidebar`]
//!   (echoes) / [`api::dynamic_sidebar_html`], [`api::is_active_sidebar`],
//!   [`api::is_dynamic_sidebar`], [`api::wp_get_sidebars_widgets`],
//!   [`api::wp_set_sidebars_widgets`], [`api::retrieve_widgets`],
//!   [`api::wp_map_sidebars_widgets`], [`api::wp_find_widgets_sidebar`],
//!   [`api::wp_assign_widget_to_sidebar`], [`api::wp_get_widget_defaults`].
//! * Widgets: [`api::register_widget`] / [`api::unregister_widget`] (by PHP class name),
//!   [`widget::register_widget_class`] (boot: add a widget class), [`widget::WidgetImpl`],
//!   [`widget::WpWidget`], [`api::wp_register_sidebar_widget`],
//!   [`api::wp_register_widget_control`], [`api::is_active_widget`], [`api::the_widget`],
//!   [`api::wp_render_widget`], [`api::wp_render_widget_control`],
//!   [`api::call_widget_update`], [`api::wp_parse_widget_id`],
//!   [`api::wp_use_widgets_block_editor`], [`widget::get_widget_object`],
//!   [`widget::get_widget_key`], [`widget::factory_widgets`].
//! * Widget REST helpers (for rf-rest-site's `WP_REST_Widget_Types_Controller` /
//!   `WP_REST_Widgets_Controller`): [`widget::WpWidget::get_settings`] /
//!   [`widget::WpWidget::save_settings`], [`api::widget_object_of`],
//!   [`api::registered_widgets`], [`api::registered_widget_update`].
//! * Nav menus: [`nav_menu::register_nav_menus`], [`nav_menu::get_registered_nav_menus`],
//!   [`nav_menu::get_nav_menu_locations`], [`nav_menu::has_nav_menu`],
//!   [`nav_menu::wp_get_nav_menu_object`], [`nav_menu::wp_get_nav_menus`],
//!   [`nav_menu::wp_get_nav_menu_items`], [`nav_menu::wp_setup_nav_menu_item`],
//!   [`nav_menu::wp_create_nav_menu`], [`nav_menu::wp_update_nav_menu_object`],
//!   [`nav_menu::wp_update_nav_menu_item`], [`nav_menu::wp_delete_nav_menu`],
//!   [`nav_menu::wp_map_nav_menu_locations`], [`nav_menu::classic_menu_to_blocks`];
//!   [`nav_menu_template::wp_nav_menu`], [`nav_menu_template::WalkerNavMenu`],
//!   [`nav_menu_template::walk_nav_menu_tree`],
//!   [`nav_menu_template::_wp_menu_item_classes_by_context`], named walkers / fallbacks
//!   ([`nav_menu_template::register_nav_menu_walker`],
//!   [`nav_menu_template::register_nav_menu_fallback`]).
//! * Blocks: [`blocks::render_block_core_legacy_widget`],
//!   [`blocks::render_block_core_widget_group`],
//!   [`blocks::handle_legacy_widget_preview_iframe`].
//! * Admin (`wp-admin/includes/widgets.php`, for rf-admin-content's widgets.php screen and
//!   the `save-widget` / `widgets-order` ajax actions): [`admin`]; Appearance > Widgets
//!   menu entry: [`admin::wp_maybe_load_widgets`] / [`admin::wp_widgets_add_menu`]
//!   (writes rf-admin's `$submenu['themes.php']`).
//!
//! ## Boot
//! ```ignore
//! rustfolio::boot::register_all_with(&mut b, rf_widgets::register);
//! ```
//! [`register`] must run after `rf_blocks::register`, `rf_theme::register` and
//! `rf_formatting::register` (it attaches block render callbacks, fills rf-theme slots and
//! appends to their filters) and **before `rf_blocks::init`** (the render callbacks of
//! `core/legacy-widget` / `core/widget-group` must be attached when core block types are
//! registered). `register_all_with`'s `extra` slot satisfies all of this.
//!
//! Hooks installed (default-filters.php / blocks/*.php):
//!
//! | hook | callback | priority |
//! |---|---|---|
//! | `init` | `wp_widgets_init` (registers core widget classes, fires `widgets_init`) | 1 |
//! | `widgets_init` | `_wp_block_theme_register_classic_sidebars` | 1 |
//! | `widgets_init` | `WP_Widget_Factory::_register_widgets` | 100 |
//! | `after_switch_theme` | `_wp_menus_changed`, `_wp_sidebars_changed` | 10 |
//! | `delete_post` | `_wp_delete_post_menu_item` | 10 |
//! | `delete_term` | `_wp_delete_tax_menu_item` | 10 |
//! | `transition_post_status` | `_wp_auto_add_pages_to_menu` | 10 |
//! | `split_shared_term` | `_wp_check_split_terms_in_menus`, `_wp_check_split_nav_menu_terms` | 10 |
//! | `nav_menu_item_id` | `_nav_menu_item_id_use_once` | 10 |
//! | `nav_menu_css_class` | `wp_nav_menu_remove_menu_item_has_children_class` | 10 |
//! | `admin_head` | `wp_check_widget_editor_deps` | 10 |
//! | `admin_init` | `handle_legacy_widget_preview_iframe` | 20 |
//! | `dynamic_sidebar_before` / `_after` | `note_` / `discard_sidebar_being_rendered` | 10 |
//! | `plugins_loaded` | `wp_maybe_load_widgets` (→ `_admin_menu`: `wp_widgets_add_menu`) | 0 |
//!
//! (`widget_block_content` → `do_shortcode` @11 and the `widget_text*` filters of
//! default-filters.php are installed by rf-formatting.)
//!
//! ## Wiring
//! Slots exposed ([`slots::WidgetsSlots`], set with [`slots::slots_mut`]); every slot has a
//! WordPress-plain fallback:
//! * `fetch_feed` (rf-feeds' SimplePie port) — fallback: direct HTTP fetch + minimal
//!   RSS 2.0 / RSS 1.0 / Atom parser, no cache;
//! * `is_customize_preview`, `customize_manager` (a Customizer crate) — fallback: rf-theme's
//!   `is_customize_preview` slot / false;
//! * `wp_enqueue_editor`, `wp_enqueue_code_editor` (rf-admin-content's `_WP_Editors` /
//!   CodeMirror settings) — fallback: no-op / `false`.
//!
//! Slots filled by [`register`] in wave-1/2 crates: `rf_theme::slots::ThemeSlots::
//! registered_sidebars` (the `$wp_registered_sidebars` stored by `switch_theme()`) and
//! `sidebars_widgets` (the `$sidebars_widgets` global) — only when still unset.
//!
//! Slots other wave-3 crates expose that the integrator should fill from this crate:
//! * rf-blocklib-site `SiteBlockSlots::classic_menu_to_blocks` ←
//!   [`nav_menu::classic_menu_to_blocks`];
//! * rf-rest-site (menus / menu-items / menu-locations / sidebars / widgets / widget-types
//!   controllers) should call this crate's [`nav_menu`] and [`api`] functions instead of
//!   its own registries (see the crate report's "Needed changes in other crates").
//!
//! Callable arguments of PHP (`walker`, `fallback_cb`, widget callbacks) are names resolved
//! through boot registries ([`nav_menu_template::NavMenuCallbacks`],
//! [`widget::WidgetClassRegistry`]) or typed callbacks ([`state::WidgetCallback`]).

pub mod admin;
pub mod api;
pub mod blocks;
pub mod nav_menu;
pub mod nav_menu_template;
pub mod slots;
pub mod state;
pub mod util;
pub mod widget;
pub mod widgets;

use rf_core::hooks::action_fn;
use rf_core::php::{to_php_string, value_intval};
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

fn action(b: &mut AppBuilder, tag: &str, id: &str, priority: i32, f: impl Fn(&Ctx, &[Value]) + Send + Sync + 'static) {
    b.hooks.add_filter_arc(tag, id, priority, action_fn(f));
}

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

fn arg_u64(args: &[Value], i: usize) -> u64 {
    value_intval(&arg(args, i)).max(0) as u64
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Installs the widget / nav-menu subsystem (see the crate docs for ordering and hooks).
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    b.registry::<slots::WidgetsSlots>();
    b.registry::<nav_menu_template::NavMenuCallbacks>();
    widgets::register_classes(b);

    action(b, "init", "wp_widgets_init", 1, |ctx, _| api::wp_widgets_init(ctx));
    action(b, "widgets_init", "_wp_block_theme_register_classic_sidebars", 1, |ctx, _| api::_wp_block_theme_register_classic_sidebars(ctx));
    action(b, "widgets_init", "WP_Widget_Factory::_register_widgets", 100, |ctx, _| widget::_register_widgets(ctx));
    action(b, "after_switch_theme", "_wp_menus_changed", 10, |ctx, _| nav_menu::_wp_menus_changed(ctx));
    action(b, "after_switch_theme", "_wp_sidebars_changed", 10, |ctx, _| api::_wp_sidebars_changed(ctx));
    action(b, "delete_post", "_wp_delete_post_menu_item", 10, |ctx, a| nav_menu::_wp_delete_post_menu_item(ctx, arg_u64(a, 0)));
    action(b, "delete_term", "_wp_delete_tax_menu_item", 10, |ctx, a| nav_menu::_wp_delete_tax_menu_item(ctx, arg_u64(a, 0), &to_php_string(&arg(a, 2))));
    action(b, "transition_post_status", "_wp_auto_add_pages_to_menu", 10, |ctx, a| {
        nav_menu::_wp_auto_add_pages_to_menu(ctx, &to_php_string(&arg(a, 0)), &to_php_string(&arg(a, 1)), &arg(a, 2));
    });
    action(b, "split_shared_term", "_wp_check_split_terms_in_menus", 10, |ctx, a| {
        nav_menu::_wp_check_split_terms_in_menus(ctx, arg_u64(a, 0), arg_u64(a, 1), &to_php_string(&arg(a, 3)));
    });
    action(b, "split_shared_term", "_wp_check_split_nav_menu_terms", 10, |ctx, a| {
        nav_menu::_wp_check_split_nav_menu_terms(ctx, arg_u64(a, 0), arg_u64(a, 1), &to_php_string(&arg(a, 3)));
    });
    b.hooks.add_filter("nav_menu_item_id", "_nav_menu_item_id_use_once", 10, |ctx, v, a| nav_menu_template::_nav_menu_item_id_use_once(ctx, v, &arg(a, 0)));
    b.hooks.add_filter("nav_menu_css_class", "wp_nav_menu_remove_menu_item_has_children_class", 10, |_ctx, v, a| {
        nav_menu_template::wp_nav_menu_remove_menu_item_has_children_class(v, a.get(1), a.get(2))
    });
    action(b, "admin_head", "wp_check_widget_editor_deps", 10, |ctx, _| api::wp_check_widget_editor_deps(ctx));
    action(b, "admin_init", "handle_legacy_widget_preview_iframe", 20, |ctx, _| blocks::handle_legacy_widget_preview_iframe(ctx));
    action(b, "dynamic_sidebar_before", "note_sidebar_being_rendered", 10, |ctx, a| blocks::note_sidebar_being_rendered(ctx, &arg(a, 0)));
    action(b, "dynamic_sidebar_after", "discard_sidebar_being_rendered", 10, |ctx, _| blocks::discard_sidebar_being_rendered(ctx));
    action(b, "plugins_loaded", "wp_maybe_load_widgets", 0, |ctx, _| admin::wp_maybe_load_widgets(ctx));

    rf_blocks::attach_render_callback(b, "core/legacy-widget", Arc::new(|ctx, attrs, _content, _block| blocks::render_block_core_legacy_widget(ctx, attrs)));
    rf_blocks::attach_render_callback(b, "core/widget-group", Arc::new(|ctx, attrs, _content, block| blocks::render_block_core_widget_group(ctx, attrs, block)));

    let theme_slots = rf_theme::slots::slots_mut(b);
    if theme_slots.registered_sidebars.is_none() {
        theme_slots.registered_sidebars = Some(Arc::new(api::registered_sidebars_value));
    }
    if theme_slots.sidebars_widgets.is_none() {
        theme_slots.sidebars_widgets = Some(Arc::new(api::sidebars_widgets_global));
    }
}
