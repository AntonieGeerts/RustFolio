//! rf-rest-site (wave 3): the remaining core REST controllers, on top of rf-rest's server
//! and `WP_REST_Controller` infrastructure.
//!
//! | PHP class | module |
//! |---|---|
//! | `WP_REST_Themes_Controller` | [`themes`] |
//! | `WP_REST_Plugins_Controller` (offline-safe) | [`plugins`], [`wporg`] |
//! | `WP_REST_Block_Patterns_Controller`, `WP_REST_Block_Pattern_Categories_Controller` | [`block_patterns`] |
//! | `WP_REST_Menus_Controller`, `WP_REST_Menu_Items_Controller` (+ autosaves), `WP_REST_Menu_Locations_Controller` | [`menus`], [`nav_menu`] |
//! | `WP_REST_Sidebars_Controller`, `WP_REST_Widgets_Controller`, `WP_REST_Widget_Types_Controller` (+ encode / render) | [`widgets`] |
//! | `WP_REST_Templates_Controller` (templates, template parts, lookup), `WP_REST_Template_Revisions_Controller`, `WP_REST_Template_Autosaves_Controller` | [`templates`] |
//! | `WP_REST_Global_Styles_Controller` (+ theme item / variations), `WP_REST_Global_Styles_Revisions_Controller` | [`global_styles`] |
//! | `WP_REST_Font_Families_Controller`, `WP_REST_Font_Faces_Controller`, `WP_REST_Font_Collections_Controller` | [`fonts`] |
//! | `WP_REST_Site_Health_Controller` (`wp-site-health/v1`) | [`site_health`] |
//! | pattern directory, block directory (offline: PHP's request errors), URL details, navigation fallback (`wp-block-editor/v1`), edit-site export (`wp-block-editor/v1/export`) | [`misc`] |
//! | `WP_REST_Icons_Controller`, `WP_REST_Icon_Collections_Controller` + the icons API (`WP_Icons_Registry`, `WP_Icon_Collections_Registry`) | [`icons`] |
//! | `WP_REST_View_Config_Controller` + `wp_get_entity_view_config()` (`WP_Entity_View_Config_Data`, the core post type callbacks) | [`view_config`] |
//! | `WP_REST_Abilities_V1_{Categories,List,Run}_Controller` + the Abilities API (registries, `WP_Ability`, core abilities, `wp_prepare_json_schema_for_client()`) | [`abilities`] |
//!
//! Block renderer, oEmbed (including the proxy) and the post / term / user controllers
//! are rf-rest's own.
//!
//! # Public API
//!
//! * [`register`]: installs everything below into an [`AppBuilder`].
//! * Controllers (`*Controller::new(ctx, post_type_or_taxonomy)` / `default()` plus
//!   `register_routes()`), usable on their own.
//! * Nav menus ([`nav_menu`]): `register_nav_menus`, `unregister_nav_menu`,
//!   `get_registered_nav_menus`, `get_nav_menu_locations`, `wp_get_nav_menu_object`,
//!   `wp_setup_nav_menu_item`, `wp_update_nav_menu_object`, `wp_update_nav_menu_item`,
//!   `wp_delete_nav_menu`, `is_nav_menu_item`.
//! * Widgets helpers ([`widgets`]): `wp_parse_widget_id`, `wp_find_widgets_sidebar`,
//!   `wp_assign_widget_to_sidebar`, the [`widgets::WidgetsBackend`] trait.
//! * Fonts ([`fonts`]): `wp_register_font_collection`, `wp_unregister_font_collection`,
//!   `get_font_collections`, `font_collection_data`, `sanitize_font_family`,
//!   `get_font_face_slug`.
//! * Site health ([`site_health`]): `get_test_dotorg_communication`,
//!   `get_test_https_status`, `get_test_authorization_header`.
//! * Icons ([`icons`]): `wp_register_icon_collection`, `wp_unregister_icon_collection`,
//!   `wp_register_icon`, `wp_unregister_icon`, `get_registered_icon`,
//!   `get_registered_icons`, `get_all_icon_collections`.
//! * View config ([`view_config`]): `wp_get_entity_view_config`, [`view_config::ViewConfigData`]
//!   (`set` / `replace` / `merge` / `remove`, the filter value format).
//! * Abilities ([`abilities`]): `wp_register_ability_category`,
//!   `wp_unregister_ability_category`, `wp_has_ability_category`,
//!   `wp_get_ability_category`, `wp_get_ability_categories`, `wp_register_ability`,
//!   `wp_unregister_ability`, `wp_has_ability`, `wp_get_ability`, `wp_get_abilities`
//!   ([`abilities::AbilitiesQuery`]), [`abilities::Ability`] (`execute`,
//!   `check_permissions`, `normalize_input`, `validate_input`),
//!   `wp_prepare_json_schema_for_client`.
//! * Nav menu items: [`nav_menu::wp_get_nav_menu_items`].
//! * [`misc::get_navigation_fallback`] (`WP_Navigation_Fallback::get_fallback()`),
//!   [`global_styles::validate_custom_css`], [`templates::sanitize_template_id`].
//!
//! # Wiring
//!
//! Slots this crate exposes (registries in the `AppBuilder`; all optional, each with a
//! WordPress-plain fallback):
//!
//! * [`widgets::WidgetsSlot`] `{ backend: Option<Arc<dyn WidgetsBackend>> }`: the classic
//!   widgets (`$wp_registered_widgets`, `WP_Widget` instances, forms, previews, sidebars
//!   from the theme). rf-widgets should provide it. Fallback: the 18 core widgets with
//!   `WP_Widget`'s base behaviour, only the block widget having its own update / form /
//!   output.
//! * [`site_health::SiteHealthSlot`] `{ backend: Option<Arc<dyn SiteHealthBackend>> }`:
//!   `WP_Site_Health` tests that need wp-admin (`background_updates`,
//!   `loopback_requests`, `page_cache`) and `WP_Debug_Data::get_sizes()`. Fallback: those
//!   tests answer `rest_site_health_test_unavailable` (500) and directory sizes
//!   `not_available` (500); `dotorg_communication`, `https_status` and
//!   `authorization_header` are ported here.
//! * [`misc::NavigationFallbackSlot`] `{ create_classic_menu_fallback }`: the classic menu
//!   to navigation block conversion (rf-blocklib-site). Fallback: the most recent
//!   published `wp_navigation` post, else a new default one (`<!-- wp:page-list /-->`).
//! * [`icons::IconsSlot`] `{ get_registered_icons, get_registered_icon,
//!   get_all_collections }`: a shared icons registry (rf-blocklib-content's, used by
//!   `core/icon`). Fallback: this crate's per-request registries seeded from the core
//!   manifest read at boot.
//!
//! Hooks this crate adds at boot (default-filters.php):
//!
//! * `_delete_option_fresh_site` (priority 0) on `rest_after_save_widget`,
//!   `rest_delete_widget` and `rest_save_sidebar`.
//! * `get_entity_view_config_posttype_{page,wp_block,wp_template_part,wp_template}`
//!   (priority 5): the core view configs. Callbacks receive and return
//!   [`view_config::ViewConfigData::to_value`] (`{"config", "defaults"}`).
//! * `wp_abilities_api_categories_init` / `wp_abilities_api_init` (priority 10): the core
//!   ability categories and abilities. Other crates register theirs on the same actions
//!   (the registries are created on first use in a request, as PHP's `get_instance()`).
//!
//! Slots of rf-rest this crate fills ([`register`]):
//!
//! * `RestBridges.controller_routes` for every class above (the post type / taxonomy
//!   controllers receive their post type / taxonomy name).
//! * `RestBridges.parent_controllers` for `WP_REST_Templates_Controller`,
//!   `WP_REST_Menu_Items_Controller` and `WP_REST_Global_Styles_Controller`, so rf-rest's
//!   native revisions / autosaves controllers resolve their parent through them.
//! * `ArgCallbackRegistry`: `rf_rest_site::wp_parse_str`,
//!   `rf_rest_site::validate_menu_locations`, `rf_rest_site::sanitize_html_class_list`,
//!   `rf_rest_site::validate_menu_item_url` (named callbacks used in schema
//!   `arg_options`).
//!
//! Themes register their menu locations with [`nav_menu::register_nav_menus`] (per request,
//! e.g. on `after_setup_theme`); font collections with [`fonts::wp_register_font_collection`]
//! (the default Google Fonts collection is registered on first use).
//!
//! Ordering: call [`register`] after `rf_rest::register` (it inserts into rf-rest's
//! registries) and before the app is built, in the wave-3 slot of `register_all`. The
//! integrator then sets `WidgetsSlot` / `SiteHealthSlot` / `NavigationFallbackSlot`
//! backends (after this crate's `register`, which only creates empty slots).
//!
//! # Not done
//!
//! * Font file uploads (`multipart` font faces) answer `rest_font_upload_unknown_error`.
//! * Network-only paths (pattern / block directory results, URL details of a reachable
//!   URL) are ported but only exercised offline, where they give PHP's request errors.
//! * Edit-site export sends the zip with only its own headers (PHP keeps the REST
//!   headers already sent).
//! * Without a [`site_health::SiteHealthSlot`] backend, the `background-updates`,
//!   `loopback-requests`, `page-cache` and `directory-sizes` site health routes answer
//!   500 (see Wiring).
//! * Without a [`widgets::WidgetsSlot`] backend, non-block widget forms / previews are
//!   the `WP_Widget` base ones, and widget render previews have no `wp_head()` output.
//! * `_doing_it_wrong()` notices of the icons / abilities registries are not emitted (the
//!   invalid registration is refused as in PHP). Abilities: `ability_class` (custom
//!   `WP_Ability` subclasses) is not supported; the `rest_abilities_collection_params`
//!   filter is not applied (the args are PHP's index snapshot).

#![allow(clippy::result_large_err, clippy::type_complexity)]

pub mod abilities;
pub mod base;
pub mod block_patterns;
pub mod fonts;
pub mod global_styles;
pub mod icons;
pub mod menus;
pub mod misc;
pub mod nav_menu;
pub mod plugins;
pub mod site_health;
pub mod templates;
pub mod themes;
pub mod view_config;
pub mod widgets;
pub mod wporg;

use rf_core::{AppBuilder, Ctx};
use std::rc::Rc;
use std::sync::Arc;

fn bridge(b: &mut AppBuilder, class: &str, f: impl Fn(&Ctx, &str) + Send + Sync + 'static) {
    b.registry::<rf_rest::bridges::RestBridges>().controller_routes.insert(class.to_string(), Arc::new(f));
}

/// Register a named arg callback.
fn named(b: &mut AppBuilder, name: &str, f: fn(&Ctx, &rf_core::Value, &rf_rest::request::RestRequest, &str) -> rf_core::RfResult<rf_core::Value>) {
    b.registry::<rf_rest::server::ArgCallbackRegistry>().register(name, Arc::new(f));
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Install the crate (see the Wiring section).
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    bridge(b, "WP_REST_Themes_Controller", |ctx, _| Rc::new(themes::ThemesController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Plugins_Controller", |ctx, _| Rc::new(plugins::PluginsController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Block_Patterns_Controller", |ctx, _| Rc::new(block_patterns::BlockPatternsController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Menu_Locations_Controller", |ctx, _| Rc::new(menus::MenuLocationsController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Menus_Controller", |ctx, tax| Rc::new(menus::MenusController::new(ctx, tax)).register_routes(ctx));
    bridge(b, "WP_REST_Menu_Items_Controller", |ctx, pt| Rc::new(menus::MenuItemsController::new(ctx, pt)).register_routes(ctx));
    b.registry::<rf_rest::bridges::RestBridges>().parent_controllers.insert(
        "WP_REST_Menu_Items_Controller".into(),
        Arc::new(|ctx, pt| Rc::new(menus::MenuItemsParent(Rc::new(menus::MenuItemsController::new(ctx, pt)))) as Rc<dyn rf_rest::controllers::revisions::ParentController>),
    );
    bridge(b, "WP_REST_Sidebars_Controller", |ctx, _| Rc::new(widgets::SidebarsController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Widget_Types_Controller", |ctx, _| Rc::new(widgets::WidgetTypesController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Widgets_Controller", |ctx, _| Rc::new(widgets::WidgetsController::default()).register_routes(ctx));
    b.registry::<widgets::WidgetsSlot>();
    named(b, "rf_rest_site::wp_parse_str", widgets::sanitize_form_data);
    // default-filters.php: "Mark site as no longer fresh" (the REST widget actions).
    for action in ["rest_after_save_widget", "rest_delete_widget", "rest_save_sidebar"] {
        b.hooks.add_action(action, "_delete_option_fresh_site", 0, |ctx, _| {
            let _ = rf_core::options::update_option(ctx, "fresh_site", rf_core::json!("0"), Some(false));
        });
    }
    bridge(b, "WP_REST_Templates_Controller", |ctx, pt| Rc::new(templates::TemplatesController::new(ctx, pt)).register_routes(ctx));
    bridge(b, "WP_REST_Template_Revisions_Controller", |ctx, pt| Rc::new(templates::TemplateRevisionsController::new(ctx, pt)).register_routes(ctx));
    bridge(b, "WP_REST_Template_Autosaves_Controller", |ctx, pt| Rc::new(templates::TemplateAutosavesController::new(ctx, pt)).register_routes(ctx));
    b.registry::<rf_rest::bridges::RestBridges>().parent_controllers.insert(
        "WP_REST_Templates_Controller".into(),
        Arc::new(|ctx, pt| Rc::new(templates::TemplatesParent(Rc::new(templates::TemplatesController::new(ctx, pt)))) as Rc<dyn rf_rest::controllers::revisions::ParentController>),
    );
    named(b, "rf_rest_site::validate_menu_locations", menus::validate_menu_locations);
    named(b, "rf_rest_site::sanitize_html_class_list", menus::sanitize_html_class_list);
    named(b, "rf_rest_site::validate_menu_item_url", menus::validate_menu_item_url);
    bridge(b, "WP_REST_Global_Styles_Controller", |ctx, pt| Rc::new(global_styles::GlobalStylesController::new(ctx, pt)).register_routes(ctx));
    bridge(b, "WP_REST_Global_Styles_Revisions_Controller", |ctx, pt| Rc::new(global_styles::GlobalStylesRevisionsController::new(ctx, pt)).register_routes(ctx));
    b.registry::<rf_rest::bridges::RestBridges>().parent_controllers.insert(
        "WP_REST_Global_Styles_Controller".into(),
        Arc::new(|ctx, pt| Rc::new(global_styles::GlobalStylesParent(Rc::new(global_styles::GlobalStylesController::new(ctx, pt)))) as Rc<dyn rf_rest::controllers::revisions::ParentController>),
    );
    bridge(b, "WP_REST_Font_Families_Controller", |ctx, pt| Rc::new(fonts::FontFamiliesController::new(ctx, pt)).register_routes(ctx));
    bridge(b, "WP_REST_Font_Faces_Controller", |ctx, pt| Rc::new(fonts::FontFacesController::new(ctx, pt)).register_routes(ctx));
    bridge(b, "WP_REST_Font_Collections_Controller", |ctx, _| Rc::new(fonts::FontCollectionsController::default()).register_routes(ctx));
    bridge(b, "WP_REST_Site_Health_Controller", |ctx, _| Rc::new(site_health::SiteHealthController::default()).register_routes(ctx));
    b.registry::<site_health::SiteHealthSlot>();
    for class in misc::CLASSES {
        bridge(b, class, |ctx, _| misc::register_class(ctx, class));
    }
    b.registry::<misc::NavigationFallbackSlot>();
    b.registry::<icons::IconsSlot>();
    icons::register(b);
    view_config::register_hooks(&mut b.hooks);
    abilities::register_hooks(&mut b.hooks);
    bridge(b, "WP_REST_Block_Pattern_Categories_Controller", |ctx, _| Rc::new(block_patterns::BlockPatternCategoriesController::default()).register_routes(ctx));
}
