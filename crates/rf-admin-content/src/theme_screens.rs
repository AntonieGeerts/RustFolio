//! `wp-admin/widgets.php` and `wp-admin/nav-menus.php`: the permission / theme-support
//! checks of the entry scripts. The screens themselves (the block widgets editor, the
//! classic widgets screen, the classic menus screen with `Walker_Nav_Menu_Edit`) need the
//! widget and nav-menu APIs of rf-widgets (a parallel wave-3 crate), so they are rendered
//! through the [`ContentSlots`] slots; see the crate docs ("Wiring").

use crate::slots::ContentSlots;
use crate::util::*;
use rf_admin::bootstrap::{admin_bootstrap, finish};
use rf_admin::header::{admin_footer, admin_header};
use rf_core::{Ctx, Response, RfResult};

fn cheatin(ctx: &Ctx) -> rf_core::RfError {
    let m = format!(
        "<h1>{}</h1><p>{}</p>",
        __(ctx, "You need a higher level of permission."),
        __(ctx, "Sorry, you are not allowed to edit theme options on this site.")
    );
    rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16)
}

/// The plain fallback when no slot renders the screen: the screen chrome with its heading.
fn plain_screen(ctx: &Ctx, heading: &str) -> RfResult<Response> {
    admin_header(ctx)?;
    ctx.echo(&format!("<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">{}</h1>\n<hr class=\"wp-header-end\">\n</div>\n", esc_html(ctx, heading)));
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `widgets.php`.
pub fn widgets_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "edit_theme_options") {
        return Err(cheatin(ctx));
    }
    if !rf_theme::current_theme_supports(ctx, "widgets", &[]) {
        return Err(rf_admin::bootstrap::die(
            ctx,
            &__(ctx, "The theme you are currently using is not widget-aware, meaning that it has no sidebars that you are able to change. For information on making your theme widget-aware, please <a href=\"https://developer.wordpress.org/themes/functionality/widgets/\">follow these instructions</a>."),
        ));
    }
    rf_admin::state::set_title(ctx, &__(ctx, "Widgets"));
    rf_admin::state::set_parent_file(ctx, "themes.php");
    let slot = ctx.reg::<ContentSlots>().and_then(|s| s.widgets_screen.clone());
    match slot {
        Some(f) => f(ctx),
        None => plain_screen(ctx, &__(ctx, "Widgets")),
    }
}

/// `nav-menus.php`.
pub fn nav_menus_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !rf_theme::current_theme_supports(ctx, "menus", &[]) && !rf_theme::current_theme_supports(ctx, "widgets", &[]) {
        return Err(rf_admin::bootstrap::die(ctx, &__(ctx, "Your theme does not support navigation menus or widgets.")));
    }
    if !can(ctx, "edit_theme_options") {
        return Err(cheatin(ctx));
    }
    rf_admin::state::set_title(ctx, &__(ctx, "Menus"));
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "nav-menu");
    if wp_is_mobile(ctx) {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery-touch-punch");
    }
    let slot = ctx.reg::<ContentSlots>().and_then(|s| s.nav_menus_screen.clone());
    match slot {
        Some(f) => f(ctx),
        None => plain_screen(ctx, &__(ctx, "Menus")),
    }
}
