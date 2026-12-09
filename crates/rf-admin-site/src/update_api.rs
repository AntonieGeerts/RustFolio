//! `wp-admin/includes/update.php` helpers and the offline half of `wp-includes/update.php`
//! (`wp_version_check()`, `wp_update_plugins()`, `wp_update_themes()` up to their HTTP
//! request, which never succeeds in RustFolio: no WordPress.org API access).

use crate::util::*;
use rf_core::hooks::apply_filters;
use rf_core::options::{get_site_transient, set_site_transient};
use rf_core::{Ctx, RfResult, Value, json};

/// `WP_Automatic_Updater::is_disabled()`.
pub fn automatic_updater_is_disabled(ctx: &Ctx) -> bool {
    if !rf_models::capabilities::wp_is_file_mod_allowed(ctx, "automatic_updater") {
        return true;
    }
    if ctx.installing() {
        return true;
    }
    let disabled = ctx.constant_bool("AUTOMATIC_UPDATER_DISABLED", false);
    rf_core::php::truthy(&apply_filters(ctx, "automatic_updater_disabled", json!(disabled), &[]))
}

/// `wp_get_auto_update_message()`.
pub fn wp_get_auto_update_message(ctx: &Ctx) -> String {
    match rf_core::cron::wp_next_scheduled(ctx, "wp_version_check", &json!([])).ok().flatten() {
        None => __(ctx, "Automatic update not scheduled. There may be a problem with WP-Cron."),
        Some(next) => {
            let diff = rf_l10n::number::human_time_diff(ctx, next, None);
            if ctx.time() - next > 0 {
                sprintf(&__(ctx, "Automatic update overdue by %s. There may be a problem with WP-Cron."), &[&diff])
            } else {
                sprintf(&__(ctx, "Automatic update scheduled in %s."), &[&diff])
            }
        }
    }
}

/// `wp_print_request_filesystem_credentials_modal()`: RustFolio writes files directly
/// (`get_filesystem_method()` = `direct`), so no credentials modal is printed.
pub fn wp_print_request_filesystem_credentials_modal(_ctx: &Ctx) {}

/// `wp_print_admin_notice_templates()`.
pub fn wp_print_admin_notice_templates(ctx: &Ctx) {
    e(ctx, "\t<script id=\"tmpl-wp-updates-admin-notice\" type=\"text/html\">\n\t\t<div <# if ( data.id ) { #>id=\"{{ data.id }}\"<# } #> class=\"notice {{ data.className }}\"><p>{{{ data.message }}}</p></div>\n\t</script>\n\t<script id=\"tmpl-wp-bulk-updates-admin-notice\" type=\"text/html\">\n\t\t<div id=\"{{ data.id }}\" class=\"{{ data.className }} notice <# if ( data.errorMessage ) { #>notice-error<# } else { #>notice-success<# } #>\">\n\t\t\t<p>\n\t\t\t\t<# if ( data.successMessage ) { #>\n\t\t\t\t\t{{{ data.successMessage }}}\n\t\t\t\t<# } #>\n\t\t\t\t<# if ( data.errorMessage ) { #>\n\t\t\t\t\t<button class=\"button-link bulk-action-errors-collapsed\" aria-expanded=\"false\">\n\t\t\t\t\t\t{{{ data.errorMessage }}}\n\t\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Show more details"));
    e(ctx, "\t\t\t\t\t\t</span>\n\t\t\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t</button>\n\t\t\t\t<# } #>\n\t\t\t</p>\n\t\t\t<# if ( data.errorMessages ) { #>\n\t\t\t\t<ul class=\"bulk-action-errors hidden\">\n\t\t\t\t\t<# _.each( data.errorMessages, function( errorMessage ) { #>\n\t\t\t\t\t\t<li>{{ errorMessage }}</li>\n\t\t\t\t\t<# } ); #>\n\t\t\t\t</ul>\n\t\t\t<# } #>\n\t\t</div>\n\t</script>\n\t");
}

/// `wp_print_update_row_templates()`.
pub fn wp_print_update_row_templates(ctx: &Ctx) {
    e(ctx, "\t<script id=\"tmpl-item-update-row\" type=\"text/template\">\n\t\t<tr class=\"plugin-update-tr update\" id=\"{{ data.slug }}-update\" data-slug=\"{{ data.slug }}\" <# if ( data.plugin ) { #>data-plugin=\"{{ data.plugin }}\"<# } #>>\n\t\t\t<td colspan=\"{{ data.colspan }}\" class=\"plugin-update colspanchange\">\n\t\t\t\t{{{ data.content }}}\n\t\t\t</td>\n\t\t</tr>\n\t</script>\n\t<script id=\"tmpl-item-deleted-row\" type=\"text/template\">\n\t\t<tr class=\"plugin-deleted-tr inactive deleted\" id=\"{{ data.slug }}-deleted\" data-slug=\"{{ data.slug }}\" <# if ( data.plugin ) { #>data-plugin=\"{{ data.plugin }}\"<# } #>>\n\t\t\t<td colspan=\"{{ data.colspan }}\" class=\"plugin-update colspanchange\">\n\t\t\t\t<# if ( data.plugin ) { #>\n\t\t\t\t\t");
    printf(ctx, &_x(ctx, "%s was successfully deleted.", "plugin"), &["<strong>{{{ data.name }}}</strong>"]);
    e(ctx, "\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    printf(ctx, &_x(ctx, "%s was successfully deleted.", "theme"), &["<strong>{{{ data.name }}}</strong>"]);
    e(ctx, "\t\t\t\t<# } #>\n\t\t\t</td>\n\t\t</tr>\n\t</script>\n\t");
}

/// Mark `v` (and the listed nested members) as PHP `stdClass` objects so they serialize
/// back as `O:8:"stdClass"` (rf-core unserializes `stdClass` into plain maps).
fn std_class(v: &mut Value) {
    if let Value::Object(m) = v
        && !m.contains_key("__class")
    {
        m.insert("__class".into(), json!("stdClass"));
    }
}

/// Re-mark the objects of an update transient (`update_core` / `update_plugins` /
/// `update_themes`) as `stdClass` before saving it.
pub fn restore_update_transient_classes(name: &str, v: &mut Value) {
    std_class(v);
    match name {
        "update_core" => {
            if let Some(Value::Array(ups)) = v.get_mut("updates") {
                for u in ups {
                    std_class(u);
                    if let Some(p) = u.get_mut("packages") {
                        std_class(p);
                    }
                }
            }
        }
        "update_plugins" => {
            for key in ["response", "no_update"] {
                if let Some(Value::Object(m)) = v.get_mut(key) {
                    for (_, item) in m.iter_mut() {
                        std_class(item);
                        if let Some(c) = item.get_mut("compatibility") {
                            std_class(c);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn last_checked(v: &Value) -> Option<i64> {
    v.get("last_checked").map(rf_core::php::value_intval)
}

/// Save an update transient (with its `stdClass` markers).
fn save(ctx: &Ctx, name: &str, mut v: Value) -> RfResult<()> {
    restore_update_transient_classes(name, &mut v);
    set_site_transient(ctx, name, v, 0)?;
    Ok(())
}

/// `wp_version_check()` up to the API request (which fails offline).
pub fn wp_version_check(ctx: &Ctx, force_check: bool) -> RfResult<()> {
    if ctx.installing() {
        return Ok(());
    }
    let mut current = get_site_transient(ctx, "update_core");
    if current.is_object() && current.get("version_checked").map(vs).as_deref() != Some(wp_version()) {
        current = Value::Bool(false);
    }
    if !current.is_object() {
        current = json!({"updates": [], "version_checked": wp_version()});
    }
    let time_not_changed = last_checked(&current).is_some_and(|t| 60 > ctx.time() - t);
    if !force_check && time_not_changed {
        return Ok(());
    }
    let _locale = apply_filters(ctx, "core_version_check_locale", json!(rf_l10n::l10n::get_locale(ctx)), &[]);
    current["last_checked"] = json!(ctx.time());
    save(ctx, "update_core", current)
}

/// `wp_update_plugins()` up to the API request (which fails offline). `hook` is
/// `current_filter()`.
pub fn wp_update_plugins(ctx: &Ctx, hook: &str) -> RfResult<()> {
    if ctx.installing() {
        return Ok(());
    }
    let plugins = crate::plugin_api::get_plugins(ctx, "");
    let mut current = get_site_transient(ctx, "update_plugins");
    if !current.is_object() {
        current = json!({});
    }
    let timeout = match hook {
        "upgrader_process_complete" => 0,
        "load-update-core.php" => 60,
        "load-plugins.php" | "load-update.php" => 3600,
        _ => {
            if ctx.env().doing_cron {
                2 * 3600
            } else {
                12 * 3600
            }
        }
    };
    let time_not_changed = last_checked(&current).is_some_and(|t| timeout > ctx.time() - t);
    if time_not_changed {
        let mut changed = false;
        for (file, p) in &plugins {
            let checked = current.get("checked").and_then(|c| c.get(file)).map(vs);
            if checked.as_deref() != Some(crate::plugin_api::ds(p, "Version").as_str()) {
                changed = true;
            }
        }
        if let Some(Value::Object(r)) = current.get("response")
            && r.keys().any(|k| !plugins.contains_key(k))
        {
            changed = true;
        }
        if !changed {
            return Ok(());
        }
    }
    current["last_checked"] = json!(ctx.time());
    save(ctx, "update_plugins", current)
}

/// `wp_update_themes()` up to the API request (which fails offline).
pub fn wp_update_themes(ctx: &Ctx, hook: &str) -> RfResult<()> {
    if ctx.installing() {
        return Ok(());
    }
    let themes = rf_theme::themes::wp_get_themes(ctx, &Default::default());
    let mut last = get_site_transient(ctx, "update_themes");
    if !last.is_object() {
        last = json!({});
    }
    let timeout = match hook {
        "upgrader_process_complete" => 0,
        "load-update-core.php" => 60,
        "load-themes.php" | "load-update.php" => 3600,
        _ => {
            if ctx.env().doing_cron {
                2 * 3600
            } else {
                12 * 3600
            }
        }
    };
    let time_not_changed = last_checked(&last).is_some_and(|t| timeout > ctx.time() - t);
    if time_not_changed {
        let mut changed = false;
        for t in themes.values() {
            let slug = t.get_stylesheet().to_string();
            let checked = last.get("checked").and_then(|c| c.get(&slug)).map(vs);
            if checked != Some(vs(&t.get(ctx, "Version"))) {
                changed = true;
            }
        }
        if let Some(Value::Object(r)) = last.get("response")
            && r.keys().any(|k| !themes.contains_key(k))
        {
            changed = true;
        }
        if !changed {
            return Ok(());
        }
    }
    last["last_checked"] = json!(ctx.time());
    save(ctx, "update_themes", last)
}

/// `_maybe_update_core()`.
pub fn _maybe_update_core(ctx: &Ctx) -> RfResult<()> {
    let current = get_site_transient(ctx, "update_core");
    if let (Some(t), Some(v)) = (last_checked(&current), current.get("version_checked"))
        && 12 * 3600 > ctx.time() - t
        && vs(v) == wp_version()
    {
        return Ok(());
    }
    wp_version_check(ctx, false)
}

/// `_maybe_update_plugins()`.
pub fn _maybe_update_plugins(ctx: &Ctx) -> RfResult<()> {
    let current = get_site_transient(ctx, "update_plugins");
    if last_checked(&current).is_some_and(|t| 12 * 3600 > ctx.time() - t) {
        return Ok(());
    }
    wp_update_plugins(ctx, "admin_init")
}

/// `_maybe_update_themes()`.
pub fn _maybe_update_themes(ctx: &Ctx) -> RfResult<()> {
    let current = get_site_transient(ctx, "update_themes");
    if last_checked(&current).is_some_and(|t| 12 * 3600 > ctx.time() - t) {
        return Ok(());
    }
    wp_update_themes(ctx, "admin_init")
}

/// The update-check hooks of `wp-includes/update.php` (admin side).
/// Whether wp-includes/update.php attached its hooks: it returns early for Ajax requests
/// (`wp_doing_ajax()`; single site, so always the main site). The hooks below are registered
/// at boot and skip themselves on Ajax requests; `has_filter( 'wp_version_check',
/// 'wp_version_check' )` is this plus the registration.
pub fn update_hooks_attached(ctx: &Ctx) -> bool {
    !ctx.constant_bool("DOING_AJAX", false)
}

pub fn register_hooks(h: &mut rf_core::hooks::Hooks) {
    h.add_action("admin_init", "_maybe_update_core", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = _maybe_update_core(ctx);
    });
    for hook in ["load-plugins.php", "load-update.php", "load-update-core.php"] {
        h.add_action(hook, "wp_update_plugins", 10, move |ctx, _| {
            if !update_hooks_attached(ctx) {
                return;
            }
            let _ = wp_update_plugins(ctx, hook);
        });
    }
    h.add_action("admin_init", "_maybe_update_plugins", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = _maybe_update_plugins(ctx);
    });
    for hook in ["load-themes.php", "load-update.php", "load-update-core.php"] {
        h.add_action(hook, "wp_update_themes", 10, move |ctx, _| {
            if !update_hooks_attached(ctx) {
                return;
            }
            let _ = wp_update_themes(ctx, hook);
        });
    }
    h.add_action("admin_init", "_maybe_update_themes", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = _maybe_update_themes(ctx);
    });
    // The cron events (`add_action( 'wp_version_check', 'wp_version_check' )` …); Site Health
    // checks that `wp_version_check()` is attached.
    h.add_action("wp_version_check", "wp_version_check", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_version_check(ctx, false);
    });
    h.add_action("wp_update_plugins", "wp_update_plugins", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_update_plugins(ctx, "wp_update_plugins");
    });
    h.add_action("wp_update_themes", "wp_update_themes", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_update_themes(ctx, "wp_update_themes");
    });
    h.add_action("upgrader_process_complete", "wp_version_check", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_version_check(ctx, false);
    });
    h.add_action("upgrader_process_complete", "wp_update_plugins", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_update_plugins(ctx, "upgrader_process_complete");
    });
    h.add_action("upgrader_process_complete", "wp_update_themes", 10, |ctx, _| {
        if !update_hooks_attached(ctx) {
            return;
        }
        let _ = wp_update_themes(ctx, "upgrader_process_complete");
    });
}
