//! The classic-menu part of `WP_Navigation_Fallback` (`get_fallback_classic_menu()`) and
//! `WP_Classic_To_Block_Menu_Converter::convert()`.
//!
//! Classic menus (nav-menu.php: `wp_get_nav_menu_items()`, `wp_setup_nav_menu_item()`,
//! `_wp_menu_item_classes_by_context()`) are not part of this crate. The conversion goes
//! through the [`crate::slots::SiteBlockSlots::classic_menu_to_blocks`] slot; without it,
//! sites that have classic menus fall through to the default (Page List) fallback (logged),
//! exactly like WordPress when no classic menu exists.

use crate::slots::slots;
use rf_core::{Ctx, Value, json};

/// A classic menu (`WP_Term` of the `nav_menu` taxonomy).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassicMenu {
    pub term_id: u64,
    pub name: String,
    pub slug: String,
}

impl ClassicMenu {
    fn of(t: &rf_models::Term) -> Self {
        ClassicMenu { term_id: t.term_id, name: t.name.clone(), slug: t.slug.clone() }
    }

    /// A (filtered) `WP_Term` value; anything that is not an object is not a menu.
    fn from_value(v: &Value) -> Option<Self> {
        let m = v.as_object()?;
        let get = |k: &str| m.get(k).map(rf_core::php::to_php_string).unwrap_or_default();
        Some(ClassicMenu {
            term_id: rf_core::php::value_intval(m.get("term_id").unwrap_or(&Value::Null)).max(0) as u64,
            name: get("name"),
            slug: get("slug"),
        })
    }
}

/// `wp_get_nav_menus()` (ordered by name), filtered by `wp_get_nav_menus`.
pub fn wp_get_nav_menus(ctx: &Ctx) -> Vec<ClassicMenu> {
    let args = json!({"taxonomy": "nav_menu", "hide_empty": false, "orderby": "name"});
    let terms = match rf_models::terms::query::get_terms(ctx, &args) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    };
    if !rf_core::hooks::has_filter(ctx, "wp_get_nav_menus") {
        return terms.iter().map(ClassicMenu::of).collect();
    }
    let v = Value::Array(terms.iter().map(rf_models::terms::term_to_value).collect());
    let v = rf_core::hooks::apply_filters(ctx, "wp_get_nav_menus", v, &[args]);
    rf_blocks::php_json::php_values(&v).into_iter().filter_map(ClassicMenu::from_value).collect()
}

/// `get_nav_menu_locations()`.
pub fn get_nav_menu_locations(ctx: &Ctx) -> Value {
    let locations = rf_theme::get_theme_mod(ctx, "nav_menu_locations", Value::Null);
    if locations.is_object() { locations } else { json!({}) }
}

/// `wp_get_nav_menu_object( $menu )` for a scalar `$menu` (term ID, slug or name), filtered
/// by `wp_get_nav_menu_object`.
pub fn wp_get_nav_menu_object(ctx: &Ctx, menu: &Value) -> Option<ClassicMenu> {
    let mut menu_obj = None;
    if rf_core::php::truthy(menu) {
        let id = rf_core::php::value_intval(menu);
        if id > 0 {
            menu_obj = rf_models::terms::get_term(ctx, id as u64, "nav_menu").ok().flatten();
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "slug", menu, "nav_menu").ok().flatten();
        }
        if menu_obj.is_none() {
            menu_obj = rf_models::terms::get_term_by(ctx, "name", menu, "nav_menu").ok().flatten();
        }
    }
    if !rf_core::hooks::has_filter(ctx, "wp_get_nav_menu_object") {
        return menu_obj.as_ref().map(ClassicMenu::of);
    }
    let v = menu_obj.as_ref().map(rf_models::terms::term_to_value).unwrap_or(Value::Bool(false));
    let v = rf_core::hooks::apply_filters(ctx, "wp_get_nav_menu_object", v, std::slice::from_ref(menu));
    ClassicMenu::from_value(&v)
}

/// `WP_Navigation_Fallback::get_fallback_classic_menu()`.
pub fn get_fallback_classic_menu(ctx: &Ctx) -> Option<ClassicMenu> {
    let classic_nav_menus = wp_get_nav_menus(ctx);
    if classic_nav_menus.is_empty() {
        return None;
    }
    // get_nav_menu_at_primary_location()
    let locations = get_nav_menu_locations(ctx);
    if let Some(primary) = locations.get("primary").filter(|v| !v.is_null())
        && let Some(menu) = wp_get_nav_menu_object(ctx, primary)
    {
        return Some(menu);
    }
    // get_nav_menu_with_primary_slug()
    if let Some(m) = classic_nav_menus.iter().find(|m| m.slug == "primary") {
        return Some(m.clone());
    }
    // get_most_recently_created_nav_menu()
    classic_nav_menus.into_iter().max_by_key(|m| m.term_id)
}

/// `WP_Classic_To_Block_Menu_Converter::convert( $menu )` — the serialized blocks.
/// `None` when the conversion is unavailable or failed (a `WP_Error` in PHP).
pub fn convert(ctx: &Ctx, menu: &ClassicMenu) -> Option<String> {
    match slots(ctx).and_then(|s| s.classic_menu_to_blocks.clone()) {
        Some(f) => f(ctx, menu.term_id),
        None => {
            tracing::warn!(
                "rf-blocklib-site: classic menu \"{}\" cannot be converted for the Navigation fallback (SiteBlockSlots::classic_menu_to_blocks is not wired)",
                menu.slug
            );
            None
        }
    }
}
