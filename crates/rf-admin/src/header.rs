//! `admin-header.php`, `admin-footer.php`, `options-head.php` and the `admin_head` /
//! `admin_notices` / `update_footer` callbacks of `admin-filters.php`
//! (`wp_color_scheme_settings`, `wp_admin_canonical_url`, `wp_admin_viewport_meta`,
//! `wp_site_icon`, `wp_admin_headers`, `core_update_footer`, `update_nag`,
//! `maintenance_nag`, `default_password_nag*`, `new_user_email_admin_notice`), plus
//! `wp_customize_support_script()`, `wp_auth_check_load()`/`wp_auth_check_html()` and the
//! command palette's menu commands.

use crate::admin_bar::is_admin_bar_showing;
use crate::screen::{get_current_screen, set_current_screen};
use crate::state::{read_state, with_state};
use crate::template::{NoticeArgs, add_settings_error, settings_errors, wp_admin_notice};
use crate::usersettings::{delete_user_setting, get_user_setting, wp_user_settings};
use crate::util::*;
use rf_core::hooks::{Hooks, add_action, apply_filters, apply_filters_bool, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// Fire an action whose callbacks may print through rf-assets' buffer, then move anything
/// left in that buffer into the request output (the integrator's output bridge normally
/// does this per callback; this keeps the order right without it).
pub fn print_action(ctx: &Ctx, tag: &str, args: &[Value]) {
    flush_assets(ctx);
    do_action(ctx, tag, args);
    flush_assets(ctx);
}

/// Formerly moved rf-assets' private buffer into `ctx`'s output. rf-assets now prints
/// straight into the request output, so this is a no-op kept for API compatibility.
pub fn flush_assets(_ctx: &Ctx) {}

/// `get_preferred_from_update_core()`.
pub fn get_preferred_from_update_core(ctx: &Ctx) -> Option<Value> {
    let updates = crate::menu::get_core_updates(ctx, true, false)?;
    if updates.is_empty() {
        return Some(json!({"response": "latest"}));
    }
    updates.into_iter().next()
}

/// `admin-header.php`.
pub fn admin_header(ctx: &Ctx) -> RfResult<()> {
    let ct = format!("{}; charset={}", opt(ctx, "html_type"), opt(ctx, "blog_charset"));
    ctx.header("Content-Type", &ct);
    if get_current_screen(ctx).is_none() {
        set_current_screen(ctx, "")?;
    }
    let screen = get_current_screen(ctx).expect("current screen");
    crate::menu::get_admin_page_title(ctx);
    let title = strip_tags(&read_state(ctx, |s| s.title.clone()).unwrap_or_default());
    with_state(ctx, |s| s.title = Some(title.clone()));
    let mut admin_title = get_bloginfo(ctx, "name");
    if admin_title == title {
        admin_title = sprintf(&__(ctx, "%s &#8212; WordPress"), &[&title]);
    } else {
        let mut screen_title = title.clone();
        let (base, action) = {
            let s = screen.borrow();
            (s.base.clone(), s.action.clone())
        };
        if base == "post" && action != "add" {
            let pid = ctx.st::<crate::admin_bar::EditMenuGlobals>().borrow().current_post;
            let post_title = crate::links::get_the_title(ctx, pid);
            if !post_title.is_empty() {
                let tn = crate::state::typenow(ctx);
                let edit_item = rf_models::post_types::get_post_type_object(ctx, &tn).and_then(|p| p.labels.get("edit_item").cloned()).unwrap_or_default();
                screen_title = sprintf(&__(ctx, "%1$s &#8220;%2$s&#8221;"), &[&edit_item, &post_title]);
            }
        }
        admin_title = sprintf(&__(ctx, "%1$s &lsaquo; %2$s &#8212; WordPress"), &[&screen_title, &admin_title]);
    }
    let admin_title = apply_filters_str(ctx, "admin_title", admin_title, &[json!(title)]);
    wp_user_settings(ctx);
    crate::template::wp_admin_html_begin(ctx);
    ctx.echo(&format!("<title>{}</title>\n", esc_html(ctx, &admin_title)));
    rf_assets::styles::wp_enqueue_style_handle(ctx, "colors");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "utils");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "svg-painter");
    let hook_suffix = crate::state::hook_suffix(ctx);
    let re = regex::Regex::new(r"(?i)[^a-z0-9_-]+").expect("regex");
    let mut body_class = re.replace_all(&hook_suffix, "-").into_owned();
    let (sid, spt, stax, block_editor) = {
        let s = screen.borrow();
        (s.id.clone(), s.post_type.clone(), s.taxonomy.clone(), s.is_block_editor)
    };
    let loc = rf_l10n::wp_locale(ctx);
    let nf = (loc.number_format.thousands_sep.clone(), loc.number_format.decimal_point.clone());
    ctx.echo(&format!(
        "<script>\naddLoadEvent = function(func){{if(typeof jQuery!=='undefined')jQuery(function(){{func();}});else if(typeof wpOnload!=='function'){{wpOnload=func;}}else{{var oldonload=wpOnload;wpOnload=function(){{oldonload();func();}}}}}};\nvar ajaxurl = '{}',\n\tpagenow = '{}',\n\ttypenow = '{}',\n\tadminpage = '{}',\n\tthousandsSeparator = '{}',\n\tdecimalPoint = '{}',\n\tisRtl = {};\n</script>\n",
        esc_js(ctx, &rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative")),
        esc_js(ctx, &sid),
        esc_js(ctx, &spt),
        esc_js(ctx, &body_class),
        esc_js(ctx, &nf.0),
        esc_js(ctx, &nf.1),
        i32::from(rf_l10n::is_rtl(ctx))
    ));
    print_action(ctx, "admin_enqueue_scripts", &[json!(hook_suffix)]);
    print_action(ctx, &format!("admin_print_styles-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_styles", &[]);
    print_action(ctx, &format!("admin_print_scripts-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_scripts", &[]);
    print_action(ctx, &format!("admin_head-{hook_suffix}"), &[]);
    print_action(ctx, "admin_head", &[]);
    if get_user_setting(ctx, "mfold", "") == "f" {
        body_class.push_str(" folded");
    }
    if !truthy(&json!(get_user_setting(ctx, "unfold", ""))) {
        body_class.push_str(" auto-fold");
    }
    if is_admin_bar_showing(ctx) {
        body_class.push_str(" admin-bar");
    }
    if rf_l10n::is_rtl(ctx) {
        body_class.push_str(" rtl");
    }
    if !spt.is_empty() {
        body_class.push_str(&format!(" post-type-{spt}"));
    }
    if !stax.is_empty() {
        body_class.push_str(&format!(" taxonomy-{stax}"));
    }
    let version = get_bloginfo(ctx, "version");
    let branch = rf_core::php::float_to_string(rf_core::php::floatval(&version)).replace(['.', ','], "-");
    body_class.push_str(&format!(" branch-{branch}"));
    let vre = regex::Regex::new(r"^([.0-9]+).*").expect("regex");
    body_class.push_str(&format!(" version-{}", vre.replace(&version, "$1").replace('.', "-")));
    let color = rf_models::users::get_user_option(ctx, "admin_color", 0);
    let color = if color == Value::Bool(false) { String::new() } else { to_php_string(&color) };
    body_class.push_str(&format!(" admin-color-{}", sanitize_html_class(ctx, &color, "modern")));
    let locale = rf_l10n::get_user_locale(ctx, 0);
    body_class.push_str(&format!(" locale-{}", sanitize_html_class(ctx, &locale.replace('_', "-").to_lowercase(), "")));
    if wp_is_mobile(ctx) {
        body_class.push_str(" mobile");
    }
    if ctx.env().is_network_admin {
        body_class.push_str(" network-admin");
    }
    body_class.push_str(" no-customize-support svg");
    if block_editor {
        body_class.push_str(" block-editor-page wp-embed-responsive");
    }
    let template = rf_themejson::theme_env::get_template(ctx);
    let stylesheet = rf_themejson::theme_env::get_stylesheet(ctx);
    body_class.push_str(&format!(" wp-theme-{}", sanitize_html_class(ctx, &template, "")));
    if template != stylesheet {
        body_class.push_str(&format!(" wp-child-theme-{}", sanitize_html_class(ctx, &stylesheet, "")));
    }
    ctx.echo("</head>\n");
    let extra = apply_filters_str(ctx, "admin_body_class", "", &[]);
    let classes = format!("{extra} {body_class}").trim_start().to_string();
    ctx.echo(&format!(
        "<body class=\"wp-admin wp-core-ui no-js {}\">\n<script>\n\tdocument.body.className = document.body.className.replace('no-js','js');\n</script>\n\n",
        esc_attr(ctx, &classes)
    ));
    if can(ctx, "customize") {
        wp_customize_support_script(ctx);
    }
    ctx.echo("\n<div id=\"wpwrap\">\n");
    crate::menu::menu_header(ctx);
    ctx.echo("<div id=\"wpcontent\">\n\n");
    print_action(ctx, "in_admin_header", &[]);
    ctx.echo("\n<div id=\"wpbody\" role=\"main\">\n");
    let parent_file = read_state(ctx, |s| s.parent_file.clone()).unwrap_or_default();
    screen.borrow_mut().set_parentage(&parent_file);
    ctx.echo("\n<div id=\"wpbody-content\">\n");
    crate::screen::render_screen_meta(ctx, &screen);
    let (net, user) = {
        let e = ctx.env();
        (e.is_network_admin, e.is_user_admin)
    };
    if net {
        print_action(ctx, "network_admin_notices", &[]);
    } else if user {
        print_action(ctx, "user_admin_notices", &[]);
    } else {
        print_action(ctx, "admin_notices", &[]);
    }
    print_action(ctx, "all_admin_notices", &[]);
    if parent_file == "options-general.php" {
        options_head(ctx);
    }
    with_state(ctx, |s| s.header_done = true);
    Ok(())
}

/// `options-head.php`.
pub fn options_head(ctx: &Ctx) {
    if get_isset(ctx, "updated") && get_isset(ctx, "page") {
        add_settings_error(ctx, "general", "settings_updated", &__(ctx, "Settings saved."), "success");
    }
    settings_errors(ctx, "", false, false);
}

/// `admin-footer.php`.
pub fn admin_footer(ctx: &Ctx) {
    let hook_suffix = crate::state::hook_suffix(ctx);
    ctx.echo("\n<div class=\"clear\"></div></div><!-- wpbody-content -->\n<div class=\"clear\"></div></div><!-- wpbody -->\n<div class=\"clear\"></div></div><!-- wpcontent -->\n\n<div id=\"wpfooter\" role=\"contentinfo\">\n\t");
    print_action(ctx, "in_admin_footer", &[]);
    ctx.echo("\t<p id=\"footer-left\" class=\"alignleft\">\n\t\t");
    let text = sprintf(&__(ctx, "Thank you for creating with <a href=\"%s\">WordPress</a>."), &[&esc_url(ctx, &__(ctx, "https://wordpress.org/"))]);
    ctx.echo(&apply_filters_str(ctx, "admin_footer_text", format!("<span id=\"footer-thankyou\">{text}</span>"), &[]));
    ctx.echo("\t</p>\n\t<p id=\"footer-upgrade\" class=\"alignright\">\n\t\t");
    ctx.echo(&apply_filters_str(ctx, "update_footer", "", &[]));
    ctx.echo("\t</p>\n\t<div class=\"clear\"></div>\n</div>\n");
    print_action(ctx, "admin_footer", &[json!("")]);
    print_action(ctx, &format!("admin_print_footer_scripts-{hook_suffix}"), &[]);
    print_action(ctx, "admin_print_footer_scripts", &[]);
    print_action(ctx, &format!("admin_footer-{hook_suffix}"), &[]);
    if rf_core::options::get_site_option(ctx, "can_compress_scripts", Value::Bool(false)) == Value::Bool(false) {
        crate::template::compression_test(ctx);
    }
    ctx.echo("\n<div class=\"clear\"></div></div><!-- wpwrap -->\n<script>if(typeof wpOnload==='function')wpOnload();</script>\n</body>\n</html>\n");
}

/// `wp_customize_support_script()`.
pub fn wp_customize_support_script(ctx: &Ctx) {
    let host = |u: &str| {
        let rest = u.split("://").nth(1).unwrap_or(u);
        rest.split(['/', ':', '?', '#']).next().unwrap_or("").to_lowercase()
    };
    let cross = host(&admin_url(ctx, "")) != host(&home_url(ctx, ""));
    let mut js = String::from("\t<script>\n\t\t(function() {\n\t\t\tvar request, b = document.body, c = 'className', cs = 'customize-support', rcs = new RegExp('(^|\\\\s+)(no-)?'+cs+'(\\\\s+|$)');\n\n\t");
    if cross {
        js.push_str("\t\t\trequest = (function(){ var xhr = new XMLHttpRequest(); return ('withCredentials' in xhr); })();\n\t");
    } else {
        js.push_str("\t\t\trequest = true;\n\t");
    }
    js.push_str("\n\t\t\tb[c] = b[c].replace( rcs, ' ' );\n\t\t\t// The customizer requires postMessage and CORS (if the site is cross domain).\n\t\t\tb[c] += ( window.postMessage && request ? ' ' : ' no-' ) + cs;\n\t\t}());\n\t</script>\n\t");
    let data = format!("{}\n//# sourceURL=wp_customize_support_script", rf_assets::tags::wp_remove_surrounding_empty_script_tags(&js));
    ctx.echo(&rf_assets::tags::wp_get_inline_script_tag(ctx, &data, Map::new()));
}

/// `wp_color_scheme_settings()`.
pub fn wp_color_scheme_settings(ctx: &Ctx) {
    let schemes = rf_assets::default_styles::admin_css_colors(ctx);
    let cur = rf_models::users::get_user_option(ctx, "admin_color", 0);
    let cur = if cur == Value::Bool(false) { String::new() } else { to_php_string(&cur) };
    let find = |k: &str| schemes.iter().find(|s| s.key == k);
    let key = if find(&cur).is_some() { cur } else { "modern".to_string() };
    let icons: Vec<(String, String)> = match find(&key).filter(|s| !s.icon_colors.is_empty()) {
        Some(s) => s.icon_colors.clone(),
        None => match find("modern").filter(|s| !s.icon_colors.is_empty()) {
            Some(s) => s.icon_colors.clone(),
            None => vec![("base".into(), "#a7aaad".into()), ("focus".into(), "#72aee6".into()), ("current".into(), "#fff".into())],
        },
    };
    let mut m = Map::new();
    for (k, v) in icons {
        m.insert(k, json!(v));
    }
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    ctx.echo(&format!("<script>var _wpColorScheme = {};</script>\n", rf_core::util::php_json_encode(&json!({"icons": m}), flags)));
}

/// `wp_admin_canonical_url()`.
pub fn wp_admin_canonical_url(ctx: &Ctx) {
    let removable = wp_removable_query_args(ctx);
    if removable.is_empty() {
        return;
    }
    let current = rf_core::links::set_url_scheme(ctx, &format!("http://{}{}", ctx.req.header("host").unwrap_or(""), ctx.request_uri()), None);
    let keys: Vec<&str> = removable.iter().map(String::as_str).collect();
    let filtered = rf_core::util::remove_query_arg(&keys, &current);
    let filtered = apply_filters_str(ctx, "wp_admin_canonical_url", filtered, &[]);
    ctx.echo(&format!(
        "\t<link id=\"wp-admin-canonical\" rel=\"canonical\" href=\"{}\" />\n\t<script>\n\t\tif ( window.history.replaceState ) {{\n\t\t\twindow.history.replaceState( null, null, document.getElementById( 'wp-admin-canonical' ).href + window.location.hash );\n\t\t}}\n\t</script>\n\t",
        esc_url(ctx, &filtered)
    ));
}

/// `wp_admin_viewport_meta()`.
pub fn wp_admin_viewport_meta(ctx: &Ctx) {
    let v = apply_filters(ctx, "admin_viewport_meta", json!("width=device-width,initial-scale=1.0"), &[]);
    if !truthy(&v) {
        return;
    }
    ctx.echo(&format!("<meta name=\"viewport\" content=\"{}\">", esc_attr(ctx, &to_php_string(&v))));
}

/// `wp_site_icon()` (prints nothing unless a site icon is set or `site_icon_meta_tags` is
/// filtered).
pub fn wp_site_icon(ctx: &Ctx) {
    let icon = crate::admin_bar::has_site_icon(ctx);
    let mut tags: Vec<String> = Vec::new();
    if icon {
        let u32_ = crate::admin_bar::get_site_icon_url(ctx, 32);
        let u192 = crate::admin_bar::get_site_icon_url(ctx, 192);
        let u180 = crate::admin_bar::get_site_icon_url(ctx, 180);
        let u270 = crate::admin_bar::get_site_icon_url(ctx, 270);
        tags.push(format!("<link rel=\"icon\" href=\"{}\" sizes=\"32x32\" />", esc_url(ctx, &u32_)));
        tags.push(format!("<link rel=\"icon\" href=\"{}\" sizes=\"192x192\" />", esc_url(ctx, &u192)));
        tags.push(format!("<link rel=\"apple-touch-icon\" href=\"{}\" />", esc_url(ctx, &u180)));
        tags.push(format!("<meta name=\"msapplication-TileImage\" content=\"{}\" />", esc_url(ctx, &u270)));
    } else if !ctx.is_customize_preview_like() {
        return;
    }
    let tags = apply_filters(ctx, "site_icon_meta_tags", json!(tags), &[]);
    let list = crate::screen::value_to_str_list(&tags);
    for t in list.iter().filter(|t| !t.is_empty()) {
        ctx.echo(&format!("{t}\n"));
    }
}

trait CustomizePreview {
    fn is_customize_preview_like(&self) -> bool;
}
impl CustomizePreview for Ctx {
    fn is_customize_preview_like(&self) -> bool {
        false
    }
}

/// `wp_admin_headers()`.
pub fn wp_admin_headers(ctx: &Ctx) {
    rf_core::http_api::wp_admin_headers(ctx)
}

/// `send_frame_options_header()` (rf-core's shared implementation: `X-Frame-Options` and
/// the CSP `frame-ancestors` header).
pub fn send_frame_options_header(ctx: &Ctx) {
    rf_core::http_api::send_frame_options_header(ctx)
}

/// `core_update_footer( $msg )`.
pub fn core_update_footer(ctx: &Ctx) -> String {
    let version = get_bloginfo_filter(ctx, "version", "display");
    if !can(ctx, "update_core") {
        return sprintf(&__(ctx, "Version %s"), &[&version]);
    }
    let cur = get_preferred_from_update_core(ctx).unwrap_or(json!({}));
    let response = cur.get("response").map(to_php_string).unwrap_or_default();
    let current = cur.get("current").map(to_php_string).unwrap_or_default();
    let dev = regex::Regex::new("alpha|beta|RC").expect("regex").is_match(&get_bloginfo(ctx, "version"));
    if dev {
        return sprintf(
            &__(ctx, "You are using a development version (%1$s). Cool! Please <a href=\"%2$s\">stay updated</a>."),
            &[&version, &admin_url(ctx, "update-core.php")],
        );
    }
    if response == "upgrade" {
        return format!("<strong><a href=\"{}\">{}</a></strong>", admin_url(ctx, "update-core.php"), sprintf(&__(ctx, "Get Version %s"), &[&current]));
    }
    sprintf(&__(ctx, "Version %s"), &[&version])
}

/// `update_nag()`.
pub fn update_nag(ctx: &Ctx) {
    if crate::state::pagenow(ctx) == "update-core.php" {
        return;
    }
    let Some(cur) = get_preferred_from_update_core(ctx) else { return };
    if cur.get("response").map(to_php_string).as_deref() != Some("upgrade") {
        return;
    }
    let current = cur.get("current").map(to_php_string).unwrap_or_default();
    let version_url = sprintf(&esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/wordpress-version/version-%s/")), &[&sanitize_title(ctx, &current)]);
    let msg = if can(ctx, "update_core") {
        sprintf(
            &__(ctx, "<a href=\"%1$s\">WordPress %2$s</a> is available! <a href=\"%3$s\" aria-label=\"%4$s\">Please update now</a>."),
            &[&version_url, &current, &admin_url(ctx, "update-core.php"), &esc_attr__(ctx, "Please update WordPress now")],
        )
    } else {
        sprintf(&__(ctx, "<a href=\"%1$s\">WordPress %2$s</a> is available! Please notify the site administrator."), &[&version_url, &current])
    };
    wp_admin_notice(ctx, &msg, &NoticeArgs::typed("warning").classes(&["update-nag", "inline"]).no_wrap());
}

/// `maintenance_nag()`.
pub fn maintenance_nag(ctx: &Ctx) {
    let failed = rf_core::options::get_site_option(ctx, "auto_core_update_failed", Value::Bool(false));
    let Some(attempted) = failed.get("attempted").map(to_php_string) else { return };
    let critical = failed.get("critical").is_some_and(truthy);
    let cmp = version_compare(&attempted, &get_bloginfo(ctx, "version"));
    let nag = if critical { cmp >= 0 } else { cmp > 0 };
    if !nag {
        return;
    }
    let msg = if can(ctx, "update_core") {
        sprintf(&__(ctx, "An automated WordPress update has failed to complete - <a href=\"%s\">please attempt the update again now</a>."), &["update-core.php"])
    } else {
        __(ctx, "An automated WordPress update has failed to complete! Please notify the site administrator.")
    };
    wp_admin_notice(ctx, &msg, &NoticeArgs::typed("warning").classes(&["update-nag", "inline"]).no_wrap());
}

/// PHP `version_compare( $a, $b )` (numeric dot parts; enough for core versions).
pub fn version_compare(a: &str, b: &str) -> i32 {
    let parts = |s: &str| -> Vec<i64> { s.split(['.', '-', '+']).map(|p| p.parse::<i64>().unwrap_or(-1)).collect() };
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    0
}

/// `default_password_nag()`.
pub fn default_password_nag(ctx: &Ctx) {
    if crate::state::pagenow(ctx) == "profile.php" || !truthy(&rf_models::users::get_user_option(ctx, "default_password_nag", 0)) {
        return;
    }
    let mut m = format!("<p><strong>{}</strong> {}</p>", __(ctx, "Notice:"), __(ctx, "You are using the auto-generated password for your account. Would you like to change it?"));
    m.push_str(&format!(
        "<p><a href=\"{}\">{}</a> | ",
        esc_url(ctx, &format!("{}#password", crate::links::get_edit_profile_url(ctx, 0, "admin"))),
        __(ctx, "Yes, take me to my profile page")
    ));
    m.push_str(&format!("<a href=\"{}\" id=\"default-password-nag-no\">{}</a></p>", "?default_password_nag=0", __(ctx, "No thanks, do not remind me again")));
    wp_admin_notice(ctx, &m, &NoticeArgs::default().classes(&["error", "default-password-nag"]).no_wrap());
}

/// `default_password_nag_handler()`.
pub fn default_password_nag_handler(ctx: &Ctx) {
    if !truthy(&rf_models::users::get_user_option(ctx, "default_password_nag", 0)) {
        return;
    }
    if get_user_setting(ctx, "default_password_nag", "") == "hide" || get(ctx, "default_password_nag").as_deref() == Some("0") {
        delete_user_setting(ctx, &["default_password_nag"]);
        let _ = rf_models::users::update_user_meta(ctx, current_user_id(ctx), "default_password_nag", Value::Bool(false));
    }
}

/// `default_password_nag_edit_user( $user_ID, $old_data )`.
pub fn default_password_nag_edit_user(ctx: &Ctx, user_id: u64, old_pass: &str) {
    if !truthy(&rf_models::users::get_user_option(ctx, "default_password_nag", user_id)) {
        return;
    }
    if let Ok(Some(u)) = rf_models::users::get_userdata(ctx, user_id)
        && u.user_pass != old_pass
    {
        delete_user_setting(ctx, &["default_password_nag"]);
        let _ = rf_models::users::update_user_meta(ctx, user_id, "default_password_nag", Value::Bool(false));
    }
}

/// `new_user_email_admin_notice()`.
pub fn new_user_email_admin_notice(ctx: &Ctx) {
    if crate::state::pagenow(ctx) == "profile.php" && get_isset(ctx, "updated") {
        let email = rf_models::users::get_user_meta(ctx, current_user_id(ctx), "_new_email", true);
        if let Some(ne) = email.get("newemail").map(to_php_string) {
            let msg = sprintf(
                &__(ctx, "Your email address has not been updated yet. Please check your inbox at %s for a confirmation email."),
                &[&format!("<code>{}</code>", esc_html(ctx, &ne))],
            );
            wp_admin_notice(ctx, &msg, &NoticeArgs::typed("info"));
        }
    }
}

/// `wp_auth_check_load()`.
pub fn wp_auth_check_load(ctx: &Ctx) {
    if !ctx.is_admin() && !ctx.is_user_logged_in() {
        return;
    }
    if ctx.env().iframe_request {
        return;
    }
    let sid = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
    let hidden = ["update", "update-network", "update-core", "update-core-network", "upgrade", "upgrade-network", "network"];
    let show = !hidden.contains(&sid.as_str());
    let sv = crate::screen::screen_value(ctx);
    if apply_filters_bool(ctx, "wp_auth_check_load", show, &[sv]) {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-auth-check");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-auth-check");
        add_action(ctx, "admin_print_footer_scripts", "wp_auth_check_html", 5, |ctx, _| wp_auth_check_html(ctx));
        add_action(ctx, "wp_print_footer_scripts", "wp_auth_check_html", 5, |ctx, _| wp_auth_check_html(ctx));
    }
}

/// `wp_auth_check_html()`.
pub fn wp_auth_check_html(ctx: &Ctx) {
    let login_url = rf_core::links::wp_login_url(ctx, "", false);
    let scheme = if rf_core::links::is_ssl(ctx) { "https://" } else { "http://" };
    let current_domain = format!("{scheme}{}", ctx.req.header("host").unwrap_or(""));
    let same = apply_filters_bool(ctx, "wp_auth_check_same_domain", login_url.starts_with(&current_domain), &[]);
    let wrap = if same { "hidden" } else { "hidden fallback" };
    ctx.echo(&format!(
        "\t<div id=\"wp-auth-check-wrap\" class=\"{wrap}\">\n\t<div id=\"wp-auth-check-bg\"></div>\n\t<div id=\"wp-auth-check\">\n\t<button type=\"button\" class=\"wp-auth-check-close button-link\"><span class=\"screen-reader-text\">\n\t\t{}\t</span></button>\n\t",
        __(ctx, "Close dialog")
    ));
    if same {
        let locale = rf_l10n::get_user_locale(ctx, 0);
        let src = rf_core::util::add_query_arg(&[("interim-login", Some("1")), ("wp_lang", Some(&locale))], &login_url);
        ctx.echo(&format!("\t\t<div id=\"wp-auth-check-form\" class=\"loading\" data-src=\"{}\"></div>\n\t\t", esc_url(ctx, &src)));
    }
    ctx.echo(&format!(
        "\t<div class=\"wp-auth-fallback\">\n\t\t<p><b class=\"wp-auth-fallback-expired\" tabindex=\"0\">{}</b></p>\n\t\t<p><a href=\"{}\" target=\"_blank\">{}</a>\n\t\t{}</p>\n\t</div>\n\t</div>\n\t</div>\n\t",
        __(ctx, "Session expired"),
        esc_url(ctx, &login_url),
        __(ctx, "Please log in again."),
        __(ctx, "The login page will open in a new tab. After logging in you can close it and return to this page.")
    ));
}

/// `wp_auth_check( $response )` (`heartbeat_send` / `heartbeat_nopriv_send` filter).
pub fn wp_auth_check(ctx: &Ctx, mut response: Value) -> Value {
    if !response.is_object() {
        response = json!({});
    }
    response["wp-auth-check"] = json!(ctx.is_user_logged_in());
    response
}

fn extract_root_text(label: &str) -> String {
    if label.is_empty() {
        return String::new();
    }
    let mut p = rf_html::TagProcessor::new(label);
    let mut parts = String::new();
    let mut depth = 0usize;
    while p.next_token() {
        let tt = p.get_token_type().unwrap_or_default();
        if tt == "#text" {
            if depth == 0 {
                parts.push_str(&p.get_modifiable_text());
            }
            continue;
        }
        if tt != "#tag" {
            continue;
        }
        if p.is_tag_closer() {
            depth = depth.saturating_sub(1);
            continue;
        }
        if let Some(name) = p.get_tag()
            && !rf_html::elements::is_void(&name)
        {
            depth += 1;
        }
    }
    parts.trim().to_string()
}

fn wp_http_validate_url_like(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://")) && url.split("://").nth(1).is_some_and(|r| !r.is_empty())
}

/// The `menu_commands` part of `wp_enqueue_command_palette_assets()`.
pub fn command_palette_menu_commands(
    ctx: &Ctx,
    menu: &crate::state::Menu,
    submenu: &indexmap::IndexMap<String, crate::state::SubList>,
) -> Vec<Value> {
    let php_re = regex::Regex::new(r"\.php($|\?)").expect("regex");
    let url_for = |slug: &str| -> String {
        if php_re.is_match(slug) || wp_http_validate_url_like(slug) {
            slug.to_string()
        } else {
            let u = crate::menu::menu_page_url(ctx, slug);
            if u.is_empty() { String::new() } else { rf_html::decoder::decode_attribute(&u) }
        }
    };
    let mut out = Vec::new();
    for item in menu.values() {
        let label0 = item.get(0);
        if label0.is_empty() || (!item.get(1).is_empty() && !can(ctx, item.get(1))) {
            continue;
        }
        let label = extract_root_text(label0);
        let slug = item.get(2).to_string();
        let url = url_for(&slug);
        if !url.is_empty() {
            out.push(json!({"label": label, "url": url, "name": slug}));
        }
        if let Some(sub) = submenu.get(&slug) {
            for si in sub.values() {
                if si.get(0).is_empty() || (!si.get(1).is_empty() && !can(ctx, si.get(1))) {
                    continue;
                }
                let sl = extract_root_text(si.get(0));
                let su = url_for(si.get(2));
                if !su.is_empty() {
                    out.push(json!({"label": sprintf(&__(ctx, "%1$s > %2$s"), &[&label, &sl]), "url": su, "name": format!("{slug}-{}", si.get(2))}));
                }
            }
        }
    }
    out
}

/// Install the header/footer related `admin-filters.php` / `default-filters.php` hooks.
pub fn register_hooks(h: &mut Hooks) {
    h.add_action("admin_head", "wp_color_scheme_settings", 10, |ctx, _| wp_color_scheme_settings(ctx));
    h.add_action("admin_init", "wp_admin_headers", 10, |ctx, _| wp_admin_headers(ctx));
    h.add_action("admin_init", "send_frame_options_header", 10, |ctx, _| send_frame_options_header(ctx));
    h.add_action("admin_head", "wp_admin_canonical_url", 10, |ctx, _| wp_admin_canonical_url(ctx));
    h.add_action("admin_head", "wp_site_icon", 10, |ctx, _| wp_site_icon(ctx));
    h.add_action("admin_head", "wp_admin_viewport_meta", 10, |ctx, _| wp_admin_viewport_meta(ctx));
    h.add_action("customize_controls_head", "wp_admin_viewport_meta", 10, |ctx, _| wp_admin_viewport_meta(ctx));
    // `admin_print_styles` `wp_print_font_faces*`@50 are registered by rf-themejson.
    h.add_action("admin_init", "default_password_nag_handler", 10, |ctx, _| default_password_nag_handler(ctx));
    h.add_action("admin_notices", "default_password_nag", 10, |ctx, _| default_password_nag(ctx));
    h.add_action("admin_notices", "new_user_email_admin_notice", 10, |ctx, _| new_user_email_admin_notice(ctx));
    h.add_action("admin_notices", "update_nag", 3, |ctx, _| update_nag(ctx));
    h.add_action("admin_notices", "maintenance_nag", 10, |ctx, _| maintenance_nag(ctx));
    h.add_filter("update_footer", "core_update_footer", 10, |ctx, _v, _| json!(core_update_footer(ctx)));
    h.add_filter("heartbeat_send", "wp_auth_check", 10, |ctx, v, _| wp_auth_check(ctx, v));
    h.add_filter("heartbeat_nopriv_send", "wp_auth_check", 10, |ctx, v, _| wp_auth_check(ctx, v));
}
