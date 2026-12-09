//! Integration slots (App registry) — see the crate docs, "Wiring".

use rf_core::{AppBuilder, Ctx};
use std::sync::Arc;

/// `(ctx, nav_menu_term_id) -> serialized blocks` —
/// `WP_Classic_To_Block_Menu_Converter::convert( wp_get_nav_menu_object( $id ) )`.
/// `None` means "no blocks" (the converter's `WP_Error` / empty-menu cases).
pub type ClassicMenuToBlocksFn = Arc<dyn Fn(&Ctx, u64) -> Option<String> + Send + Sync>;

/// Optional implementations provided by other (wave-3) crates.
#[derive(Clone, Default)]
pub struct SiteBlockSlots {
    /// Classic menu → block markup conversion (needs `wp_get_nav_menu_items()` /
    /// `wp_get_nav_menu_items` filter / `_wp_menu_item_classes_by_context`, i.e. the
    /// nav-menu.php port). Fallback: `None` — the navigation fallback then skips the classic
    /// menu and proceeds to the most recent `wp_navigation` post / the default fallback,
    /// which is exactly what WordPress does on a site without classic menus.
    pub classic_menu_to_blocks: Option<ClassicMenuToBlocksFn>,
}

/// Get-or-create the slots on the builder.
pub fn slots_mut(b: &mut AppBuilder) -> &mut SiteBlockSlots {
    b.registry::<SiteBlockSlots>()
}

/// The installed slots (if any).
pub fn slots(ctx: &Ctx) -> Option<&SiteBlockSlots> {
    ctx.reg::<SiteBlockSlots>()
}
