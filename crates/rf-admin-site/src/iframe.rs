//! `iframe_header()` / `iframe_footer()` (wp-admin/includes/template.php): the bare admin
//! document used by `update.php`'s iframe actions and the plugin/theme information modals.

use crate::util::*;
use rf_admin::header::print_action;
use rf_admin::screen::{get_current_screen, set_current_screen};
use rf_core::hooks::apply_filters_str;
use rf_core::{Ctx, RfResult, Value, json};

/// `iframe_header( $title )`.
pub fn iframe_header(ctx: &Ctx, title: &str) -> RfResult<()> {
    rf_admin::admin_bar::show_admin_bar(ctx, false);
    let hook_suffix = rf_admin::state::hook_suffix(ctx);
    let re = regex::Regex::new(r"(?i)[^a-z0-9_-]+").expect("static regex");
    let mut body_class = re.replace_all(&hook_suffix, "-").into_owned();
    if get_current_screen(ctx).is_none() {
        set_current_screen(ctx, "")?;
    }
    let (sid, spt) = match get_current_screen(ctx) {
        Some(s) => {
            let s = s.borrow();
            (s.id.clone(), s.post_type.clone())
        }
        None => (String::new(), String::new()),
    };
    ctx.header("Content-Type", &format!("{}; charset={}", opt(ctx, "html_type"), opt(ctx, "blog_charset")));
    rf_admin::template::wp_admin_html_begin(ctx);
    e(ctx, &format!("<title>{} &rsaquo; {} &#8212; {}</title>\n\t", get_bloginfo_filter(ctx, "name", "display"), title, __(ctx, "WordPress")));
    rf_assets::styles::wp_enqueue_style_handle(ctx, "colors");
    let loc = rf_l10n::wp_locale(ctx);
    e(
        ctx,
        &format!(
            "<script>\naddLoadEvent = function(func){{if(typeof jQuery!=='undefined')jQuery(function(){{func();}});else if(typeof wpOnload!=='function'){{wpOnload=func;}}else{{var oldonload=wpOnload;wpOnload=function(){{oldonload();func();}}}}}};\nfunction tb_close(){{var win=window.dialogArguments||opener||parent||top;win.tb_remove();}}\nvar ajaxurl = '{}',\n\tpagenow = '{}',\n\ttypenow = '{}',\n\tadminpage = '{}',\n\tthousandsSeparator = '{}',\n\tdecimalPoint = '{}',\n\tisRtl = {};\n</script>\n\t",
            esc_js(ctx, &rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative")),
            esc_js(ctx, &sid),
            esc_js(ctx, &spt),
            esc_js(ctx, &body_class),
            esc_js(ctx, &loc.number_format.thousands_sep),
            esc_js(ctx, &loc.number_format.decimal_point),
            i32::from(rf_l10n::is_rtl(ctx))
        ),
    );
    print_action(ctx, "admin_enqueue_scripts", &[json!(hook_suffix)]);
    print_action(ctx, &format!("admin_print_styles-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_styles", &[]);
    print_action(ctx, &format!("admin_print_scripts-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_scripts", &[]);
    print_action(ctx, &format!("admin_head-{hook_suffix}"), &[]);
    print_action(ctx, "admin_head", &[]);
    let locale = rf_l10n::get_user_locale(ctx, 0);
    body_class.push_str(&format!(" locale-{}", sanitize_html_class(ctx, &locale.replace('_', "-").to_lowercase(), "")));
    let color = rf_models::users::get_user_option(ctx, "admin_color", 0);
    let color = if color == Value::Bool(false) { String::new() } else { vs(&color) };
    body_class.push_str(&format!(" admin-color-{}", sanitize_html_class(ctx, &color, "modern")));
    if rf_l10n::is_rtl(ctx) {
        body_class.push_str(" rtl");
    }
    e(ctx, "</head>\n\t");
    let extra = apply_filters_str(ctx, "admin_body_class", "", &[]);
    let classes = format!("{extra} {body_class}").trim_start().to_string();
    e(
        ctx,
        &format!(
            "<body class=\"wp-admin wp-core-ui no-js iframe {}\">\n<script>\n(function(){{\nvar c = document.body.className;\nc = c.replace(/no-js/, 'js');\ndocument.body.className = c;\n}})();\n</script>\n\t",
            esc_attr(ctx, &classes)
        ),
    );
    Ok(())
}

/// `iframe_footer()`.
pub fn iframe_footer(ctx: &Ctx) {
    let hook_suffix = rf_admin::state::hook_suffix(ctx);
    e(ctx, "\t<div class=\"hidden\">\n\t");
    print_action(ctx, "admin_footer", &[json!(hook_suffix)]);
    print_action(ctx, &format!("admin_print_footer_scripts-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_footer_scripts", &[]);
    e(ctx, "\t</div>\n<script>if(typeof wpOnload==='function')wpOnload();</script>\n</body>\n</html>\n\t");
}
