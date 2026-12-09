//! Pluggable slots for functionality owned by sibling wave-3 crates (rf-widgets: widget and
//! nav-menu APIs). Filled by the integrator at boot through
//! `b.registry::<rf_admin_content::slots::ContentSlots>()`; every slot has a documented
//! WordPress-plain fallback used while it is empty.

use rf_core::{Ctx, Response, RfResult, Value};
use std::sync::Arc;

/// A complete screen renderer (called after `admin.php` and the entry script's checks).
pub type ScreenFn = Arc<dyn Fn(&Ctx) -> RfResult<Response> + Send + Sync>;
/// An Ajax handler.
pub type AjaxFn = Arc<dyn Fn(&Ctx) -> RfResult<()> + Send + Sync>;
/// `wp_setup_nav_menu_item( $menu_item )` on a post / term / menu item value.
pub type SetupNavMenuItemFn = Arc<dyn Fn(&Ctx, Value) -> Value + Send + Sync>;
/// `wp_widget_rss_output( $url, $args )` (echoes).
pub type RssOutputFn = Arc<dyn Fn(&Ctx, &str, &Value) + Send + Sync>;

/// Slots of rf-admin-content.
#[derive(Default, Clone)]
pub struct ContentSlots {
    /// `widgets.php` after its checks (`widgets-form-blocks.php` / `widgets-form.php`, rf-widgets).
    /// Fallback: the admin chrome with the "Widgets" heading only.
    pub widgets_screen: Option<ScreenFn>,
    /// `nav-menus.php` after its checks (the classic menus screen, rf-widgets).
    /// Fallback: the admin chrome with the "Menus" heading only.
    pub nav_menus_screen: Option<ScreenFn>,
    /// `wp_ajax_add_menu_item()` (rf-widgets: `wp_save_nav_menu_items()` +
    /// `Walker_Nav_Menu_Edit`), called after the nonce and capability checks. Fallback: `wp_die( 0 )`.
    pub add_menu_item: Option<AjaxFn>,
    /// `wp_setup_nav_menu_item()` (rf-widgets `nav_menu::wp_setup_nav_menu_item`), used by
    /// `menu-quick-search`. Fallback: a local port of the post / term branches.
    pub setup_nav_menu_item: Option<SetupNavMenuItemFn>,
    /// `wp_widget_rss_output()` (rf-widgets `widgets::rss`), used by `dashboard-widgets`.
    /// Fallback: the HTTP request only; a transport error prints PHP's "RSS Error"
    /// paragraph, a fetched feed prints the "feed is down" list.
    pub rss_output: Option<RssOutputFn>,
}
