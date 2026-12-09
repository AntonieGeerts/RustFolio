//! Block theme previews (theme-previews.php): `?wp_theme_preview=<stylesheet>` lets users who
//! can `switch_themes` load the Site Editor with another theme.

use rf_core::hooks::{add_action, add_filter, current_filter};
use rf_core::php::to_php_string;
use rf_core::util::{JsonFlags, php_json_encode};
use rf_core::{Ctx, Value};

fn preview_param(ctx: &Ctx) -> Option<String> {
    ctx.req.get.get("wp_theme_preview").map(to_php_string).filter(|v| !v.is_empty() && v != "0")
}

/// `wp_get_theme_preview_path( $current_stylesheet )` (filters `stylesheet` and
/// `template`).
pub fn wp_get_theme_preview_path(ctx: &Ctx, current_stylesheet: Value) -> Value {
    if !rf_models::capabilities::current_user_can(ctx, "switch_themes", &[]) {
        return current_stylesheet;
    }
    let preview_stylesheet = preview_param(ctx).map(|s| rf_formatting::sanitize::sanitize_text_field(ctx, &s)).unwrap_or_default();
    if preview_stylesheet.is_empty() {
        // wp_get_theme( '' ) would call get_stylesheet() and re-enter this filter (a fatal
        // error in PHP).
        return current_stylesheet;
    }
    let wp_theme = crate::themes::wp_get_theme(ctx, &preview_stylesheet, "");
    if wp_theme.errors().is_none() {
        let theme_path = if current_filter(ctx).as_deref() == Some("template") {
            wp_theme.get_template().to_string()
        } else {
            wp_theme.get_stylesheet().to_string()
        };
        return Value::String(rf_formatting::sanitize::sanitize_text_field(ctx, &theme_path));
    }
    current_stylesheet
}

/// `wp_attach_theme_preview_middleware()` (on `init` during previews).
pub fn wp_attach_theme_preview_middleware(ctx: &Ctx) {
    // Don't allow non-admins to preview themes.
    if !rf_models::capabilities::current_user_can(ctx, "switch_themes", &[]) {
        return;
    }
    let preview = rf_formatting::sanitize::sanitize_text_field(ctx, &preview_param(ctx).unwrap_or_default());
    let flags = JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    rf_assets::scripts::wp_add_inline_script(
        ctx,
        "wp-api-fetch",
        &format!("wp.apiFetch.use( wp.apiFetch.createThemePreviewMiddleware( {} ) );", php_json_encode(&Value::String(preview), flags)),
        "after",
    );
}

/// `wp_block_theme_activate_nonce()` (on `admin_head` during previews).
pub fn wp_block_theme_activate_nonce(ctx: &Ctx) {
    let path = wp_get_theme_preview_path(ctx, Value::Null);
    let nonce_handle = format!("switch-theme_{}", to_php_string(&path));
    let flags = JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    ctx.echo(&format!(
        "\t<script>\n\t\twindow.WP_BLOCK_THEME_ACTIVATE_NONCE = {};\n\t</script>\n\t",
        php_json_encode(&Value::String(rf_auth::nonces::wp_create_nonce(ctx, &nonce_handle)), flags)
    ));
}

/// `wp_initialize_theme_preview_hooks()` (on `plugins_loaded`, priority 1).
pub fn wp_initialize_theme_preview_hooks(ctx: &Ctx) {
    if preview_param(ctx).is_some() {
        add_filter(ctx, "stylesheet", "wp_get_theme_preview_path", 10, |ctx, v, _| wp_get_theme_preview_path(ctx, v));
        add_filter(ctx, "template", "wp_get_theme_preview_path", 10, |ctx, v, _| wp_get_theme_preview_path(ctx, v));
        add_action(ctx, "init", "wp_attach_theme_preview_middleware", 10, |ctx, _| wp_attach_theme_preview_middleware(ctx));
        add_action(ctx, "admin_head", "wp_block_theme_activate_nonce", 10, |ctx, _| wp_block_theme_activate_nonce(ctx));
    }
}
