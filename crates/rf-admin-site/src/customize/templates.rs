//! The Underscore (JS) templates printed on `customize_controls_print_footer_scripts`:
//! `render_{panel,section,control}_templates()`, `WP_Customize_Nav_Menus::print_templates()` /
//! `available_items_template()` and `customize_themes_print_templates()`. Generated from the
//! PHP template sources (literal HTML kept byte-for-byte, translatable strings kept as calls).
#![allow(clippy::needless_borrows_for_generic_args)]

use super::{available_item_types, branching, date_time_date_format, date_time_template_data, date_time_timezone_description, get_registered_nav_menus, is_theme_active, nav_menus_panel_title, nav_menus_render_screen_options, next_control_instance, theme_supports};
use crate::themes_screen::{Need, update_links};
use crate::util::*;
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::do_action;
use rf_core::{Ctx, Value, json};

fn installed_notice(ctx: &Ctx) {
    wp_admin_notice(ctx, &_x(ctx, "Installed", "theme"), &NoticeArgs { kind: "success".into(), additional_classes: vec!["notice-alt".into()], ..Default::default() });
}

fn get_option_str(ctx: &Ctx, name: &str) -> String {
    opt(ctx, name)
}

/// `WP_Customize_Panel::print_template()` for a registered panel type.
fn panel_print(ctx: &Ctx, kind: &str, content: fn(&Ctx), render: fn(&Ctx)) {
    e(ctx, "\t\t<script type=\"text/html\" id=\"tmpl-customize-panel-");
    e(ctx, &esc_attr(ctx, kind));
    e(ctx, "-content\">\n\t\t\t");
    content(ctx);
    e(ctx, "\t\t</script>\n\t\t<script type=\"text/html\" id=\"tmpl-customize-panel-");
    e(ctx, &esc_attr(ctx, kind));
    e(ctx, "\">\n\t\t\t");
    render(ctx);
    e(ctx, "\t\t</script>\n\t\t");
}

/// `WP_Customize_Section::print_template()` for a registered section type.
fn section_print(ctx: &Ctx, kind: &str, render: fn(&Ctx)) {
    e(ctx, "\t\t<script type=\"text/html\" id=\"tmpl-customize-section-");
    e(ctx, kind);
    e(ctx, "\">\n\t\t\t");
    render(ctx);
    e(ctx, "\t\t</script>\n\t\t");
}

/// `WP_Customize_Control::print_template()` for a registered control type.
fn control_print(ctx: &Ctx, kind: &str, content: impl FnOnce(&Ctx)) {
    e(ctx, "\t\t<script type=\"text/html\" id=\"tmpl-customize-control-");
    e(ctx, &esc_attr(ctx, kind));
    e(ctx, "-content\">\n\t\t\t");
    content(ctx);
    e(ctx, "\t\t</script>\n\t\t");
}

/// `WP_Customize_Manager::render_panel_templates()`.
pub(crate) fn render_panel_templates(ctx: &Ctx) {
    panel_print(ctx, "default", panel_content, panel_render);
    panel_print(ctx, "themes", themes_panel_content, themes_panel_render);
    panel_print(ctx, "nav_menus", nav_menus_panel_content, panel_render);
}

/// `WP_Customize_Manager::render_section_templates()`.
pub(crate) fn render_section_templates(ctx: &Ctx) {
    section_print(ctx, "default", section_render);
    section_print(ctx, "sidebar", section_render);
    section_print(ctx, "themes", themes_section_render);
}

type Printer = fn(&Ctx);

/// The `foreach ( $this->registered_control_types … ) print_template()` loop: every
/// temporary control instance counts towards `WP_Customize_Control::$instance_count`.
fn print_control_type_templates(ctx: &Ctx) {
    let simple: [(&str, Printer); 10] = [
        ("color", ctl_color),
        ("media", ctl_media),
        ("upload", ctl_media),
        ("image", ctl_media),
        ("background", ctl_media),
        ("background_position", ctl_background_position),
        ("cropped_image", ctl_media),
        ("site_icon", ctl_site_icon),
        ("theme", ctl_theme),
        ("code_editor", ctl_code_editor),
    ];
    for (kind, f) in simple {
        next_control_instance(ctx);
        control_print(ctx, kind, f);
    }
    let n = next_control_instance(ctx);
    control_print(ctx, "date_time", |ctx| ctl_date_time(ctx, n));
    let menus: [(&str, Printer); 5] = [
        ("nav_menu", ctl_nav_menu),
        ("nav_menu_name", ctl_nav_menu_name),
        ("nav_menu_locations", ctl_nav_menu_locations),
        ("nav_menu_auto_add", ctl_nav_menu_auto_add),
        ("nav_menu_item", ctl_nav_menu_item),
    ];
    for (kind, f) in menus {
        next_control_instance(ctx);
        control_print(ctx, kind, f);
    }
}

/// `content_template()` (class-wp-customize-panel.php).
pub(crate) fn panel_content(ctx: &Ctx) {
    e(ctx, "\t\t<li class=\"panel-meta customize-info accordion-section <# if ( ! data.description ) { #> cannot-expand<# } #>\">\n\t\t\t<button class=\"customize-panel-back\" tabindex=\"-1\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Back"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t<span class=\"preview-notice\">\n\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "You are customizing %s"), &["<strong class=\"panel-title\">{{ data.title }}</strong>"]));
    e(ctx, "\t\t\t\t</span>\n\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"customize-help-toggle dashicons dashicons-editor-help\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Help"));
    e(ctx, "\t\t\t\t\t</span></button>\n\t\t\t\t<# } #>\n\t\t\t</div>\n\t\t\t<# if ( data.description ) { #>\n\t\t\t\t<div class=\"description customize-panel-description\">\n\t\t\t\t\t{{{ data.description }}}\n\t\t\t\t</div>\n\t\t\t<# } #>\n\n\t\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t</li>\n\t\t");
}

/// `render_template()` (class-wp-customize-panel.php).
pub(crate) fn panel_render(ctx: &Ctx) {
    e(ctx, "\t\t<li id=\"accordion-panel-{{ data.id }}\" class=\"accordion-section control-section control-panel control-panel-{{ data.type }}\">\n\t\t\t<h3 class=\"accordion-section-title\">\n\t\t\t\t<button type=\"button\" class=\"accordion-trigger\" aria-expanded=\"false\" aria-controls=\"{{ data.id }}-content\">\n\t\t\t\t\t{{ data.title }}\n\t\t\t\t</button>\n\t\t\t</h3>\n\t\t\t<ul class=\"accordion-sub-container control-panel-content\" id=\"{{ data.id }}-content\"></ul>\n\t\t</li>\n\t\t");
}

/// `content_template()` (class-wp-customize-themes-panel.php).
pub(crate) fn themes_panel_content(ctx: &Ctx) {
    e(ctx, "\t\t<li class=\"panel-meta customize-info accordion-section <# if ( ! data.description ) { #> cannot-expand<# } #>\">\n\t\t\t<button class=\"customize-panel-back\" tabindex=\"-1\" type=\"button\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Back"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t<span class=\"preview-notice\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "You are browsing %s"), &[&format!("<strong class=\"panel-title\">{}</strong>", __(ctx, "Themes"))]));
    e(ctx, "\t\t\t\t</span>\n\t\t\t\t");
    if can(ctx, "install_themes") {
    e(ctx, "\t\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t\t<button class=\"customize-help-toggle dashicons dashicons-editor-help\" type=\"button\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Help"));
    e(ctx, "\t\t\t\t\t\t</span></button>\n\t\t\t\t\t<# } #>\n\t\t\t\t");
    }
    e(ctx, "\t\t\t</div>\n\t\t\t");
    if can(ctx, "install_themes") {
    e(ctx, "\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t<div class=\"description customize-panel-description\">\n\t\t\t\t\t\t{{{ data.description }}}\n\t\t\t\t\t</div>\n\t\t\t\t<# } #>\n\t\t\t");
    }
    e(ctx, "\n\t\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t</li>\n\t\t<li class=\"customize-themes-full-container-container\">\n\t\t\t<div class=\"customize-themes-full-container\">\n\t\t\t\t<div class=\"customize-themes-notifications\"></div>\n\t\t\t</div>\n\t\t</li>\n\t\t");
}

/// `render_template()` (class-wp-customize-themes-panel.php).
pub(crate) fn themes_panel_render(ctx: &Ctx) {
    e(ctx, "\t\t<li id=\"accordion-section-{{ data.id }}\" class=\"accordion-section control-panel-themes\">\n\t\t\t<h3 class=\"accordion-section-title\">\n\t\t\t\t");
    if is_theme_active(ctx) {
        e(ctx, &format!("<span class=\"customize-action\">{}</span> {{{{ data.title }}}}", __(ctx, "Active theme")));
    } else {
        e(ctx, &format!("<span class=\"customize-action\">{}</span> {{{{ data.title }}}}", __(ctx, "Previewing theme")));
    }
    e(ctx, "\t\t\t\t");
    if can(ctx, "switch_themes") {
    e(ctx, "\t\t\t\t\t<button type=\"button\" class=\"button change-theme\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Change theme"));
    e(ctx, "\">");
    e(ctx, &_x(ctx, "Change", "theme"));
    e(ctx, "</button>\n\t\t\t\t");
    }
    e(ctx, "\t\t\t</h3>\n\t\t\t<ul class=\"accordion-sub-container control-panel-content\"></ul>\n\t\t</li>\n\t\t");
}

/// `content_template()` (class-wp-customize-nav-menus-panel.php).
pub(crate) fn nav_menus_panel_content(ctx: &Ctx) {
    e(ctx, "\t\t<li class=\"panel-meta customize-info accordion-section <# if ( ! data.description ) { #> cannot-expand<# } #>\">\n\t\t\t<button type=\"button\" class=\"customize-panel-back\" tabindex=\"-1\">\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Back"));
    e(ctx, "\t\t\t\t</span>\n\t\t\t</button>\n\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t<span class=\"preview-notice\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "You are customizing %s"), &["<strong class=\"panel-title\">{{ data.title }}</strong>"]));
    e(ctx, "\t\t\t\t</span>\n\t\t\t\t<button type=\"button\" class=\"customize-help-toggle dashicons dashicons-editor-help\" aria-expanded=\"false\">\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Help"));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</button>\n\t\t\t\t<button type=\"button\" class=\"customize-screen-options-toggle\" aria-expanded=\"false\">\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Menu Options"));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</button>\n\t\t\t</div>\n\t\t\t<# if ( data.description ) { #>\n\t\t\t<div class=\"description customize-panel-description\">{{{ data.description }}}</div>\n\t\t\t<# } #>\n\t\t\t<div id=\"screen-options-wrap\">\n\t\t\t\t");
    nav_menus_render_screen_options(ctx);
    e(ctx, "\t\t\t</div>\n\t\t</li>\n\t\t");
    e(ctx, "\t\t<li class=\"customize-control-title customize-section-title-nav_menus-heading\">");
    e(ctx, &__(ctx, "Menus"));
    e(ctx, "</li>\n\t\t");
}

/// `render_template()` (class-wp-customize-section.php).
pub(crate) fn section_render(ctx: &Ctx) {
    e(ctx, "\t\t<li id=\"accordion-section-{{ data.id }}\" class=\"accordion-section control-section control-section-{{ data.type }}\">\n\t\t\t<h3 class=\"accordion-section-title\">\n\t\t\t\t<button type=\"button\" class=\"accordion-trigger\" aria-expanded=\"false\" aria-controls=\"{{ data.id }}-content\">\n\t\t\t\t\t{{ data.title }}\n\t\t\t\t</button>\n\t\t\t</h3>\n\t\t\t<ul class=\"accordion-section-content\" id=\"{{ data.id }}-content\">\n\t\t\t\t<li class=\"customize-section-description-container section-meta <# if ( data.description_hidden ) { #>customize-info<# } #>\">\n\t\t\t\t\t<div class=\"customize-section-title\">\n\t\t\t\t\t\t<button class=\"customize-section-back\" tabindex=\"-1\">\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Back"));
    e(ctx, "\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t</button>\n\t\t\t\t\t\t<h3>\n\t\t\t\t\t\t\t<span class=\"customize-action\">\n\t\t\t\t\t\t\t\t{{{ data.customizeAction }}}\n\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t\t{{ data.title }}\n\t\t\t\t\t\t</h3>\n\t\t\t\t\t\t<# if ( data.description && data.description_hidden ) { #>\n\t\t\t\t\t\t\t<button type=\"button\" class=\"customize-help-toggle dashicons dashicons-editor-help\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Help"));
    e(ctx, "\t\t\t\t\t\t\t</span></button>\n\t\t\t\t\t\t\t<div class=\"description customize-section-description\">\n\t\t\t\t\t\t\t\t{{{ data.description }}}\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t<# } #>\n\n\t\t\t\t\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t\t\t\t</div>\n\n\t\t\t\t\t<# if ( data.description && ! data.description_hidden ) { #>\n\t\t\t\t\t\t<div class=\"description customize-section-description\">\n\t\t\t\t\t\t\t{{{ data.description }}}\n\t\t\t\t\t\t</div>\n\t\t\t\t\t<# } #>\n\t\t\t\t</li>\n\t\t\t</ul>\n\t\t</li>\n\t\t");
}

/// `render_template()` (class-wp-customize-themes-section.php).
pub(crate) fn themes_section_render(ctx: &Ctx) {
    e(ctx, "\t\t<li id=\"accordion-section-{{ data.id }}\" class=\"theme-section\">\n\t\t\t<button type=\"button\" class=\"customize-themes-section-title themes-section-{{ data.id }}\">{{ data.title }}</button>\n\t\t\t");
    if can(ctx, "install_themes") {
    e(ctx, "\t\t\t");
    }
    e(ctx, "\t\t\t<div class=\"customize-themes-section themes-section-{{ data.id }} control-section-content themes-php\">\n\t\t\t\t<div class=\"theme-overlay\" tabindex=\"0\" role=\"dialog\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Theme Details"));
    e(ctx, "\"></div>\n\t\t\t\t<div class=\"theme-browser rendered\">\n\t\t\t\t\t<div class=\"customize-preview-header themes-filter-bar\">\n\t\t\t\t\t\t");
    themes_section_filter_bar(ctx);
    e(ctx, "\t\t\t\t\t</div>\n\t\t\t\t\t");
    themes_section_filter_drawer(ctx);
    e(ctx, "\t\t\t\t\t<div class=\"error unexpected-error\" style=\"display: none; \">\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>."), &[&__(ctx, "https://wordpress.org/support/forums/")]));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t</div>\n\t\t\t\t\t<ul class=\"themes\">\n\t\t\t\t\t</ul>\n\t\t\t\t\t<p class=\"no-themes\">");
    e(ctx, &__(ctx, "No themes found. Try a different search."));
    e(ctx, "</p>\n\t\t\t\t\t<p class=\"no-themes-local\">\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "No themes found. Try a different search, or %s."), &[&sprintf("<button type=\"button\" class=\"button-link search-dotorg-themes\">%s</button>", &[&__(ctx, "Search WordPress.org themes")])]));
    e(ctx, "\t\t\t\t\t</p>\n\t\t\t\t\t<p class=\"spinner\"></p>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</li>\n\t\t");
}

/// `filter_bar_content_template()` (class-wp-customize-themes-section.php).
pub(crate) fn themes_section_filter_bar(ctx: &Ctx) {
    e(ctx, "\t\t<button type=\"button\" class=\"button button-primary customize-section-back customize-themes-mobile-back\">");
    e(ctx, &__(ctx, "Go to theme sources"));
    e(ctx, "</button>\n\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<div class=\"themes-filter-container\">\n\t\t\t\t<label for=\"wp-filter-search-input-{{ data.id }}\">");
    e(ctx, &__(ctx, "Search themes"));
    e(ctx, "</label>\n\t\t\t\t<div class=\"search-form-input\">\n\t\t\t\t\t<input type=\"search\" id=\"wp-filter-search-input-{{ data.id }}\" aria-describedby=\"{{ data.id }}-live-search-desc\" class=\"wp-filter-search\">\n\t\t\t\t\t<div class=\"search-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<span id=\"{{ data.id }}-live-search-desc\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "The search results will be updated as you type."));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } else { #>\n\t\t\t<div class=\"themes-filter-container\">\n\t\t\t\t<label for=\"{{ data.id }}-themes-filter\">");
    e(ctx, &__(ctx, "Search themes"));
    e(ctx, "</label>\n\t\t\t\t<div class=\"search-form-input\">\n\t\t\t\t\t<input type=\"search\" id=\"{{ data.id }}-themes-filter\" aria-describedby=\"{{ data.id }}-live-search-desc\" class=\"wp-filter-search wp-filter-search-themes\" />\n\t\t\t\t\t<div class=\"search-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<span id=\"{{ data.id }}-live-search-desc\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "The search results will be updated as you type."));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } #>\n\t\t<div class=\"filter-themes-wrapper\">\n\t\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<button type=\"button\" class=\"button feature-filter-toggle\">\n\t\t\t\t<span class=\"filter-count-0\">");
    e(ctx, &__(ctx, "Filter themes"));
    e(ctx, "</span><span class=\"filter-count-filters\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Filter themes (%s)"), &["<span class=\"theme-filter-count\">0</span>"]));
    e(ctx, "\t\t\t\t</span>\n\t\t\t</button>\n\t\t\t<# } #>\n\t\t\t<div class=\"filter-themes-count\">\n\t\t\t\t<span class=\"themes-displayed\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "%s themes"), &["<span class=\"theme-count\">0</span>"]));
    e(ctx, "\t\t\t\t</span>\n\t\t\t</div>\n\t\t</div>\n\t\t");
}

/// `filter_drawer_content_template()` (class-wp-customize-themes-section.php).
pub(crate) fn themes_section_filter_drawer(ctx: &Ctx) {
    let feature_list = crate::theme_install_screen::get_theme_feature_list();
    e(ctx, "\t\t<# if ( 'wporg' === data.action ) { #>\n\t\t\t<div class=\"filter-drawer filter-details\">\n\t\t\t\t");
    for (feature_name, features) in &feature_list {
    e(ctx, "\t\t\t\t\t<fieldset class=\"filter-group\">\n\t\t\t\t\t\t<legend>");
    e(ctx, &esc_html(ctx, &__(ctx, feature_name)));
    e(ctx, "</legend>\n\t\t\t\t\t\t<div class=\"filter-group-feature\">\n\t\t\t\t\t\t\t");
    for (feature, fname) in features {
    e(ctx, "\t\t\t\t\t\t\t\t<input type=\"checkbox\" id=\"filter-id-");
    e(ctx, &esc_attr(ctx, feature));
    e(ctx, "\" value=\"");
    e(ctx, &esc_attr(ctx, feature));
    e(ctx, "\" />\n\t\t\t\t\t\t\t\t<label for=\"filter-id-");
    e(ctx, &esc_attr(ctx, feature));
    e(ctx, "\">");
    e(ctx, &esc_html(ctx, &__(ctx, fname)));
    e(ctx, "</label>\n\t\t\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t\t\t</div>\n\t\t\t\t\t</fieldset>\n\t\t\t\t");
    }
    e(ctx, "\t\t\t</div>\n\t\t<# } #>\n\t\t");
}

/// `content_template()` (class-wp-customize-color-control.php).
pub(crate) fn ctl_color(ctx: &Ctx) {
    e(ctx, "\t\t<#\n\t\tvar defaultValue = '#RRGGBB',\n\t\t\tdefaultValueAttr = '',\n\t\t\tinputId = _.uniqueId( 'customize-color-control-input-' ),\n\t\t\tisHueSlider = data.mode === 'hue';\n\n\t\tif ( data.defaultValue && _.isString( data.defaultValue ) && ! isHueSlider ) {\n\t\t\tif ( '#' !== data.defaultValue.substring( 0, 1 ) ) {\n\t\t\t\tdefaultValue = '#' + data.defaultValue;\n\t\t\t} else {\n\t\t\t\tdefaultValue = data.defaultValue;\n\t\t\t}\n\t\t\tdefaultValueAttr = ' data-default-color=' + defaultValue; // Quotes added automatically.\n\t\t}\n\t\t#>\n\t\t<# if ( data.label ) { #>\n\t\t\t<span class=\"customize-control-title\">{{{ data.label }}}</span>\n\t\t<# } #>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t<# } #>\n\t\t<div class=\"customize-control-content\">\n\t\t\t<label for=\"{{ inputId }}\"><span class=\"screen-reader-text\">{{{ data.label }}}</span></label>\n\t\t\t<# if ( isHueSlider ) { #>\n\t\t\t\t<input id=\"{{ inputId }}\" class=\"color-picker-hue\" type=\"number\" min=\"1\" max=\"359\" data-type=\"hue\" />\n\t\t\t<# } else { #>\n\t\t\t\t<input id=\"{{ inputId }}\" class=\"color-picker-hex\" type=\"text\" maxlength=\"7\" placeholder=\"{{ defaultValue }}\" {{ defaultValueAttr }} />\n\t\t\t<# } #>\n\t\t</div>\n\t\t");
}

/// `content_template()` (class-wp-customize-media-control.php).
pub(crate) fn ctl_media(ctx: &Ctx) {
    e(ctx, "\t\t<#\n\t\tvar descriptionId = _.uniqueId( 'customize-media-control-description-' );\n\t\tvar describedByAttr = data.description ? ' aria-describedby=\"' + descriptionId + '\" ' : '';\n\t\t#>\n\t\t<# if ( data.label ) { #>\n\t\t\t<span class=\"customize-control-title\">{{ data.label }}</span>\n\t\t<# } #>\n\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span id=\"{{ descriptionId }}\" class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t<# } #>\n\n\t\t<# if ( data.attachment && data.attachment.id ) { #>\n\t\t\t<div class=\"attachment-media-view attachment-media-view-{{ data.attachment.type }} {{ data.attachment.orientation }}\">\n\t\t\t\t<div class=\"thumbnail thumbnail-{{ data.attachment.type }}\">\n\t\t\t\t\t<# if ( 'image' === data.attachment.type && data.attachment.sizes && data.attachment.sizes.medium ) { #>\n\t\t\t\t\t\t<img class=\"attachment-thumb\" src=\"{{ data.attachment.sizes.medium.url }}\" draggable=\"false\" alt=\"\" />\n\t\t\t\t\t<# } else if ( 'image' === data.attachment.type && data.attachment.sizes && data.attachment.sizes.full ) { #>\n\t\t\t\t\t\t<img class=\"attachment-thumb\" src=\"{{ data.attachment.sizes.full.url }}\" draggable=\"false\" alt=\"\" />\n\t\t\t\t\t<# } else if ( 'audio' === data.attachment.type ) { #>\n\t\t\t\t\t\t<# if ( data.attachment.image && data.attachment.image.src && data.attachment.image.src !== data.attachment.icon ) { #>\n\t\t\t\t\t\t\t<img src=\"{{ data.attachment.image.src }}\" class=\"thumbnail\" draggable=\"false\" alt=\"\" />\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<img src=\"{{ data.attachment.icon }}\" class=\"attachment-thumb type-icon\" draggable=\"false\" alt=\"\" />\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<p class=\"attachment-meta attachment-meta-title\">&#8220;{{ data.attachment.title }}&#8221;</p>\n\t\t\t\t\t\t<# if ( data.attachment.album || data.attachment.meta.album ) { #>\n\t\t\t\t\t\t<p class=\"attachment-meta\"><em>{{ data.attachment.album || data.attachment.meta.album }}</em></p>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<# if ( data.attachment.artist || data.attachment.meta.artist ) { #>\n\t\t\t\t\t\t<p class=\"attachment-meta\">{{ data.attachment.artist || data.attachment.meta.artist }}</p>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<audio style=\"visibility: hidden\" controls class=\"wp-audio-shortcode\" width=\"100%\" preload=\"none\">\n\t\t\t\t\t\t\t<source type=\"{{ data.attachment.mime }}\" src=\"{{ data.attachment.url }}\" />\n\t\t\t\t\t\t</audio>\n\t\t\t\t\t<# } else if ( 'video' === data.attachment.type ) { #>\n\t\t\t\t\t\t<div class=\"wp-media-wrapper wp-video\">\n\t\t\t\t\t\t\t<video controls=\"controls\" class=\"wp-video-shortcode\" preload=\"metadata\"\n\t\t\t\t\t\t\t\t<# if ( data.attachment.image && data.attachment.image.src !== data.attachment.icon ) { #>poster=\"{{ data.attachment.image.src }}\"<# } #>>\n\t\t\t\t\t\t\t\t<source type=\"{{ data.attachment.mime }}\" src=\"{{ data.attachment.url }}\" />\n\t\t\t\t\t\t\t</video>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<img class=\"attachment-thumb type-icon icon\" src=\"{{ data.attachment.icon }}\" draggable=\"false\" alt=\"\" />\n\t\t\t\t\t\t<p class=\"attachment-title\">{{ data.attachment.title }}</p>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t\t<div class=\"actions\">\n\t\t\t\t\t<# if ( data.canUpload ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"button remove-button\">{{ data.button_labels.remove }}</button>\n\t\t\t\t\t<button type=\"button\" class=\"button upload-button control-focus\" {{{ describedByAttr }}}>{{ data.button_labels.change }}</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } else { #>\n\t\t\t<div class=\"attachment-media-view\">\n\t\t\t\t<# if ( data.canUpload ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"upload-button button\" {{{ describedByAttr }}}>{{ data.button_labels.select }}</button>\n\t\t\t\t<# } #>\n\t\t\t\t<div class=\"actions\">\n\t\t\t\t\t<# if ( data.defaultAttachment ) { #>\n\t\t\t\t\t\t<button type=\"button\" class=\"button default-button\">{{ data.button_labels['default'] }}</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } #>\n\t\t");
}

/// `content_template()` (class-wp-customize-background-position-control.php).
pub(crate) fn ctl_background_position(ctx: &Ctx) {
    let options = [
        [("left top", __(ctx, "Top Left"), "dashicons dashicons-arrow-left-alt"), ("center top", __(ctx, "Top"), "dashicons dashicons-arrow-up-alt"), ("right top", __(ctx, "Top Right"), "dashicons dashicons-arrow-right-alt")],
        [("left center", __(ctx, "Left"), "dashicons dashicons-arrow-left-alt"), ("center center", __(ctx, "Center"), "background-position-center-icon"), ("right center", __(ctx, "Right"), "dashicons dashicons-arrow-right-alt")],
        [("left bottom", __(ctx, "Bottom Left"), "dashicons dashicons-arrow-left-alt"), ("center bottom", __(ctx, "Bottom"), "dashicons dashicons-arrow-down-alt"), ("right bottom", __(ctx, "Bottom Right"), "dashicons dashicons-arrow-right-alt")],
    ];
    e(ctx, "\t\t<# if ( data.label ) { #>\n\t\t\t<span class=\"customize-control-title\">{{{ data.label }}}</span>\n\t\t<# } #>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t<# } #>\n\t\t<div class=\"customize-control-content\">\n\t\t\t<fieldset>\n\t\t\t\t<legend class=\"screen-reader-text\"><span>\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Image Position"));
    e(ctx, "\t\t\t\t</span></legend>\n\t\t\t\t<div class=\"background-position-control\">\n\t\t\t\t");
    for group in &options {
    e(ctx, "\t\t\t\t\t<div class=\"button-group\">\n\t\t\t\t\t");
    for (value, label, icon) in group {
    e(ctx, "\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t<input class=\"ui-helper-hidden-accessible\" name=\"background-position\" type=\"radio\" value=\"");
    e(ctx, &esc_attr(ctx, value));
    e(ctx, "\">\n\t\t\t\t\t\t\t<span class=\"button display-options position\"><span class=\"");
    e(ctx, &esc_attr(ctx, icon));
    e(ctx, "\" aria-hidden=\"true\"></span></span>\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">");
    e(ctx, label);
    e(ctx, "</span>\n\t\t\t\t\t\t</label>\n\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t\t</div>\n\t\t\t\t");
    }
    e(ctx, "\t\t\t\t</div>\n\t\t\t</fieldset>\n\t\t</div>\n\t\t");
}

/// `content_template()` (class-wp-customize-site-icon-control.php).
pub(crate) fn ctl_site_icon(ctx: &Ctx) {
    e(ctx, "\t\t<# if ( data.label ) { #>\n\t\t\t<span class=\"customize-control-title\">{{ data.label }}</span>\n\t\t<# } #>\n\n\t\t<# if ( data.attachment && data.attachment.id ) { #>\n\t\t\t<div class=\"attachment-media-view\">\n\t\t\t\t<# if ( data.attachment.sizes ) { #>\n\t\t\t\t\t<style>\n\t\t\t\t\t\t:root{\n\t\t\t\t\t\t\t--site-icon-url: url( '{{ data.attachment.sizes.full ? data.attachment.sizes.full.url : data.attachment.url }}' );\n\t\t\t\t\t\t}\n\t\t\t\t\t</style>\n\t\t\t\t\t<div class=\"site-icon-preview customizer\">\n\t\t\t\t\t\t<div class=\"direction-wrap\">\n\t\t\t\t\t\t\t<img src=\"{{ data.attachment.sizes.full ? data.attachment.sizes.full.url : data.attachment.url }}\" class=\"app-icon-preview\" alt=\"{{\n\t\t\t\t\t\t\t\tdata.attachment.alt ?\n\t\t\t\t\t\t\t\t\twp.i18n.sprintf(\n\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &wp_json_encode(&json!(__(ctx, "App icon preview: Current image: %s"))));
    e(ctx, "\t\t\t\t\t\t\t\t\t\t,\n\t\t\t\t\t\t\t\t\t\tdata.attachment.alt\n\t\t\t\t\t\t\t\t\t) :\n\t\t\t\t\t\t\t\t\twp.i18n.sprintf(\n\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &wp_json_encode(&json!(__(ctx, "App icon preview: The current image has no alternative text. The file name is: %s"))));
    e(ctx, "\t\t\t\t\t\t\t\t\t\t,\n\t\t\t\t\t\t\t\t\t\tdata.attachment.filename\n\t\t\t\t\t\t\t\t\t)\n\t\t\t\t\t\t\t}}\" />\n\t\t\t\t\t\t\t<div class=\"site-icon-preview-browser\">\n\t\t\t\t\t\t\t\t<svg role=\"img\" aria-hidden=\"true\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" class=\"browser-buttons\"><path fill-rule=\"evenodd\" clip-rule=\"evenodd\" d=\"M0 20a6 6 0 1 1 12 0 6 6 0 0 1-12 0Zm18 0a6 6 0 1 1 12 0 6 6 0 0 1-12 0Zm24-6a6 6 0 1 0 0 12 6 6 0 0 0 0-12Z\" /></svg>\n\t\t\t\t\t\t\t\t<div class=\"site-icon-preview-tab\">\n\t\t\t\t\t\t\t\t\t<img src=\"{{ data.attachment.sizes.full ? data.attachment.sizes.full.url : data.attachment.url }}\" class=\"browser-icon-preview\" alt=\"{{\n\t\t\t\t\t\t\t\t\t\tdata.attachment.alt ?\n\t\t\t\t\t\t\t\t\t\t\twp.i18n.sprintf(\n\t\t\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &wp_json_encode(&json!(__(ctx, "Browser icon preview: Current image: %s"))));
    e(ctx, "\t\t\t\t\t\t\t\t\t\t\t\t,\n\t\t\t\t\t\t\t\t\t\t\t\tdata.attachment.alt\n\t\t\t\t\t\t\t\t\t\t\t) :\n\t\t\t\t\t\t\t\t\t\t\twp.i18n.sprintf(\n\t\t\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &wp_json_encode(&json!(__(ctx, "Browser icon preview: The current image has no alternative text. The file name is: %s"))));
    e(ctx, "\t\t\t\t\t\t\t\t\t\t\t\t,\n\t\t\t\t\t\t\t\t\t\t\t\tdata.attachment.filename\n\t\t\t\t\t\t\t\t\t\t\t)\n\t\t\t\t\t\t\t\t\t}}\" />\n\t\t\t\t\t\t\t\t\t<div class=\"site-icon-preview-site-title\" aria-hidden=\"true\"><# print( '");
    e(ctx, &esc_js(ctx, &get_option_str(ctx, "blogname")));
    e(ctx, "' ) #></div>\n\t\t\t\t\t\t\t\t\t\t<svg role=\"img\" aria-hidden=\"true\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" class=\"close-button\">\n\t\t\t\t\t\t\t\t\t\t\t<path d=\"M12 13.0607L15.7123 16.773L16.773 15.7123L13.0607 12L16.773 8.28772L15.7123 7.22706L12 10.9394L8.28771 7.22705L7.22705 8.28771L10.9394 12L7.22706 15.7123L8.28772 16.773L12 13.0607Z\" />\n\t\t\t\t\t\t\t\t\t\t</svg>\n\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t</div>\n\t\t\t\t<# } #>\n\t\t\t\t<div class=\"actions\">\n\t\t\t\t\t<# if ( data.canUpload ) { #>\n\t\t\t\t\t\t<button type=\"button\" class=\"button remove-button\">");
    e(ctx, &__(ctx, "Remove"));
    e(ctx, "</button>\n\t\t\t\t\t\t<button type=\"button\" class=\"button upload-button\">");
    e(ctx, &__(ctx, "Change image"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } else { #>\n\t\t\t<div class=\"attachment-media-view\">\n\t\t\t\t<# if ( data.canUpload ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"upload-button button\">");
    e(ctx, &__(ctx, "Select Site Icon"));
    e(ctx, "</button>\n\t\t\t\t<# } #>\n\t\t\t\t<div class=\"actions\">\n\t\t\t\t\t<# if ( data.defaultAttachment ) { #>\n\t\t\t\t\t\t<button type=\"button\" class=\"button default-button\">");
    e(ctx, &__(ctx, "Default"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t<# } #>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t<# } #>\n\t\t");
}

/// `content_template()` (class-wp-customize-theme-control.php).
pub(crate) fn ctl_theme(ctx: &Ctx) {
    let details_label = sprintf(&__(ctx, "Details for theme: %s"), &["{{ data.theme.name }}"]);
    let customize_label = sprintf(&__(ctx, "Customize theme: %s"), &["{{ data.theme.name }}"]);
    let preview_label = sprintf(&__(ctx, "Live preview theme: %s"), &["{{ data.theme.name }}"]);
    let install_label = sprintf(&__(ctx, "Install and preview theme: %s"), &["{{ data.theme.name }}"]);
    e(ctx, "\t\t<# if ( data.theme.active ) { #>\n\t\t\t<div class=\"theme active\" tabindex=\"0\" aria-describedby=\"{{ data.section }}-{{ data.theme.id }}-action\">\n\t\t<# } else { #>\n\t\t\t<div class=\"theme\" tabindex=\"0\" aria-describedby=\"{{ data.section }}-{{ data.theme.id }}-action\">\n\t\t<# } #>\n\n\t\t\t<# if ( data.theme.screenshot && data.theme.screenshot[0] ) { #>\n\t\t\t\t<div class=\"theme-screenshot\">\n\t\t\t\t\t<img data-src=\"{{ data.theme.screenshot[0] }}?ver={{ data.theme.version }}\" alt=\"\" />\n\t\t\t\t</div>\n\t\t\t<# } else { #>\n\t\t\t\t<div class=\"theme-screenshot blank\"></div>\n\t\t\t<# } #>\n\n\t\t\t<span class=\"more-details theme-details\" id=\"{{ data.section }}-{{ data.theme.id }}-action\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &details_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Theme Details"));
    e(ctx, "</span>\n\n\t\t\t<div class=\"theme-author\">\n\t\t\t");
    e(ctx, &sprintf(&_x(ctx, "By %s", "theme author"), &["{{ data.theme.author }}"]));
    e(ctx, "\t\t\t</div>\n\n\t\t\t<# if ( 'installed' === data.theme.type && data.theme.hasUpdate ) { #>\n\t\t\t\t<# if ( data.theme.updateResponse.compatibleWP && data.theme.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t<div class=\"update-message notice inline notice-warning notice-alt\" data-slug=\"{{ data.theme.id }}\">\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "New version available. %s"), &[&format!("<button class=\"button-link update-theme\" type=\"button\">{}</button>", __(ctx, "Update now"))]));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t</div>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t<div class=\"update-message notice inline notice-error notice-alt\" data-slug=\"{{ data.theme.id }}\">\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t<# if ( ! data.theme.updateResponse.compatibleWP && ! data.theme.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your versions of WordPress and PHP."), &["{{{ data.theme.name }}}"]));
    e(ctx, &update_links(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t\t\t<# } else if ( ! data.theme.updateResponse.compatibleWP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your version of WordPress."), &["{{{ data.theme.name }}}"]));
    e(ctx, &update_links(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t\t\t<# } else if ( ! data.theme.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your version of PHP."), &["{{{ data.theme.name }}}"]));
    e(ctx, &update_links(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t</p>\n\t\t\t\t\t</div>\n\t\t\t\t<# } #>\n\t\t\t<# } #>\n\n\t\t\t<# if ( ! data.theme.compatibleWP || ! data.theme.compatiblePHP ) { #>\n\t\t\t\t<div class=\"notice notice-error notice-alt\"><p>\n\t\t\t\t\t<# if ( ! data.theme.compatibleWP && ! data.theme.compatiblePHP ) { #>\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your versions of WordPress and PHP."));
    e(ctx, &update_links(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t<# } else if ( ! data.theme.compatibleWP ) { #>\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your version of WordPress."));
    e(ctx, &update_links(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t<# } else if ( ! data.theme.compatiblePHP ) { #>\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your version of PHP."));
    e(ctx, &update_links(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t<# } #>\n\t\t\t\t</p></div>\n\t\t\t<# } #>\n\n\t\t\t<# if ( data.theme.active ) { #>\n\t\t\t\t<div class=\"theme-id-container\">\n\t\t\t\t\t<h3 class=\"theme-name\" id=\"{{ data.section }}-{{ data.theme.id }}-name\">\n\t\t\t\t\t\t<span>");
    e(ctx, &_x(ctx, "Previewing:", "theme"));
    e(ctx, "</span> {{ data.theme.name }}\n\t\t\t\t\t</h3>\n\t\t\t\t\t<div class=\"theme-actions\">\n\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary customize-theme\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &customize_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Customize"));
    e(ctx, "</button>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t\t");
    installed_notice(ctx);
    e(ctx, "\t\t\t<# } else if ( 'installed' === data.theme.type ) { #>\n\t\t\t\t<# if ( data.theme.blockTheme ) { #>\n\t\t\t\t\t<div class=\"theme-id-container\">\n\t\t\t\t\t\t<h3 class=\"theme-name\" id=\"{{ data.section }}-{{ data.theme.id }}-name\">{{ data.theme.name }}</h3>\n\t\t\t\t\t\t<div class=\"theme-actions\">\n\t\t\t\t\t\t\t<# if ( data.theme.actions.activate ) { #>\n\t\t\t\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t\t\t\t<a href=\"{{{ data.theme.actions.activate }}}\" class=\"button button-primary activate\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t</div>\n\t\t\t\t\t");
    let mut customizer_not_supported_message = __(ctx, "This theme doesn't support Customizer.");
    e(ctx, "\t\t\t\t\t<# if ( data.theme.actions.activate ) { #>\n\t\t\t\t\t\t");
    customizer_not_supported_message.push_str(&format!(" {}", sprintf(&__(ctx, "However, you can still <a href=\"%s\">activate this theme</a>, and use the Site Editor to customize it."), &["{{{ data.theme.actions.activate }}}"])));
    e(ctx, "\t\t\t\t\t<# } #>\n\n\t\t\t\t\t");
    wp_admin_notice(ctx, &customizer_not_supported_message, &NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into()], ..Default::default() });
    e(ctx, "\t\t\t\t<# } else { #>\n\t\t\t\t\t<div class=\"theme-id-container\">\n\t\t\t\t\t\t<h3 class=\"theme-name\" id=\"{{ data.section }}-{{ data.theme.id }}-name\">{{ data.theme.name }}</h3>\n\t\t\t\t\t\t<div class=\"theme-actions\">\n\t\t\t\t\t\t\t<# if ( data.theme.compatibleWP && data.theme.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary preview-theme\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &preview_label));
    e(ctx, "\" data-slug=\"{{ data.theme.id }}\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary disabled\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &preview_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t</div>\n\t\t\t\t\t");
    installed_notice(ctx);
    e(ctx, "\t\t\t\t<# } #>\n\t\t\t<# } else { #>\n\t\t\t\t<div class=\"theme-id-container\">\n\t\t\t\t\t<h3 class=\"theme-name\" id=\"{{ data.section }}-{{ data.theme.id }}-name\">{{ data.theme.name }}</h3>\n\t\t\t\t\t<div class=\"theme-actions\">\n\t\t\t\t\t\t<# if ( data.theme.compatibleWP && data.theme.compatiblePHP ) { #>\n\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary theme-install preview\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &install_label));
    e(ctx, "\" data-slug=\"{{ data.theme.id }}\" data-name=\"{{ data.theme.name }}\">");
    e(ctx, &__(ctx, "Install &amp; Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary disabled\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &install_label));
    e(ctx, "\" disabled>");
    e(ctx, &__(ctx, "Install &amp; Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t<# } #>\n\t\t</div>\n\t\t");
}

/// `content_template()` (class-wp-customize-code-editor-control.php).
pub(crate) fn ctl_code_editor(ctx: &Ctx) {
    e(ctx, "\t\t<# var elementIdPrefix = 'el' + String( Math.random() ); #>\n\t\t<# if ( data.label ) { #>\n\t\t\t<label for=\"{{ elementIdPrefix }}_editor\" class=\"customize-control-title\">\n\t\t\t\t{{ data.label }}\n\t\t\t</label>\n\t\t<# } #>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t<# } #>\n\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t<textarea id=\"{{ elementIdPrefix }}_editor\"\n\t\t\t<# _.each( _.extend( { 'class': 'code' }, data.input_attrs ), function( value, key ) { #>\n\t\t\t\t{{{ key }}}=\"{{ value }}\"\n\t\t\t<# }); #>\n\t\t\t></textarea>\n\t\t");
}

/// `content_template()` (class-wp-customize-date-time-control.php).
pub(crate) fn ctl_date_time(ctx: &Ctx, instance_number: i64) {
    let data = date_time_template_data(ctx, instance_number);
    let timezone_info = date_time_timezone_description(ctx);
    let date_format = date_time_date_format(ctx);
    
    
    e(ctx, "\n\t\t<# _.defaults( data, ");
    e(ctx, &wp_json_encode(&data));
    e(ctx, " ); #>\n\t\t<# var idPrefix = _.uniqueId( 'el' ) + '-'; #>\n\n\t\t<# if ( data.label ) { #>\n\t\t\t<span class=\"customize-control-title\">\n\t\t\t\t{{ data.label }}\n\t\t\t</span>\n\t\t<# } #>\n\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t<# if ( data.description ) { #>\n\t\t\t<span class=\"description customize-control-description\">{{ data.description }}</span>\n\t\t<# } #>\n\t\t<div class=\"date-time-fields {{ data.includeTime ? 'includes-time' : '' }}\">\n\t\t\t<fieldset class=\"day-row\">\n\t\t\t\t<legend class=\"title-day {{ ! data.includeTime ? 'screen-reader-text' : '' }}\">");
    e(ctx, &esc_html__(ctx, "Date"));
    e(ctx, "</legend>\n\t\t\t\t<div class=\"day-fields clear\">\n\t\t\t\t\t");
    ctx.ob_start();
    e(ctx, "\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-month\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Month"));
    e(ctx, "\t\t\t\t\t</label>\n\t\t\t\t\t<select id=\"{{ idPrefix }}date-time-month\" class=\"date-input month\" data-component=\"month\">\n\t\t\t\t\t\t<# _.each( data.month_choices, function( choice ) {\n\t\t\t\t\t\t\tif ( _.isObject( choice ) && ! _.isUndefined( choice.text ) && ! _.isUndefined( choice.value ) ) {\n\t\t\t\t\t\t\t\ttext = choice.text;\n\t\t\t\t\t\t\t\tvalue = choice.value;\n\t\t\t\t\t\t\t}\n\t\t\t\t\t\t\t#>\n\t\t\t\t\t\t\t<option value=\"{{ value }}\" >\n\t\t\t\t\t\t\t\t{{ text }}\n\t\t\t\t\t\t\t</option>\n\t\t\t\t\t\t<# } ); #>\n\t\t\t\t\t</select>\n\t\t\t\t\t");
    let month_field = ctx.ob_get_clean().unwrap_or_default().trim().to_string();
    e(ctx, "\n\t\t\t\t\t");
    ctx.ob_start();
    e(ctx, "\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-day\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Day"));
    e(ctx, "\t\t\t\t\t</label>\n\t\t\t\t\t<input id=\"{{ idPrefix }}date-time-day\" type=\"number\" size=\"2\" autocomplete=\"off\" class=\"date-input day tiny-text\" data-component=\"day\" min=\"1\" max=\"31\" />\n\t\t\t\t\t");
    let day_field = ctx.ob_get_clean().unwrap_or_default().trim().to_string();
    e(ctx, "\n\t\t\t\t\t");
    ctx.ob_start();
    e(ctx, "\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-year\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Year"));
    e(ctx, "\t\t\t\t\t</label>\n\t\t\t\t\t<input id=\"{{ idPrefix }}date-time-year\" type=\"number\" size=\"4\" autocomplete=\"off\" class=\"date-input year tiny-text\" data-component=\"year\" min=\"{{ data.minYear }}\" max=\"{{ data.maxYear }}\">\n\t\t\t\t\t");
    let year_field = ctx.ob_get_clean().unwrap_or_default().trim().to_string();
    e(ctx, "\n\t\t\t\t\t");
    e(ctx, &sprintf(&date_format, &[&year_field, &month_field, &day_field]));
    e(ctx, "\t\t\t\t</div>\n\t\t\t</fieldset>\n\t\t\t<# if ( data.includeTime ) { #>\n\t\t\t\t<fieldset class=\"time-row clear\">\n\t\t\t\t\t<legend class=\"title-time\">");
    e(ctx, &esc_html__(ctx, "Time"));
    e(ctx, "</legend>\n\t\t\t\t\t<div class=\"time-fields clear\">\n\t\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-hour\" class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Hour"));
    e(ctx, "\t\t\t\t\t\t</label>\n\t\t\t\t\t\t<# var maxHour = data.twelveHourFormat ? 12 : 23; #>\n\t\t\t\t\t\t<# var minHour = data.twelveHourFormat ? 1 : 0; #>\n\t\t\t\t\t\t<input id=\"{{ idPrefix }}date-time-hour\" type=\"number\" size=\"2\" autocomplete=\"off\" class=\"date-input hour tiny-text\" data-component=\"hour\" min=\"{{ minHour }}\" max=\"{{ maxHour }}\">\n\t\t\t\t\t\t:\n\t\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-minute\" class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Minute"));
    e(ctx, "\t\t\t\t\t\t</label>\n\t\t\t\t\t\t<input id=\"{{ idPrefix }}date-time-minute\" type=\"number\" size=\"2\" autocomplete=\"off\" class=\"date-input minute tiny-text\" data-component=\"minute\" min=\"0\" max=\"59\">\n\t\t\t\t\t\t<# if ( data.twelveHourFormat ) { #>\n\t\t\t\t\t\t\t<label for=\"{{ idPrefix }}date-time-meridian\" class=\"screen-reader-text\">\n\t\t\t\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Meridian"));
    e(ctx, "\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t\t<select id=\"{{ idPrefix }}date-time-meridian\" class=\"date-input meridian\" data-component=\"meridian\">\n\t\t\t\t\t\t\t\t<option value=\"am\">");
    e(ctx, &esc_html__(ctx, "AM"));
    e(ctx, "</option>\n\t\t\t\t\t\t\t\t<option value=\"pm\">");
    e(ctx, &esc_html__(ctx, "PM"));
    e(ctx, "</option>\n\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<p>");
    e(ctx, &timezone_info);
    e(ctx, "</p>\n\t\t\t\t\t</div>\n\t\t\t\t</fieldset>\n\t\t\t<# } #>\n\t\t</div>\n\t\t");
}

/// `content_template()` (class-wp-customize-nav-menu-control.php).
pub(crate) fn ctl_nav_menu(ctx: &Ctx) {
    let add_items = __(ctx, "Add Items");
    e(ctx, "\t\t<p class=\"new-menu-item-invitation\">\n\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Time to add some links! Click &#8220;%s&#8221; to start putting pages, categories, and custom links in your menu. Add as many things as you would like."), &[&add_items]));
    e(ctx, "\t\t</p>\n\t\t<div class=\"customize-control-nav_menu-buttons\">\n\t\t\t<button type=\"button\" class=\"button add-new-menu-item\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Add or remove menu items"));
    e(ctx, "\" aria-expanded=\"false\" aria-controls=\"available-menu-items\">\n\t\t\t\t");
    e(ctx, &add_items);
    e(ctx, "\t\t\t</button>\n\t\t\t<button type=\"button\" class=\"button-link reorder-toggle\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Reorder menu items"));
    e(ctx, "\" aria-describedby=\"reorder-items-desc-{{ data.menu_id }}\">\n\t\t\t\t<span class=\"reorder\">");
    e(ctx, &__(ctx, "Reorder"));
    e(ctx, "</span>\n\t\t\t\t<span class=\"reorder-done\">");
    e(ctx, &__(ctx, "Done"));
    e(ctx, "</span>\n\t\t\t</button>\n\t\t</div>\n\t\t<p class=\"screen-reader-text\" id=\"reorder-items-desc-{{ data.menu_id }}\">\n\t\t\t");
    e(ctx, &__(ctx, "When in reorder mode, additional controls to reorder menu items will be available in the items list above."));
    e(ctx, "\t\t</p>\n\t\t");
}

/// `content_template()` (class-wp-customize-nav-menu-name-control.php).
pub(crate) fn ctl_nav_menu_name(ctx: &Ctx) {
    e(ctx, "\t\t<label>\n\t\t\t<# if ( data.label ) { #>\n\t\t\t\t<span class=\"customize-control-title\">{{ data.label }}</span>\n\t\t\t<# } #>\n\t\t\t<input type=\"text\" class=\"menu-name-field live-update-section-title\"\n\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\taria-describedby=\"{{ data.section }}-description\"\n\t\t\t\t<# } #>\n\t\t\t\t/>\n\t\t</label>\n\t\t<# if ( data.description ) { #>\n\t\t\t<p id=\"{{ data.section }}-description\">{{ data.description }}</p>\n\t\t<# } #>\n\t\t");
}

/// `content_template()` (class-wp-customize-nav-menu-locations-control.php).
pub(crate) fn ctl_nav_menu_locations(ctx: &Ctx) {
    if theme_supports(ctx, "menus") {
    e(ctx, "\t\t\t<# var elementId; #>\n\t\t\t<ul class=\"menu-location-settings\">\n\t\t\t\t<li class=\"customize-control assigned-menu-locations-title\">\n\t\t\t\t\t<span class=\"customize-control-title\">{{ wp.customize.Menus.data.l10n.locationsTitle }}</span>\n\t\t\t\t\t<# if ( data.isCreating ) { #>\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t");
    e(ctx, &_x(ctx, "Where do you want this menu to appear?", "menu locations"));
    e(ctx, "\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&_x(ctx, "(If you plan to use a menu <a href=\"%1$s\" %2$s>widget%3$s</a>, skip this step.)", "menu locations"), &[&__(ctx, "https://wordpress.org/documentation/article/manage-wordpress-widgets/"), " class=\"external-link\" target=\"_blank\"", &sprintf("<span class=\"screen-reader-text\"> %s</span>", &[&__(ctx, "(opens in a new tab)")])]));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<p>");
    e(ctx, &_x(ctx, "Here&#8217;s where this menu appears. If you would like to change that, pick another location.", "menu locations"));
    e(ctx, "</p>\n\t\t\t\t\t<# } #>\n\t\t\t\t</li>\n\n\t\t\t\t");
    for (location, description) in get_registered_nav_menus(ctx) {
    e(ctx, "\t\t\t\t\t<# elementId = _.uniqueId( 'customize-nav-menu-control-location-' ); #>\n\t\t\t\t\t<li class=\"customize-control customize-control-checkbox assigned-menu-location\">\n\t\t\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t\t\t<input id=\"{{ elementId }}\" type=\"checkbox\" data-menu-id=\"{{ data.menu_id }}\" data-location-id=\"");
    e(ctx, &esc_attr(ctx, &location));
    e(ctx, "\" class=\"menu-location\" />\n\t\t\t\t\t\t\t<label for=\"{{ elementId }}\">\n\t\t\t\t\t\t\t\t");
    e(ctx, &description);
    e(ctx, "\t\t\t\t\t\t\t\t<span class=\"theme-location-set\">\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&_x(ctx, "(Current: %s)", "menu location"), &[&format!("<span class=\"current-menu-location-name-{}\"></span>", esc_attr(ctx, &location))]));
    e(ctx, "\t\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t</span>\n\t\t\t\t\t</li>\n\t\t\t\t");
    }
    e(ctx, "\t\t\t</ul>\n\t\t\t");
    }
}

/// `content_template()` (class-wp-customize-nav-menu-auto-add-control.php).
pub(crate) fn ctl_nav_menu_auto_add(ctx: &Ctx) {
    e(ctx, "\t\t<# var elementId = _.uniqueId( 'customize-nav-menu-auto-add-control-' ); #>\n\t\t<span class=\"customize-control-title\">");
    e(ctx, &__(ctx, "Menu Options"));
    e(ctx, "</span>\n\t\t<span class=\"customize-inside-control-row\">\n\t\t\t<input id=\"{{ elementId }}\" type=\"checkbox\" class=\"auto_add\" />\n\t\t\t<label for=\"{{ elementId }}\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Automatically add new top-level pages to this menu"));
    e(ctx, "\t\t\t</label>\n\t\t</span>\n\t\t");
}

/// `content_template()` (class-wp-customize-nav-menu-item-control.php).
pub(crate) fn ctl_nav_menu_item(ctx: &Ctx) {
    e(ctx, "\t\t<div class=\"menu-item-bar\">\n\t\t\t<div class=\"menu-item-handle\">\n\t\t\t\t<span class=\"item-type\" aria-hidden=\"true\">{{ data.item_type_label }}</span>\n\t\t\t\t<span class=\"item-title\" aria-hidden=\"true\">\n\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t<span class=\"menu-item-title<# if ( ! data.title && ! data.original_title ) { #> no-title<# } #>\">{{ data.title || data.original_title || wp.customize.Menus.data.l10n.untitled }}</span>\n\t\t\t\t\t<# if ( 0 === data.depth ) { #>\n\t\t\t\t\t\t<span class=\"is-submenu\" style=\"display: none;\">");
    e(ctx, &__(ctx, "sub item"));
    e(ctx, "</span>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<span class=\"is-submenu\">");
    e(ctx, &__(ctx, "sub item"));
    e(ctx, "</span>\n\t\t\t\t\t<# } #>\n\t\t\t\t</span>\n\t\t\t\t<span class=\"item-controls\">\n\t\t\t\t\t<button type=\"button\" class=\"button-link item-edit\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t<# if ( 0 === data.depth ) { #>\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Edit %1$s (%2$s, %3$d of %4$d)"), &["{{ data.title || data.original_title || wp.customize.Menus.data.l10n.untitled }}", "{{ data.item_type_label }}", "", ""]));
    e(ctx, "\t\t\t\t\t<# } else if ( 1 === data.depth ) { #>\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Edit %1$s (%2$s, sub-item %3$d of %4$d under %5$s)"), &["{{ data.title || data.original_title || wp.customize.Menus.data.l10n.untitled }}", "{{ data.item_type_label }}", "", "", ""]));
    e(ctx, "\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Edit %1$s (%2$s, sub-item %3$d of %4$d under %5$s, level %6$s)"), &["{{ data.title || data.original_title || wp.customize.Menus.data.l10n.untitled }}", "{{ data.item_type_label }}", "", "", "", "{{data.depth}}"]));
    e(ctx, "\t\t\t\t\t<# } #>\n\t\t\t\t\t</span><span class=\"toggle-indicator\" aria-hidden=\"true\"></span></button>\n\t\t\t\t\t<button type=\"button\" class=\"button-link item-delete submitdelete deletion\"><span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Remove Menu Item: %1$s (%2$s)"), &["{{ data.title || data.original_title || wp.customize.Menus.data.l10n.untitled }}", "{{ data.item_type_label }}"]));
    e(ctx, "\t\t\t\t\t</span></button>\n\t\t\t\t</span>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"menu-item-settings\" id=\"menu-item-settings-{{ data.menu_item_id }}\">\n\t\t\t<# if ( 'custom' === data.item_type ) { #>\n\t\t\t<p class=\"field-url description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-url-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "URL"));
    e(ctx, "<br />\n\t\t\t\t\t<input class=\"widefat code edit-menu-item-url\" type=\"text\" id=\"edit-menu-item-url-{{ data.menu_item_id }}\" name=\"menu-item-url\" />\n\t\t\t\t</label>\n\t\t\t</p>\n\t\t<# } #>\n\t\t\t<p class=\"description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-title-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Navigation Label"));
    e(ctx, "<br />\n\t\t\t\t\t<input type=\"text\" id=\"edit-menu-item-title-{{ data.menu_item_id }}\" placeholder=\"{{ data.original_title }}\" class=\"widefat edit-menu-item-title\" name=\"menu-item-title\" />\n\t\t\t\t</label>\n\t\t\t</p>\n\t\t\t<p class=\"field-link-target description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-target-{{ data.menu_item_id }}\">\n\t\t\t\t\t<input type=\"checkbox\" id=\"edit-menu-item-target-{{ data.menu_item_id }}\" class=\"edit-menu-item-target\" value=\"_blank\" name=\"menu-item-target\" />\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Open link in a new tab"));
    e(ctx, "\t\t\t\t</label>\n\t\t\t</p>\n\t\t\t<p class=\"field-title-attribute field-attr-title description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-attr-title-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Title Attribute"));
    e(ctx, "<br />\n\t\t\t\t\t<input type=\"text\" id=\"edit-menu-item-attr-title-{{ data.menu_item_id }}\" class=\"widefat edit-menu-item-attr-title\" name=\"menu-item-attr-title\" />\n\t\t\t\t</label>\n\t\t\t</p>\n\t\t\t<p class=\"field-css-classes description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-classes-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "CSS Classes"));
    e(ctx, "<br />\n\t\t\t\t\t<input type=\"text\" id=\"edit-menu-item-classes-{{ data.menu_item_id }}\" class=\"widefat code edit-menu-item-classes\" name=\"menu-item-classes\" />\n\t\t\t\t</label>\n\t\t\t</p>\n\t\t\t<p class=\"field-xfn description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-xfn-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Link Relationship (XFN)"));
    e(ctx, "<br />\n\t\t\t\t\t<input type=\"text\" id=\"edit-menu-item-xfn-{{ data.menu_item_id }}\" class=\"widefat code edit-menu-item-xfn\" name=\"menu-item-xfn\" />\n\t\t\t\t</label>\n\t\t\t</p>\n\t\t\t<p class=\"field-description description description-thin\">\n\t\t\t\t<label for=\"edit-menu-item-description-{{ data.menu_item_id }}\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Description"));
    e(ctx, "<br />\n\t\t\t\t\t<textarea id=\"edit-menu-item-description-{{ data.menu_item_id }}\" class=\"widefat edit-menu-item-description\" rows=\"3\" cols=\"20\" name=\"menu-item-description\">{{ data.description }}</textarea>\n\t\t\t\t\t<span class=\"description\">");
    e(ctx, &__(ctx, "The description will be displayed in the menu if the active theme supports it."));
    e(ctx, "</span>\n\t\t\t\t</label>\n\t\t\t</p>\n\n\t\t\t");
    do_action(ctx, "wp_nav_menu_item_custom_fields_customize_template", &[]);
    e(ctx, "\n\t\t\t<div class=\"menu-item-actions description-thin submitbox\">\n\t\t\t\t<# if ( ( 'post_type' === data.item_type || 'taxonomy' === data.item_type ) && '' !== data.original_title ) { #>\n\t\t\t\t<p class=\"link-to-original\">\n\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Original: %s"), &["<a class=\"original-link\" href=\"{{ data.url }}\">{{ data.original_title }}</a>"]));
    e(ctx, "\t\t\t\t</p>\n\t\t\t\t<# } #>\n\n\t\t\t\t<button type=\"button\" class=\"button-link button-link-delete item-delete submitdelete deletion\">");
    e(ctx, &__(ctx, "Remove"));
    e(ctx, "</button>\n\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t</div>\n\t\t\t<input type=\"hidden\" name=\"menu-item-db-id[{{ data.menu_item_id }}]\" class=\"menu-item-data-db-id\" value=\"{{ data.menu_item_id }}\" />\n\t\t\t<input type=\"hidden\" name=\"menu-item-parent-id[{{ data.menu_item_id }}]\" class=\"menu-item-data-parent-id\" value=\"{{ data.parent }}\" />\n\t\t</div><!-- .menu-item-settings-->\n\t\t<ul class=\"menu-item-transport\"></ul>\n\t\t");
}

/// `render_control_templates()` (class-wp-customize-manager.php).
pub(crate) fn manager_control_templates(ctx: &Ctx) {
    let (locked, locked_allow_override) = if branching(ctx) {
        (__(ctx, "%s is already customizing this changeset. Please wait until they are done to try customizing. Your latest changes have been autosaved."), __(ctx, "%s is already customizing this changeset. Do you want to take over?"))
    } else {
        (__(ctx, "%s is already customizing this site. Please wait until they are done to try customizing. Your latest changes have been autosaved."), __(ctx, "%s is already customizing this site. Do you want to take over?"))
    };
    print_control_type_templates(ctx);
    e(ctx, "\n\t\t<script type=\"text/html\" id=\"tmpl-customize-control-default-content\">\n\t\t\t<#\n\t\t\tvar inputId = _.uniqueId( 'customize-control-default-input-' );\n\t\t\tvar descriptionId = _.uniqueId( 'customize-control-default-description-' );\n\t\t\tvar describedByAttr = data.description ? ' aria-describedby=\"' + descriptionId + '\" ' : '';\n\t\t\t#>\n\t\t\t<# switch ( data.type ) {\n\t\t\t\tcase 'checkbox': #>\n\t\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t\t<input\n\t\t\t\t\t\t\tid=\"{{ inputId }}\"\n\t\t\t\t\t\t\t{{{ describedByAttr }}}\n\t\t\t\t\t\t\ttype=\"checkbox\"\n\t\t\t\t\t\t\tvalue=\"{{ data.value }}\"\n\t\t\t\t\t\t\tdata-customize-setting-key-link=\"default\"\n\t\t\t\t\t\t>\n\t\t\t\t\t\t<label for=\"{{ inputId }}\">\n\t\t\t\t\t\t\t{{ data.label }}\n\t\t\t\t\t\t</label>\n\t\t\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t\t\t<span id=\"{{ descriptionId }}\" class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t</span>\n\t\t\t\t\t<#\n\t\t\t\t\tbreak;\n\t\t\t\tcase 'radio':\n\t\t\t\t\tif ( ! data.choices ) {\n\t\t\t\t\t\treturn;\n\t\t\t\t\t}\n\t\t\t\t\t#>\n\t\t\t\t\t<# if ( data.label ) { #>\n\t\t\t\t\t\t<label for=\"{{ inputId }}\" class=\"customize-control-title\">\n\t\t\t\t\t\t\t{{ data.label }}\n\t\t\t\t\t\t</label>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t\t<span id=\"{{ descriptionId }}\" class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<# _.each( data.choices, function( val, key ) { #>\n\t\t\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t\t\t<#\n\t\t\t\t\t\t\tvar value, text;\n\t\t\t\t\t\t\tif ( _.isObject( val ) ) {\n\t\t\t\t\t\t\t\tvalue = val.value;\n\t\t\t\t\t\t\t\ttext = val.text;\n\t\t\t\t\t\t\t} else {\n\t\t\t\t\t\t\t\tvalue = key;\n\t\t\t\t\t\t\t\ttext = val;\n\t\t\t\t\t\t\t}\n\t\t\t\t\t\t\t#>\n\t\t\t\t\t\t\t<input\n\t\t\t\t\t\t\t\tid=\"{{ inputId + '-' + value }}\"\n\t\t\t\t\t\t\t\ttype=\"radio\"\n\t\t\t\t\t\t\t\tvalue=\"{{ value }}\"\n\t\t\t\t\t\t\t\tname=\"{{ inputId }}\"\n\t\t\t\t\t\t\t\tdata-customize-setting-key-link=\"default\"\n\t\t\t\t\t\t\t\t{{{ describedByAttr }}}\n\t\t\t\t\t\t\t>\n\t\t\t\t\t\t\t<label for=\"{{ inputId + '-' + value }}\">{{ text }}</label>\n\t\t\t\t\t\t</span>\n\t\t\t\t\t<# } ); #>\n\t\t\t\t\t<#\n\t\t\t\t\tbreak;\n\t\t\t\tdefault:\n\t\t\t\t\t#>\n\t\t\t\t\t<# if ( data.label ) { #>\n\t\t\t\t\t\t<label for=\"{{ inputId }}\" class=\"customize-control-title\">\n\t\t\t\t\t\t\t{{ data.label }}\n\t\t\t\t\t\t</label>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<# if ( data.description ) { #>\n\t\t\t\t\t\t<span id=\"{{ descriptionId }}\" class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t\t\t\t<# } #>\n\n\t\t\t\t\t<#\n\t\t\t\t\tvar inputAttrs = {\n\t\t\t\t\t\tid: inputId,\n\t\t\t\t\t\t'data-customize-setting-key-link': 'default'\n\t\t\t\t\t};\n\t\t\t\t\tif ( 'textarea' === data.type ) {\n\t\t\t\t\t\tinputAttrs.rows = '5';\n\t\t\t\t\t} else if ( 'button' === data.type ) {\n\t\t\t\t\t\tinputAttrs['class'] = 'button button-secondary';\n\t\t\t\t\t\tinputAttrs.type = 'button';\n\t\t\t\t\t} else {\n\t\t\t\t\t\tinputAttrs.type = data.type;\n\t\t\t\t\t}\n\t\t\t\t\tif ( data.description ) {\n\t\t\t\t\t\tinputAttrs['aria-describedby'] = descriptionId;\n\t\t\t\t\t}\n\t\t\t\t\t_.extend( inputAttrs, data.input_attrs );\n\t\t\t\t\t#>\n\n\t\t\t\t\t<# if ( 'button' === data.type ) { #>\n\t\t\t\t\t\t<button\n\t\t\t\t\t\t\t<# _.each( _.extend( inputAttrs ), function( value, key ) { #>\n\t\t\t\t\t\t\t\t{{{ key }}}=\"{{ value }}\"\n\t\t\t\t\t\t\t<# } ); #>\n\t\t\t\t\t\t>{{ inputAttrs.value }}</button>\n\t\t\t\t\t<# } else if ( 'textarea' === data.type ) { #>\n\t\t\t\t\t\t<textarea\n\t\t\t\t\t\t\t<# _.each( _.extend( inputAttrs ), function( value, key ) { #>\n\t\t\t\t\t\t\t\t{{{ key }}}=\"{{ value }}\"\n\t\t\t\t\t\t\t<# }); #>\n\t\t\t\t\t\t>{{ inputAttrs.value }}</textarea>\n\t\t\t\t\t<# } else if ( 'select' === data.type ) { #>\n\t\t\t\t\t\t<# delete inputAttrs.type; #>\n\t\t\t\t\t\t<select\n\t\t\t\t\t\t\t<# _.each( _.extend( inputAttrs ), function( value, key ) { #>\n\t\t\t\t\t\t\t\t{{{ key }}}=\"{{ value }}\"\n\t\t\t\t\t\t\t<# }); #>\n\t\t\t\t\t\t\t>\n\t\t\t\t\t\t\t<# _.each( data.choices, function( val, key ) { #>\n\t\t\t\t\t\t\t\t<#\n\t\t\t\t\t\t\t\tvar value, text;\n\t\t\t\t\t\t\t\tif ( _.isObject( val ) ) {\n\t\t\t\t\t\t\t\t\tvalue = val.value;\n\t\t\t\t\t\t\t\t\ttext = val.text;\n\t\t\t\t\t\t\t\t} else {\n\t\t\t\t\t\t\t\t\tvalue = key;\n\t\t\t\t\t\t\t\t\ttext = val;\n\t\t\t\t\t\t\t\t}\n\t\t\t\t\t\t\t\t#>\n\t\t\t\t\t\t\t\t<option value=\"{{ value }}\">{{ text }}</option>\n\t\t\t\t\t\t\t<# } ); #>\n\t\t\t\t\t\t</select>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<input\n\t\t\t\t\t\t\t<# _.each( _.extend( inputAttrs ), function( value, key ) { #>\n\t\t\t\t\t\t\t\t{{{ key }}}=\"{{ value }}\"\n\t\t\t\t\t\t\t<# }); #>\n\t\t\t\t\t\t\t>\n\t\t\t\t\t<# } #>\n\t\t\t<# } #>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-customize-notification\">\n\t\t\t<li class=\"notice notice-{{ data.type || 'info' }} {{ data.alt ? 'notice-alt' : '' }} {{ data.dismissible ? 'is-dismissible' : '' }} {{ data.containerClasses || '' }}\" data-code=\"{{ data.code }}\" data-type=\"{{ data.type }}\">\n\t\t\t\t<div class=\"notification-message\">{{{ data.message || data.code }}}</div>\n\t\t\t\t<# if ( data.dismissible ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"notice-dismiss\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Dismiss"));
    e(ctx, "\t\t\t\t\t</span></button>\n\t\t\t\t<# } #>\n\t\t\t</li>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-customize-changeset-locked-notification\">\n\t\t\t<li class=\"notice notice-{{ data.type || 'info' }} {{ data.containerClasses || '' }}\" data-code=\"{{ data.code }}\" data-type=\"{{ data.type }}\">\n\t\t\t\t<div class=\"notification-message customize-changeset-locked-message {{ data.lockUser.avatar ? 'has-avatar' : '' }}\">\n\t\t\t\t\t<# if ( data.lockUser.avatar ) { #>\n\t\t\t\t\t\t<img class=\"customize-changeset-locked-avatar\" src=\"{{ data.lockUser.avatar }}\" alt=\"{{ data.lockUser.name }}\" />\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<p class=\"currently-editing\">\n\t\t\t\t\t\t<# if ( data.message ) { #>\n\t\t\t\t\t\t\t{{{ data.message }}}\n\t\t\t\t\t\t<# } else if ( data.allowOverride ) { #>\n\t\t\t\t\t\t\t");
    e(ctx, &esc_html(ctx, &sprintf(&locked_allow_override, &["{{ data.lockUser.name }}"])));
    e(ctx, "\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t");
    e(ctx, &esc_html(ctx, &sprintf(&locked, &["{{ data.lockUser.name }}"])));
    e(ctx, "\t\t\t\t\t\t<# } #>\n\t\t\t\t\t</p>\n\t\t\t\t\t<p class=\"notice notice-error notice-alt\" hidden></p>\n\t\t\t\t\t<p class=\"action-buttons\">\n\t\t\t\t\t\t<# if ( data.returnUrl !== data.previewUrl ) { #>\n\t\t\t\t\t\t\t<a class=\"button customize-notice-go-back-button\" href=\"{{ data.returnUrl }}\">");
    e(ctx, &__(ctx, "Go back"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<a class=\"button customize-notice-preview-button\" href=\"{{ data.frontendPreviewUrl }}\">");
    e(ctx, &esc_html_x(ctx, "Preview", "verb"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# if ( data.allowOverride ) { #>\n\t\t\t\t\t\t\t<button class=\"button button-primary wp-tab-last customize-notice-take-over-button\">");
    e(ctx, &__(ctx, "Take over"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t</p>\n\t\t\t\t</div>\n\t\t\t</li>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-customize-code-editor-lint-error-notification\">\n\t\t\t<li class=\"notice notice-{{ data.type || 'info' }} {{ data.alt ? 'notice-alt' : '' }} {{ data.dismissible ? 'is-dismissible' : '' }} {{ data.containerClasses || '' }}\" data-code=\"{{ data.code }}\" data-type=\"{{ data.type }}\">\n\t\t\t\t<div class=\"notification-message\">{{{ data.message || data.code }}}</div>\n\n\t\t\t\t<p>\n\t\t\t\t\t<# var elementId = 'el-' + String( Math.random() ); #>\n\t\t\t\t\t<input id=\"{{ elementId }}\" type=\"checkbox\">\n\t\t\t\t\t<label for=\"{{ elementId }}\">");
    e(ctx, &__(ctx, "Update anyway, even though it might break your site?"));
    e(ctx, "</label>\n\t\t\t\t</p>\n\t\t\t</li>\n\t\t</script>\n\n\t\t");
    e(ctx, "\t\t<script type=\"text/html\" id=\"tmpl-customize-control-notifications\">\n\t\t\t<ul>\n\t\t\t\t<# _.each( data.notifications, function( notification ) { #>\n\t\t\t\t\t<li class=\"notice notice-{{ notification.type || 'info' }} {{ data.altNotice ? 'notice-alt' : '' }}\" data-code=\"{{ notification.code }}\" data-type=\"{{ notification.type }}\">{{{ notification.message || notification.code }}}</li>\n\t\t\t\t<# } ); #>\n\t\t\t</ul>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-customize-preview-link-control\" >\n\t\t\t<# var elementPrefix = _.uniqueId( 'el' ) + '-' #>\n\t\t\t<p class=\"customize-control-title\">\n\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Share Preview Link"));
    e(ctx, "\t\t\t</p>\n\t\t\t<p class=\"description customize-control-description\">");
    e(ctx, &esc_html__(ctx, "See how changes would look live on your website, and share the preview with people who can't access the Customizer."));
    e(ctx, "</p>\n\t\t\t<div class=\"customize-control-notifications-container\"></div>\n\t\t\t<div class=\"preview-link-wrapper\">\n\t\t\t\t<label for=\"{{ elementPrefix }}customize-preview-link-input\" class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &esc_html__(ctx, "Preview Link"));
    e(ctx, "\t\t\t\t</label>\n\t\t\t\t<a href=\"\" target=\"\">\n\t\t\t\t\t<span class=\"preview-control-element\" data-component=\"url\"></span>\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "(opens in a new tab)"));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</a>\n\t\t\t\t<input id=\"{{ elementPrefix }}customize-preview-link-input\" readonly tabindex=\"-1\" class=\"preview-control-element\" data-component=\"input\">\n\t\t\t\t<button class=\"customize-copy-preview-link preview-control-element button button-secondary\" data-component=\"button\" data-copy-text=\"");
    e(ctx, &esc_attr__(ctx, "Copy"));
    e(ctx, "\" data-copied-text=\"");
    e(ctx, &esc_attr__(ctx, "Copied"));
    e(ctx, "\" >");
    e(ctx, &esc_html__(ctx, "Copy"));
    e(ctx, "</button>\n\t\t\t</div>\n\t\t</script>\n\t\t<script type=\"text/html\" id=\"tmpl-customize-selected-changeset-status-control\">\n\t\t\t<# var inputId = _.uniqueId( 'customize-selected-changeset-status-control-input-' ); #>\n\t\t\t<# var descriptionId = _.uniqueId( 'customize-selected-changeset-status-control-description-' ); #>\n\t\t\t<# if ( data.label ) { #>\n\t\t\t\t<label for=\"{{ inputId }}\" class=\"customize-control-title\">{{ data.label }}</label>\n\t\t\t<# } #>\n\t\t\t<# if ( data.description ) { #>\n\t\t\t\t<span id=\"{{ descriptionId }}\" class=\"description customize-control-description\">{{{ data.description }}}</span>\n\t\t\t<# } #>\n\t\t\t<# _.each( data.choices, function( choice ) { #>\n\t\t\t\t<# var choiceId = inputId + '-' + choice.status; #>\n\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t<input id=\"{{ choiceId }}\" type=\"radio\" value=\"{{ choice.status }}\" name=\"{{ inputId }}\" data-customize-setting-key-link=\"default\">\n\t\t\t\t\t<label for=\"{{ choiceId }}\">{{ choice.label }}</label>\n\t\t\t\t</span>\n\t\t\t<# } ); #>\n\t\t</script>\n\t\t");
}

/// `print_templates()` (class-wp-customize-nav-menus.php).
pub(crate) fn nav_menus_print_templates(ctx: &Ctx) {
    e(ctx, "\t\t<script type=\"text/html\" id=\"tmpl-available-menu-item\">\n\t\t\t<li id=\"menu-item-tpl-{{ data.id }}\" class=\"menu-item-tpl\" data-menu-item-id=\"{{ data.id }}\">\n\t\t\t\t<div class=\"menu-item-bar\">\n\t\t\t\t\t<div class=\"menu-item-handle\">\n\t\t\t\t\t\t<span class=\"item-type\" aria-hidden=\"true\">{{ data.type_label }}</span>\n\t\t\t\t\t\t<span class=\"item-title\" aria-hidden=\"true\">\n\t\t\t\t\t\t\t<span class=\"menu-item-title<# if ( ! data.title ) { #> no-title<# } #>\">{{ data.title || wp.customize.Menus.data.l10n.untitled }}</span>\n\t\t\t\t\t\t</span>\n\t\t\t\t\t\t<button type=\"button\" class=\"button-link item-add\">\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Add to menu: %1$s (%2$s)"), &["{{ data.title || wp.customize.Menus.data.l10n.untitled }}", "{{ data.type_label }}"]));
    e(ctx, "\t\t\t\t\t\t\t</span>\n\t\t\t\t\t\t</button>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</li>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-menu-item-reorder-nav\">\n\t\t\t<div class=\"menu-item-reorder-nav\">\n\t\t\t\t");
    e(ctx, &sprintf("<button type=\"button\" class=\"menus-move-up\">%1$s</button><button type=\"button\" class=\"menus-move-down\">%2$s</button><button type=\"button\" class=\"menus-move-left\">%3$s</button><button type=\"button\" class=\"menus-move-right\">%4$s</button>", &[&__(ctx, "Move up"), &__(ctx, "Move down"), &__(ctx, "Move one level up"), &__(ctx, "Move one level down")]));
    e(ctx, "\t\t\t</div>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-nav-menu-delete-button\">\n\t\t\t<div class=\"menu-delete-item\">\n\t\t\t\t<button type=\"button\" class=\"button-link button-link-delete\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Delete Menu"));
    e(ctx, "\t\t\t\t</button>\n\t\t\t</div>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-nav-menu-submit-new-button\">\n\t\t\t<p id=\"customize-new-menu-submit-description\">");
    e(ctx, &__(ctx, "Click &#8220;Next&#8221; to start adding links to your new menu."));
    e(ctx, "</p>\n\t\t\t<button id=\"customize-new-menu-submit\" type=\"button\" class=\"button\" aria-describedby=\"customize-new-menu-submit-description\">");
    e(ctx, &__(ctx, "Next"));
    e(ctx, "</button>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-nav-menu-locations-header\">\n\t\t\t<span class=\"customize-control-title customize-section-title-menu_locations-heading\">{{ data.l10n.locationsTitle }}</span>\n\t\t\t<p class=\"customize-control-description customize-section-title-menu_locations-description\">{{ data.l10n.locationsDescription }}</p>\n\t\t</script>\n\n\t\t<script type=\"text/html\" id=\"tmpl-nav-menu-create-menu-section-title\">\n\t\t\t<p class=\"add-new-menu-notice\">\n\t\t\t\t");
    e(ctx, &__(ctx, "It does not look like your site has any menus yet. Want to build one? Click the button to start."));
    e(ctx, "\t\t\t</p>\n\t\t\t<p class=\"add-new-menu-notice\">\n\t\t\t\t");
    e(ctx, &__(ctx, "You&#8217;ll create a menu, assign it a location, and add menu items like links to pages and categories. If your theme has multiple menu areas, you might need to create more than one."));
    e(ctx, "\t\t\t</p>\n\t\t\t<h3>\n\t\t\t\t<button type=\"button\" class=\"button customize-add-menu-button\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Create New Menu"));
    e(ctx, "\t\t\t\t</button>\n\t\t\t</h3>\n\t\t</script>\n\t\t");
}

/// `available_items_template()` (class-wp-customize-nav-menus.php).
pub(crate) fn nav_menus_available_items(ctx: &Ctx) {
    e(ctx, "\t\t<div id=\"available-menu-items\" class=\"accordion-container\">\n\t\t\t<div class=\"customize-section-title\">\n\t\t\t\t<button type=\"button\" class=\"customize-section-back\" tabindex=\"-1\">\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Back"));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</button>\n\t\t\t\t<h3>\n\t\t\t\t\t<span class=\"customize-action\">\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Customizing &#9656; %s"), &[&esc_html(ctx, &nav_menus_panel_title(ctx))]));
    e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Add Menu Items"));
    e(ctx, "\t\t\t\t</h3>\n\t\t\t</div>\n\t\t\t<div id=\"available-menu-items-search\" class=\"accordion-section cannot-expand\">\n\t\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t\t<label for=\"menu-items-search\">");
    e(ctx, &__(ctx, "Search Menu Items"));
    e(ctx, "</label>\n\t\t\t\t\t<input type=\"text\" id=\"menu-items-search\" aria-describedby=\"menu-items-search-desc\" />\n\t\t\t\t\t<p class=\"screen-reader-text\" id=\"menu-items-search-desc\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "The search results will be updated as you type."));
    e(ctx, "\t\t\t\t\t</p>\n\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t<div class=\"search-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<button type=\"button\" class=\"clear-results\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Clear Results"));
    e(ctx, "\t\t\t\t\t</span></button>\n\t\t\t\t</div>\n\t\t\t\t<ul class=\"accordion-section-content available-menu-items-list\" data-type=\"search\"></ul>\n\t\t\t</div>\n\t\t\t");
    let mut item_types = available_item_types(ctx);
    let mut page_item_type = None;
    if let Some(i) = item_types.iter().rposition(|t| t.get("object").and_then(|v| v.as_str()) == Some("page")) {
        page_item_type = Some(item_types.remove(i));
    }
    nav_menus_custom_links(ctx);
    if let Some(t) = &page_item_type {
        nav_menus_post_type_container(ctx, t);
    }
    for t in &item_types {
        nav_menus_post_type_container(ctx, t);
    }
    e(ctx, "\t\t</div><!-- #available-menu-items -->\n\t\t");
}

/// `customize_themes_print_templates()` (theme.php).
pub(crate) fn themes_print_templates(ctx: &Ctx) {
    e(ctx, "\t<script type=\"text/html\" id=\"tmpl-customize-themes-details-view\">\n\t\t<div class=\"theme-backdrop\"></div>\n\t\t<div class=\"theme-wrap wp-clearfix\" role=\"document\">\n\t\t\t<div class=\"theme-header\">\n\t\t\t\t<button type=\"button\" class=\"left dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Show previous theme"));
    e(ctx, "\t\t\t\t</span></button>\n\t\t\t\t<button type=\"button\" class=\"right dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Show next theme"));
    e(ctx, "\t\t\t\t</span></button>\n\t\t\t\t<button type=\"button\" class=\"close dashicons dashicons-no\"><span class=\"screen-reader-text\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Close details dialog"));
    e(ctx, "\t\t\t\t</span></button>\n\t\t\t</div>\n\t\t\t<div class=\"theme-about wp-clearfix\">\n\t\t\t\t<div class=\"theme-screenshots\">\n\t\t\t\t<# if ( data.screenshot && data.screenshot[0] ) { #>\n\t\t\t\t\t<div class=\"screenshot\"><img src=\"{{ data.screenshot[0] }}?ver={{ data.version }}\" alt=\"\" /></div>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t<div class=\"screenshot blank\"></div>\n\t\t\t\t<# } #>\n\t\t\t\t</div>\n\n\t\t\t\t<div class=\"theme-info\">\n\t\t\t\t\t<# if ( data.active ) { #>\n\t\t\t\t\t\t<span class=\"current-label\">");
    e(ctx, &__(ctx, "Active Theme"));
    e(ctx, "</span>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<h2 class=\"theme-name\">{{{ data.name }}}<span class=\"theme-version\">\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Version: %s"), &["{{ data.version }}"]));
    e(ctx, "\t\t\t\t\t</span></h2>\n\t\t\t\t\t<h3 class=\"theme-author\">\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "By %s"), &["{{{ data.authorAndUri }}}"]));
    e(ctx, "\t\t\t\t\t</h3>\n\n\t\t\t\t\t<# if ( data.stars && 0 != data.num_ratings ) { #>\n\t\t\t\t\t\t<div class=\"theme-rating\">\n\t\t\t\t\t\t\t{{{ data.stars }}}\n\t\t\t\t\t\t\t<a class=\"num-ratings\" target=\"_blank\" href=\"{{ data.reviews_url }}\">\n\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf("%1$s <span class=\"screen-reader-text\">%2$s</span>", &[&sprintf(&__(ctx, "(%s ratings)"), &["{{ data.num_ratings }}"]), &__(ctx, "(opens in a new tab)")]));
    e(ctx, "\t\t\t\t\t\t\t</a>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t<# } #>\n\n\t\t\t\t\t<# if ( data.hasUpdate ) { #>\n\t\t\t\t\t\t<# if ( data.updateResponse.compatibleWP && data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t<div class=\"notice notice-warning notice-alt notice-large\" data-slug=\"{{ data.id }}\">\n\t\t\t\t\t\t\t\t<h3 class=\"notice-title\">");
    e(ctx, &__(ctx, "Update Available"));
    e(ctx, "</h3>\n\t\t\t\t\t\t\t\t{{{ data.update }}}\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\" data-slug=\"{{ data.id }}\">\n\t\t\t\t\t\t\t\t<h3 class=\"notice-title\">");
    e(ctx, &__(ctx, "Update Incompatible"));
    e(ctx, "</h3>\n\t\t\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t\t\t<# if ( ! data.updateResponse.compatibleWP && ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your versions of WordPress and PHP."), &["{{{ data.name }}}"]));
    e(ctx, &update_links(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t\t\t\t\t<# } else if ( ! data.updateResponse.compatibleWP ) { #>\n\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your version of WordPress."), &["{{{ data.name }}}"]));
    e(ctx, &update_links(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t\t\t\t\t<# } else if ( ! data.updateResponse.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "There is a new version of %s available, but it does not work with your version of PHP."), &["{{{ data.name }}}"]));
    e(ctx, &update_links(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t\t</p>\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } #>\n\n\t\t\t\t\t<# if ( data.parent ) { #>\n\t\t\t\t\t\t<p class=\"parent-theme\">\n\t\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "This is a child theme of %s."), &["<strong>{{{ data.parent }}}</strong>"]));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t<# } #>\n\n\t\t\t\t\t<# if ( ! data.compatibleWP || ! data.compatiblePHP ) { #>\n\t\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\"><p>\n\t\t\t\t\t\t\t<# if ( ! data.compatibleWP && ! data.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your versions of WordPress and PHP."));
    e(ctx, &update_links(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t\t\t<# } else if ( ! data.compatibleWP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your version of WordPress."));
    e(ctx, &update_links(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t\t\t<# } else if ( ! data.compatiblePHP ) { #>\n\t\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme does not work with your version of PHP."));
    e(ctx, &update_links(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t</p></div>\n\t\t\t\t\t<# } else if ( ! data.active && data.blockTheme ) { #>\n\t\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\"><p>\n\t\t\t\t\t\t");
    e(ctx, &__(ctx, "This theme doesn't support Customizer."));
    e(ctx, "\t\t\t\t\t\t<# if ( data.actions.activate ) { #>\n\t\t\t\t\t\t\t");
    e(ctx, &format!(" {}", sprintf(&__(ctx, "However, you can still <a href=\"%s\">activate this theme</a>, and use the Site Editor to customize it."), &["{{{ data.actions.activate }}}"])));
    e(ctx, "\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t</p></div>\n\t\t\t\t\t<# } #>\n\n\t\t\t\t\t<p class=\"theme-description\">{{{ data.description }}}</p>\n\n\t\t\t\t\t<# if ( data.tags ) { #>\n\t\t\t\t\t\t<p class=\"theme-tags\"><span>");
    e(ctx, &__(ctx, "Tags:"));
    e(ctx, "</span> {{{ data.tags }}}</p>\n\t\t\t\t\t<# } #>\n\t\t\t\t</div>\n\t\t\t</div>\n\n\t\t\t<div class=\"theme-actions\">\n\t\t\t\t<# if ( data.active ) { #>\n\t\t\t\t\t<button type=\"button\" class=\"button button-primary customize-theme\">");
    e(ctx, &__(ctx, "Customize"));
    e(ctx, "</button>\n\t\t\t\t<# } else if ( 'installed' === data.type ) { #>\n\t\t\t\t\t<div class=\"theme-inactive-actions\">\n\t\t\t\t\t<# if ( data.blockTheme ) { #>\n\t\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t\t<# if ( data.compatibleWP && data.compatiblePHP && data.actions.activate ) { #>\n\t\t\t\t\t\t\t<a href=\"{{{ data.actions.activate }}}\" class=\"button button-primary activate\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<# if ( data.compatibleWP && data.compatiblePHP ) { #>\n\t\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary preview-theme\" data-slug=\"{{ data.id }}\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<button class=\"button button-primary disabled\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t</div>\n\t\t\t\t\t");
    if can(ctx, "delete_themes") {
    e(ctx, "\t\t\t\t\t\t<# if ( data.actions && data.actions['delete'] ) { #>\n\t\t\t\t\t\t\t<a href=\"{{{ data.actions['delete'] }}}\" data-slug=\"{{ data.id }}\" class=\"button button-secondary delete-theme\">");
    e(ctx, &__(ctx, "Delete"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t<# } else { #>\n\t\t\t\t\t<# if ( data.compatibleWP && data.compatiblePHP ) { #>\n\t\t\t\t\t\t<button type=\"button\" class=\"button theme-install\" data-slug=\"{{ data.id }}\">");
    e(ctx, &__(ctx, "Install"));
    e(ctx, "</button>\n\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary theme-install preview\" data-slug=\"{{ data.id }}\">");
    e(ctx, &__(ctx, "Install &amp; Preview"));
    e(ctx, "</button>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<button type=\"button\" class=\"button disabled\">");
    e(ctx, &_x(ctx, "Cannot Install", "theme"));
    e(ctx, "</button>\n\t\t\t\t\t\t<button type=\"button\" class=\"button button-primary disabled\">");
    e(ctx, &__(ctx, "Install &amp; Preview"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } #>\n\t\t\t</div>\n\t\t</div>\n\t</script>\n\t");
}

/// `print_post_type_container()` (class-wp-customize-nav-menus.php).
pub(crate) fn nav_menus_post_type_container(ctx: &Ctx, t: &Value) {
    let s = |k: &str| t.get(k).map(vs).unwrap_or_default();
    let id = format!("available-menu-items-{}-{}", s("type"), s("object"));
    e(ctx, "\t\t<div id=\"");
    e(ctx, &esc_attr(ctx, &id));
    e(ctx, "\" class=\"accordion-section\">\n\t\t\t<h4 class=\"accordion-section-title\">\n\t\t\t\t<button type=\"button\" class=\"accordion-trigger\" aria-expanded=\"false\" aria-controls=\"");
    e(ctx, &esc_attr(ctx, &id));
    e(ctx, "-content\">\n\t\t\t\t\t");
    e(ctx, &esc_html(ctx, &s("title")));
    e(ctx, "\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t<span class=\"no-items\">");
    e(ctx, &__(ctx, "No items"));
    e(ctx, "</span>\n\t\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t</button>\n\t\t\t</h4>\n\t\t\t<div class=\"accordion-section-content\" id=\"");
    e(ctx, &esc_attr(ctx, &id));
    e(ctx, "-content\">\n\t\t\t\t");
    if s("type") == "post_type" {
    e(ctx, "\t\t\t\t\t");
    let pto = rf_models::post_types::get_post_type_object(ctx, &s("object"));
    e(ctx, "\t\t\t\t\t");
    let (create_cap, publish_cap, add_new_item) = pto.map(|p| (p.cap.get("create_posts").cloned().unwrap_or_default(), p.cap.get("publish_posts").cloned().unwrap_or_default(), p.labels.get("add_new_item").cloned().unwrap_or_default())).unwrap_or_default();
    if can(ctx, &create_cap) && can(ctx, &publish_cap) {
    e(ctx, "\t\t\t\t\t\t<div class=\"new-content-item-wrapper\">\n\t\t\t\t\t\t\t<label for=\"");
    e(ctx, &esc_attr(ctx, &format!("create-item-input-{}", s("object"))));
    e(ctx, "\">");
    e(ctx, &esc_html(ctx, &add_new_item));
    e(ctx, "</label>\n\t\t\t\t\t\t\t<div class=\"new-content-item\">\n\t\t\t\t\t\t\t\t<input type=\"text\" id=\"");
    e(ctx, &esc_attr(ctx, &format!("create-item-input-{}", s("object"))));
    e(ctx, "\" class=\"create-item-input form-required\">\n\t\t\t\t\t\t\t\t<button type=\"button\" class=\"button add-content\">");
    e(ctx, &__(ctx, "Add"));
    e(ctx, "</button>\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t<span id=\"create-input-");
    e(ctx, &esc_attr(ctx, &s("object")));
    e(ctx, "-error\" class=\"create-item-error error-message\" style=\"display: none;\">");
    e(ctx, &__(ctx, "Please enter an item title"));
    e(ctx, "</span>\n\n\t\t\t\t\t\t</div>\n\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t");
    }
    e(ctx, "\t\t\t\t<ul class=\"available-menu-items-list\" data-type=\"");
    e(ctx, &esc_attr(ctx, &s("type")));
    e(ctx, "\" data-object=\"");
    e(ctx, &esc_attr(ctx, &s("object")));
    e(ctx, "\" data-type_label=\"");
    e(ctx, &esc_attr(ctx, &t.get("type_label").map(vs).unwrap_or_else(|| s("type"))));
    e(ctx, "\"></ul>\n\t\t\t</div>\n\t\t</div>\n\t\t");
}

/// `print_custom_links_available_menu_item()` (class-wp-customize-nav-menus.php).
pub(crate) fn nav_menus_custom_links(ctx: &Ctx) {
    e(ctx, "\t\t<div id=\"new-custom-menu-item\" class=\"accordion-section\">\n\t\t\t<h4 class=\"accordion-section-title\">\n\t\t\t\t<button type=\"button\" class=\"accordion-trigger\" aria-expanded=\"false\" aria-controls=\"new-custom-menu-item-content\">\n\t\t\t\t\t");
    e(ctx, &__(ctx, "Custom Links"));
    e(ctx, "\t\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t</button>\n\t\t\t</h4>\n\t\t\t<div class=\"accordion-section-content customlinkdiv\" id=\"new-custom-menu-item-content\">\n\t\t\t\t<input type=\"hidden\" value=\"custom\" id=\"custom-menu-item-type\" name=\"menu-item[-1][menu-item-type]\" />\n\t\t\t\t<p id=\"menu-item-url-wrap\" class=\"wp-clearfix\">\n\t\t\t\t\t<label class=\"howto\" for=\"custom-menu-item-url\">");
    e(ctx, &__(ctx, "URL"));
    e(ctx, "</label>\n\t\t\t\t\t<input id=\"custom-menu-item-url\" name=\"menu-item[-1][menu-item-url]\" type=\"text\" class=\"code menu-item-textbox\" placeholder=\"https://\">\n\t\t\t\t\t<span id=\"custom-url-error\" class=\"error-message\" style=\"display: none;\">");
    e(ctx, &__(ctx, "Please provide a valid link."));
    e(ctx, "</span>\n\t\t\t\t</p>\n\t\t\t\t<p id=\"menu-item-name-wrap\" class=\"wp-clearfix\">\n\t\t\t\t\t<label class=\"howto\" for=\"custom-menu-item-name\">");
    e(ctx, &__(ctx, "Link Text"));
    e(ctx, "</label>\n\t\t\t\t\t<input id=\"custom-menu-item-name\" name=\"menu-item[-1][menu-item-title]\" type=\"text\" class=\"regular-text menu-item-textbox\">\n\t\t\t\t\t<span id=\"custom-name-error\" class=\"error-message\" style=\"display: none;\">");
    e(ctx, &__(ctx, "The link text cannot be empty."));
    e(ctx, "</span>\n\t\t\t\t</p>\n\t\t\t\t<p class=\"button-controls\">\n\t\t\t\t\t<span class=\"add-to-menu\">\n\t\t\t\t\t\t<input type=\"submit\" class=\"button submit-add-to-menu right\" value=\"");
    e(ctx, &esc_attr__(ctx, "Add to Menu"));
    e(ctx, "\" name=\"add-custom-menu-item\" id=\"custom-menu-item-submit\">\n\t\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t</span>\n\t\t\t\t</p>\n\t\t\t</div>\n\t\t</div>\n\t\t");
}

