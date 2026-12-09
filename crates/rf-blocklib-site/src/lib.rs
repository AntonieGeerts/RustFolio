//! # rf-blocklib-site — the site / navigation family of dynamic core blocks
//!
//! Wave 3. Ports the server-side parts of these core blocks
//! (`wp-includes/blocks/*.php`), byte-compatible with WordPress 7.1.5:
//!
//! | block | module | PHP |
//! |---|---|---|
//! | `core/navigation` | [`navigation`] | navigation.php (`WP_Navigation_Block_Renderer`, fallback, overlay, directives) + class-wp-navigation-fallback.php |
//! | `core/navigation-link`, `core/navigation-submenu` | [`navigation_link`] | navigation-link.php, navigation-submenu.php, navigation-link/shared/*.php |
//! | `core/navigation-overlay-close` | [`overlay_close`] | navigation-overlay-close.php |
//! | `core/page-list` (`core/page-list-item` is editor-only) | [`page_list`] | page-list.php |
//! | `core/home-link` | [`home_link`] | home-link.php |
//! | `core/site-logo`, `core/site-title`, `core/site-tagline` | [`site`] | site-logo.php (+ `site_logo` ⇄ `custom_logo` sync), site-title.php, site-tagline.php |
//! | `core/social-link` (`core/social-links` is static) | [`social_link`] | social-link.php (all 49 service icons in [`social_services`]) |
//! | `core/loginout` | [`loginout`] | loginout.php + `wp_loginout()` / `wp_login_form()` |
//! | `core/search` | [`search`] | search.php |
//! | `core/template-part` | [`template_part`] | template-part.php (render + area/instance variations) |
//! | `core/pattern` | [`pattern`] | pattern.php |
//! | `core/block` | [`synced_block`] | block.php |
//! | `core/breadcrumbs` | [`breadcrumbs`] | breadcrumbs.php |
//!
//! PHP `static` variables (navigation `$has_submenus` / `$seen_menu_names`, template-part
//! `$seen_ids`, pattern / block `$seen_refs`) are per-request state (`ctx.st::<T>()`).
//! View script modules are queued with `rf_blocks::assets::enqueue_block_script_module`.
//!
//! ## Public API
//!
//! * [`register`] — installs every render callback, the template-part variation callback
//!   and all hooks below.
//! * Every ported PHP function under its WordPress name in its module (e.g.
//!   [`navigation::render_block_core_navigation`],
//!   [`navigation::block_core_navigation_get_fallback_blocks`],
//!   [`social_link::block_core_social_link_get_icon`], [`loginout::wp_login_form`],
//!   [`template_part::build_template_part_block_variations`] ...).
//! * [`slots::SiteBlockSlots`], [`slots::slots_mut`], [`slots::slots`] — the integration slot
//!   registry (see "Wiring").
//! * [`render_callbacks`] — `(block name, render callback)` pairs (also usable without
//!   [`register`]).
//! * Helpers other crates may reuse: [`loginout::wp_loginout`], [`loginout::wp_login_form`],
//!   [`content_filters::_wp_apply_block_content_filters`], [`util::get_post_php`]
//!   (`get_post( $mixed )` with PHP semantics), [`classic_menus::get_fallback_classic_menu`].
//!
//! Hooks installed (WordPress names, ids and priorities):
//!
//! * `render_block` @11 `block_core_navigation_add_support_classes_to_container`,
//!   `render_block_data` @10 `block_core_navigation_typographic_presets_backcompatibility`.
//! * `get_block_type_variations` @10 `block_core_navigation_link_filter_variations`.
//! * Filters applied (WordPress names and arguments): `block_core_navigation_listable_blocks`,
//!   `block_core_navigation_render_inner_blocks` (a list of parsed blocks instead of a
//!   `WP_Block_List`), `block_core_navigation_render_fallback`,
//!   `wp_navigation_should_create_fallback`, `wp_get_nav_menus`, `wp_get_nav_menu_object`,
//!   `render_block_core_navigation_link_allowed_post_status`,
//!   `block_core_social_link_get_services`, `block_core_breadcrumbs_items`,
//!   `block_core_breadcrumbs_post_type_settings`, `post_type_archive_title`, `loginout`,
//!   `login_form_defaults` / `login_form_top` / `login_form_middle` / `login_form_bottom`;
//!   actions `render_block_core_template_part_post` / `_file` / `_none`.
//! * site-logo: `rest_api_init` @10 `register_block_core_site_logo_setting` /
//!   `register_block_core_site_icon_setting`, `theme_mod_custom_logo` @10
//!   `_override_custom_logo_theme_mod`, `pre_set_theme_mod_custom_logo` @10
//!   `_sync_custom_logo_to_site_logo`, `setup_theme` @11
//!   `_delete_site_logo_on_remove_custom_logo_on_setup_theme` (adds the per-theme
//!   `update_option_theme_mods_{$theme}` / `delete_option_theme_mods_{$theme}` actions),
//!   `delete_option_site_logo` @10 `_delete_custom_logo_on_remove_site_logo`.
//!
//! ## Wiring
//!
//! **`register` ordering.** Call [`register`] *after* the wave-1/2 crates have registered
//! (rf-blocks' registry, rf-theme, rf-supports, rf-media) and *before* `rf_blocks::init`
//! seals the block-type registry — exactly where `rustfolio::boot::register_all_with`
//! calls extra registrars. `attach_render_callback` works before or after the block types
//! are registered from block.json, so the order relative to other wave-3 crates does not
//! matter. Note: `rustfolio`'s glue (`install_block_library_settings`) also registers
//! `register_block_core_site_logo_setting` and `register_block_core_site_icon_setting` on
//! `rest_api_init`; both use the same hook ids and priority, so whichever registers last
//! replaces the other (no duplicate setting registration). The integrator may drop the
//! glue copy.
//!
//! **Slots exposed** ([`slots::SiteBlockSlots`], App registry, get-or-create with
//! [`slots::slots_mut`]):
//!
//! * `classic_menu_to_blocks: Option<Arc<dyn Fn(&Ctx, u64 /* nav_menu term id */) ->
//!   Option<String> + Send + Sync>>` — `WP_Classic_To_Block_Menu_Converter::convert(
//!   wp_get_nav_menu_object( $id ) )` (`None` = `WP_Error` / no blocks). Needs the
//!   nav-menu.php port, which lives in no wave-1/2 crate; rf-widgets'
//!   `rf_widgets::nav_menu::classic_menu_to_blocks` has exactly this signature:
//!   `slots_mut(b).classic_menu_to_blocks = Some(Arc::new(rf_widgets::nav_menu::classic_menu_to_blocks))`.
//!   The menu *selection* (`primary` location → `primary` slug → most recently created,
//!   with the `wp_get_nav_menus` / `wp_get_nav_menu_object` filters) and the creation of the
//!   `wp_navigation` post are done here ([`classic_menus`]). **Fallback (WordPress-plain):**
//!   `None`; the navigation fallback then behaves as on a site without classic menus (most
//!   recent `wp_navigation` post, else a new default Page List menu). A warning is logged
//!   when a classic menu exists but the slot is not wired.
//!
//! **Slots consumed:** none from other wave-3 crates. Everything else comes from wave-1/2
//! crates directly (rf-media for `wp_filter_content_tags` / `autoembed` /
//! `run_shortcode`, rf-query for conditionals / `WP_Query` / links, rf-rewrite for archive
//! and pagination links, rf-theme for templates / theme mods, rf-supports for colors).

pub mod breadcrumbs;
pub mod classic_menus;
pub mod content_filters;
pub mod home_link;
pub mod loginout;
pub mod navigation;
pub mod navigation_link;
pub mod overlay_close;
pub mod page_list;
pub mod pattern;
pub mod search;
pub mod site;
pub mod slots;
pub mod social_link;
pub mod social_services;
pub mod synced_block;
pub mod template_part;
pub mod util;

#[cfg(test)]
mod unit_tests;

use rf_blocks::{RenderCallback, attach_render_callback, attach_variation_callback};
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

fn cb(f: fn(&Ctx, &Value, &str, &rf_blocks::Block) -> String) -> RenderCallback {
    Arc::new(f)
}

/// The render callbacks of this crate, by block name.
pub fn render_callbacks() -> Vec<(&'static str, RenderCallback)> {
    vec![
        ("core/navigation", cb(navigation::render_block_core_navigation)),
        ("core/navigation-link", cb(navigation_link::render_block_core_navigation_link)),
        ("core/navigation-submenu", cb(navigation_link::render_block_core_navigation_submenu)),
        ("core/navigation-overlay-close", cb(overlay_close::render_block_core_navigation_overlay_close)),
        ("core/page-list", cb(page_list::render_block_core_page_list)),
        ("core/home-link", cb(home_link::render_block_core_home_link)),
        ("core/site-logo", cb(site::render_block_core_site_logo)),
        ("core/site-title", cb(site::render_block_core_site_title)),
        ("core/site-tagline", cb(site::render_block_core_site_tagline)),
        ("core/social-link", cb(social_link::render_block_core_social_link)),
        ("core/loginout", cb(loginout::render_block_core_loginout)),
        ("core/search", cb(search::render_block_core_search)),
        ("core/template-part", cb(template_part::render_block_core_template_part)),
        ("core/pattern", cb(pattern::render_block_core_pattern)),
        ("core/block", cb(synced_block::render_block_core_block)),
        ("core/breadcrumbs", cb(breadcrumbs::render_block_core_breadcrumbs)),
    ]
}

/// Marker making [`register`] idempotent (the full app registers this crate, and tests add it
/// again through `rustfolio::boot::register_all_with`).
#[derive(Default)]
struct Registered(bool);

/// Installs the render callbacks, the `core/template-part` variation callback and the
/// hooks of this crate. See "Wiring" for the ordering constraints (after the wave-1/2
/// crates, before `rf_blocks::init`).
pub fn register(b: &mut AppBuilder) {
    if std::mem::replace(&mut b.registry::<Registered>().0, true) {
        return;
    }
    for (name, f) in render_callbacks() {
        attach_render_callback(b, name, f);
    }
    attach_variation_callback(b, "core/template-part", Arc::new(template_part::build_template_part_block_variations));
    slots::slots_mut(b);
    site::register_hooks(b);
    navigation::register_hooks(b);
    navigation_link::register_hooks(b);
}
