//! Theme lookup and switching (theme.php): `wp_get_themes()`, `wp_get_theme()`,
//! `wp_clean_themes_cache()`, `switch_theme()`, `validate_current_theme()`,
//! `validate_theme_requirements()`, `check_theme_switched()`.

use crate::dirs::{get_raw_theme_root, get_stylesheet, search_theme_directories, theme_directories, wp_content_dir};
use crate::theme::WpTheme;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action};
use rf_core::options::{add_option, delete_option, get_option, update_option};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, RfResult, Value, WpError, json};
use std::collections::HashMap;
use std::rc::Rc;

/// `wp_get_themes()` arguments.
#[derive(Debug, Clone)]
pub struct GetThemesArgs {
    /// `errors`: `Some(true)` only themes with errors, `Some(false)` (default) only themes
    /// without errors, `None` all themes.
    pub errors: Option<bool>,
}

impl Default for GetThemesArgs {
    fn default() -> Self {
        GetThemesArgs { errors: Some(false) }
    }
}

/// `static $_themes` of `wp_get_themes()`.
#[derive(Default)]
struct ThemesStatic(HashMap<String, Rc<WpTheme>>);

/// `wp_get_themes( $args )`: stylesheet → theme (multisite `allowed` filtering is a no-op on
/// a single site).
pub fn wp_get_themes(ctx: &Ctx, args: &GetThemesArgs) -> IndexMap<String, Rc<WpTheme>> {
    let mut theme_directories_found = search_theme_directories(ctx, false);
    let dirs = theme_directories(ctx);
    if dirs.len() > 1 {
        // Make sure the active theme wins out, in case search_theme_directories() picks the wrong
        // one in the case of a conflict. (Normally, last registered theme root wins.)
        let current_theme = get_stylesheet(ctx);
        if theme_directories_found.contains_key(&current_theme) {
            let mut root = get_raw_theme_root(ctx, &current_theme, false).unwrap_or_default();
            if !dirs.contains(&root) {
                root = format!("{}{root}", wp_content_dir(ctx));
            }
            if let Some(t) = theme_directories_found.get_mut(&current_theme) {
                t.theme_root = root;
            }
        }
    }
    if theme_directories_found.is_empty() {
        return IndexMap::new();
    }
    let st = ctx.st::<ThemesStatic>();
    let mut themes: IndexMap<String, Rc<WpTheme>> = IndexMap::new();
    for (theme, data) in &theme_directories_found {
        let key = format!("{}/{theme}", data.theme_root);
        let existing = st.borrow().0.get(&key).cloned();
        let t = match existing {
            Some(t) => t,
            None => {
                let t = WpTheme::new(ctx, theme, &data.theme_root);
                st.borrow_mut().0.insert(key, t.clone());
                t
            }
        };
        themes.insert(theme.clone(), t);
    }
    if let Some(errors) = args.errors {
        themes.retain(|_, t| t.errors().is_some() == errors);
    }
    themes
}

/// `wp_get_theme( $stylesheet, $theme_root )`. Empty `stylesheet` = the active theme.
pub fn wp_get_theme(ctx: &Ctx, stylesheet: &str, theme_root: &str) -> Rc<WpTheme> {
    let stylesheet = if stylesheet.is_empty() { get_stylesheet(ctx) } else { stylesheet.to_string() };
    let theme_root = if theme_root.is_empty() {
        match get_raw_theme_root(ctx, &stylesheet, false) {
            None => format!("{}/themes", wp_content_dir(ctx)),
            Some(r) if !theme_directories(ctx).contains(&r) => format!("{}{r}", wp_content_dir(ctx)),
            Some(r) => r,
        }
    } else {
        theme_root.to_string()
    };
    WpTheme::new(ctx, &stylesheet, &theme_root)
}

/// `wp_clean_themes_cache( $clear_update_cache )`.
pub fn wp_clean_themes_cache(ctx: &Ctx, clear_update_cache: bool) {
    if clear_update_cache && ctx.app.has_db() {
        let _ = rf_core::options::delete_site_transient(ctx, "update_themes");
    }
    search_theme_directories(ctx, true);
    for theme in wp_get_themes(ctx, &GetThemesArgs { errors: None }).values() {
        theme.cache_delete(ctx);
    }
    ctx.st::<ThemesStatic>().borrow_mut().0.clear();
    crate::theme::flush_themes_cache(ctx);
}

/// `validate_theme_requirements( $stylesheet )`: `Ok(true)` when compatible (after the
/// `validate_theme_requirements` filter), `Err` with the incompatibility error.
pub fn validate_theme_requirements(ctx: &Ctx, stylesheet: &str) -> Result<bool, WpError> {
    let theme = wp_get_theme(ctx, stylesheet, "");
    let requires = theme.get_str(ctx, "RequiresWP");
    let requires_php = theme.get_str(ctx, "RequiresPHP");
    let compatible_wp = crate::util::is_wp_version_compatible(&requires);
    let compatible_php = crate::util::is_php_version_compatible(&requires_php);
    let name = to_php_string(&theme.display(ctx, "Name", true, true));
    let err = |code: &str, msg: &str| -> WpError { WpError::new(code, crate::sprintf::sprintf(&rf_l10n::_x(ctx, msg, "theme", "default"), &[&name])) };
    if !compatible_wp && !compatible_php {
        return Err(err("theme_wp_php_incompatible", "<strong>Error:</strong> Current WordPress and PHP versions do not meet minimum requirements for %s."));
    } else if !compatible_php {
        return Err(err("theme_php_incompatible", "<strong>Error:</strong> Current PHP version does not meet minimum requirements for %s."));
    } else if !compatible_wp {
        return Err(err("theme_wp_incompatible", "<strong>Error:</strong> Current WordPress version does not meet minimum requirements for %s."));
    }
    let v = apply_filters(ctx, "validate_theme_requirements", Value::Bool(true), &[json!(stylesheet)]);
    Ok(truthy(&v))
}

/// `switch_theme( $stylesheet )`. Fires `switch_theme` with `( $new_name, $new_theme,
/// $old_theme )` where the themes are passed as their stylesheet names. Halts with
/// `wp_die()` when the theme requirements are not met.
pub fn switch_theme(ctx: &Ctx, stylesheet: &str) -> RfResult<()> {
    if let Err(e) = validate_theme_requirements(ctx, stylesheet) {
        return Err(rf_auth::die::wp_die(ctx, e, "", rf_auth::die::DieArgs::default()));
    }
    // `$sidebars_widgets` (widgets subsystem slot).
    let slots = crate::slots::slots(ctx);
    if let Some(f) = &slots.sidebars_widgets {
        let sidebars = f(ctx);
        if sidebars.is_array() || sidebars.is_object() {
            crate::mods::set_theme_mod(ctx, "sidebars_widgets", json!({"time": ctx.time(), "data": sidebars}))?;
        }
    }
    let nav_menu_locations = crate::mods::get_theme_mod(ctx, "nav_menu_locations", Value::Bool(false));
    update_option(ctx, "theme_switch_menu_locations", nav_menu_locations.clone(), Some(true))?;

    let old_theme = wp_get_theme(ctx, "", "");
    let new_theme = wp_get_theme(ctx, stylesheet, "");
    let template = new_theme.get_template().to_string();

    update_option(ctx, "template", json!(template), None)?;
    update_option(ctx, "stylesheet", json!(stylesheet), None)?;

    if theme_directories(ctx).len() > 1 {
        update_option(ctx, "template_root", json!(get_raw_theme_root(ctx, &template, true).map(Value::String).unwrap_or(Value::Bool(false))), None)?;
        update_option(ctx, "stylesheet_root", json!(get_raw_theme_root(ctx, stylesheet, true).map(Value::String).unwrap_or(Value::Bool(false))), None)?;
    } else {
        delete_option(ctx, "template_root")?;
        delete_option(ctx, "stylesheet_root")?;
    }

    let new_name = new_theme.get(ctx, "Name");
    update_option(ctx, "current_theme", new_name.clone(), None)?;

    // Migrate from the old mods_{name} option to theme_mods_{slug}.
    if ctx.is_admin() && get_option(ctx, &format!("theme_mods_{stylesheet}")) == Value::Bool(false) {
        // `(array) get_option( 'mods_' . $new_name )`: `false` becomes `array( false )`.
        let mut default_theme_mods = match get_option(ctx, &format!("mods_{}", to_php_string(&new_name))) {
            v @ (Value::Object(_) | Value::Array(_)) => v,
            Value::Null => Value::Array(Vec::new()),
            other => Value::Array(vec![other]),
        };
        if truthy(&nav_menu_locations) && !default_theme_mods.get("nav_menu_locations").is_some_and(truthy) {
            let mut m = match default_theme_mods {
                Value::Object(m) => m,
                Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
                _ => rf_core::Map::new(),
            };
            m.insert("nav_menu_locations".into(), nav_menu_locations.clone());
            default_theme_mods = Value::Object(m);
        }
        let v = default_theme_mods;
        add_option(ctx, &format!("theme_mods_{stylesheet}"), v, None)?;
    }

    // Stores classic sidebars for later use by block themes.
    if new_theme.is_block_theme(ctx) {
        let sidebars = match &slots.registered_sidebars {
            Some(f) => f(ctx),
            None => Value::Array(Vec::new()),
        };
        crate::mods::set_theme_mod(ctx, "wp_classic_sidebars", sidebars)?;
    }

    update_option(ctx, "theme_switched", json!(old_theme.get_stylesheet()), None)?;

    // Reset template globals when switching themes outside of a switched blog context.
    crate::dirs::wp_set_template_globals(ctx);

    // Clear pattern caches.
    new_theme.delete_pattern_cache(ctx);
    old_theme.delete_pattern_cache(ctx);

    // Set autoload=no for the old theme, autoload=yes for the switched theme.
    let mut autoload = vec![(format!("theme_mods_{stylesheet}"), true)];
    let old_key = format!("theme_mods_{}", old_theme.get_stylesheet());
    if old_key != autoload[0].0 {
        autoload.push((old_key, false));
    } else {
        autoload[0].1 = false;
    }
    rf_schema::upgrade::wp_set_option_autoload_values(ctx, &autoload)?;
    rf_core::options::flush_options_cache(ctx);

    // The theme environment of rf-themejson follows the new theme.
    crate::supports::sync_theme_env(ctx);

    do_action(
        ctx,
        "switch_theme",
        &[new_name, json!(new_theme.get_stylesheet()), json!(old_theme.get_stylesheet())],
    );
    Ok(())
}

/// `validate_current_theme()`: switches to the default theme when the active theme is broken.
pub fn validate_current_theme(ctx: &Ctx) -> RfResult<bool> {
    if ctx.installing() || !apply_filters_bool(ctx, "validate_current_theme", true, &[]) {
        return Ok(true);
    }
    let template_dir = crate::dirs::get_template_directory(ctx);
    let has_index = crate::util::file_exists(&format!("{template_dir}/templates/index.html"))
        || crate::util::file_exists(&format!("{template_dir}/block-templates/index.html"))
        || crate::util::file_exists(&format!("{template_dir}/index.php"));
    let ok = if !has_index || !crate::util::file_exists(&format!("{template_dir}/style.css")) {
        false
    } else {
        !(crate::dirs::get_stylesheet_directory(ctx) != template_dir && !crate::util::file_exists(&format!("{}/style.css", crate::dirs::get_stylesheet_directory(ctx))))
    };
    if ok {
        return Ok(true);
    }
    let default_theme = wp_default_theme(ctx);
    let default = wp_get_theme(ctx, &default_theme, "");
    if default.exists() {
        switch_theme(ctx, &default_theme)?;
        return Ok(false);
    }
    match crate::theme::get_core_default_theme(ctx) {
        None => Ok(true),
        Some(d) if get_stylesheet(ctx) == d.get_stylesheet() => Ok(true),
        Some(d) => {
            switch_theme(ctx, d.get_stylesheet())?;
            Ok(false)
        }
    }
}

/// `WP_DEFAULT_THEME` (default `twentytwentyfive`).
pub fn wp_default_theme(ctx: &Ctx) -> String {
    ctx.cfg().constant("WP_DEFAULT_THEME").unwrap_or("twentytwentyfive").to_string()
}

/// `check_theme_switched()` (on `init`, priority 99): fires `after_switch_theme` and
/// flushes the rewrite rules after a theme switch. The action receives the old theme's
/// name (or stylesheet) and the old theme's stylesheet.
pub fn check_theme_switched(ctx: &Ctx) {
    let stylesheet = get_option(ctx, "theme_switched");
    if !truthy(&stylesheet) {
        return;
    }
    let stylesheet = to_php_string(&stylesheet);
    let old_theme = wp_get_theme(ctx, &stylesheet, "");
    // Prevent widget & menu mapping from running since Customizer already called it up front.
    if truthy(&get_option(ctx, "theme_switched_via_customizer")) {
        rf_core::hooks::remove_filter(ctx, "after_switch_theme", "_wp_menus_changed", None);
        rf_core::hooks::remove_filter(ctx, "after_switch_theme", "_wp_sidebars_changed", None);
        let _ = update_option(ctx, "theme_switched_via_customizer", Value::Bool(false), None);
    }
    if old_theme.exists() {
        do_action(ctx, "after_switch_theme", &[old_theme.get(ctx, "Name"), json!(old_theme.get_stylesheet())]);
    } else {
        do_action(ctx, "after_switch_theme", &[json!(stylesheet), json!(old_theme.get_stylesheet())]);
    }
    crate::slots::flush_rewrite_rules(ctx);
    let _ = update_option(ctx, "theme_switched", Value::Bool(false), None);
}
