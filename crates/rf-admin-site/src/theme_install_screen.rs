//! `wp-admin/theme-install.php` (Appearance → Themes → Add Theme): the JavaScript theme
//! installer shell, its templates and `install_themes_upload()`. The theme browser itself is
//! filled by `wp.themes` through the `query-themes` Ajax action (WordPress.org), which fails
//! offline in the browser exactly as with PHP.

use crate::themes_screen::{Need, theme_incompat};
use crate::update_api::{wp_print_admin_notice_templates, wp_print_request_filesystem_credentials_modal};
use crate::util::*;
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, submit_button, wp_admin_notice};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::truthy;
use rf_core::{Ctx, Response, RfResult, Value, json};

/// `get_theme_feature_list( false )`: (group, [(slug, name)]) with untranslated labels.
pub fn get_theme_feature_list() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        (
            "Subject",
            vec![
                ("blog", "Blog"),
                ("e-commerce", "E-Commerce"),
                ("education", "Education"),
                ("entertainment", "Entertainment"),
                ("food-and-drink", "Food & Drink"),
                ("holiday", "Holiday"),
                ("news", "News"),
                ("photography", "Photography"),
                ("portfolio", "Portfolio"),
            ],
        ),
        (
            "Features",
            vec![
                ("accessibility-ready", "Accessibility Ready"),
                ("block-patterns", "Block Editor Patterns"),
                ("block-styles", "Block Editor Styles"),
                ("custom-background", "Custom Background"),
                ("custom-colors", "Custom Colors"),
                ("custom-header", "Custom Header"),
                ("custom-logo", "Custom Logo"),
                ("editor-style", "Editor Style"),
                ("featured-image-header", "Featured Image Header"),
                ("featured-images", "Featured Images"),
                ("footer-widgets", "Footer Widgets"),
                ("full-site-editing", "Site Editor"),
                ("full-width-template", "Full Width Template"),
                ("post-formats", "Post Formats"),
                ("sticky-post", "Sticky Post"),
                ("style-variations", "Style Variations"),
                ("template-editing", "Template Editing"),
                ("theme-options", "Theme Options"),
            ],
        ),
        (
            "Layout",
            vec![
                ("grid-layout", "Grid Layout"),
                ("one-column", "One Column"),
                ("two-columns", "Two Columns"),
                ("three-columns", "Three Columns"),
                ("four-columns", "Four Columns"),
                ("left-sidebar", "Left Sidebar"),
                ("right-sidebar", "Right Sidebar"),
                ("wide-blocks", "Wide Blocks"),
            ],
        ),
    ]
}

/// `install_themes_upload()`.
pub fn install_themes_upload(ctx: &Ctx) {
    e(ctx, "<p class=\"install-help\">");
    e(ctx, &__(ctx, "If you have a theme in a .zip format, you may install or update it by uploading it here."));
    e(ctx, &format!("</p>\n<form method=\"post\" enctype=\"multipart/form-data\" class=\"wp-upload-form\" action=\"{}\">\n\t", esc_url(ctx, &self_admin_url(ctx, "update.php?action=upload-theme"))));
    e(ctx, &wp_nonce_field(ctx, "theme-upload", "_wpnonce", true));
    e(ctx, "\t<label class=\"screen-reader-text\" for=\"themezip\">\n\t\t");
    e(ctx, &__(ctx, "Theme zip file"));
    e(ctx, "\t</label>\n\t<input type=\"file\" id=\"themezip\" name=\"themezip\" accept=\".zip\" />\n\t");
    submit_button(ctx, &_x(ctx, "Install Now", "theme"), "", "install-theme-submit", false, None);
    e(ctx, "</form>\n\t");
}

/// `wp-admin/theme-install.php`.
pub fn theme_install_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let tab = req(ctx, "tab").filter(|t| !t.is_empty()).map(|t| sanitize_text_field(ctx, &t)).unwrap_or_default();
    if !can(ctx, "install_themes") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to install themes on this site.")));
    }
    let title = __(ctx, "Add Themes");
    rf_admin::state::set_title(ctx, &title);
    rf_admin::state::set_parent_file(ctx, "themes.php");
    rf_admin::state::set_submenu_file(ctx, "themes.php");
    let installed: Vec<String> = rf_theme::dirs::search_theme_directories(ctx, false).into_keys().filter(|k| !k.contains('/')).collect();
    let can_install = can(ctx, "install_themes");
    let admin_path = {
        let u = self_admin_url(ctx, "");
        let rest = u.split_once("://").map(|(_, r)| r).unwrap_or(&u);
        rest.find('/').map(|i| rest[i..].to_string()).unwrap_or_default()
    };
    rf_assets::scripts::wp_localize_script(
        ctx,
        "theme",
        "_wpThemeSettings",
        json!({
            "themes": false,
            "settings": {
                "isInstall": true,
                "canInstall": can_install,
                "installURI": if can_install { json!(self_admin_url(ctx, "theme-install.php")) } else { Value::Null },
                "adminUrl": admin_path,
            },
            "l10n": {
                "addNew": __(ctx, "Add Theme"),
                "search": __(ctx, "Search Themes"),
                "upload": __(ctx, "Upload Theme"),
                "back": __(ctx, "Back"),
                "error": sprintf(&__(ctx, "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>."), &[&__(ctx, "https://wordpress.org/support/forums/")]),
                "tryAgain": __(ctx, "Try Again"),
                "themesFound": __(ctx, "Number of Themes found: %d"),
                "noThemesFound": __(ctx, "No themes found. Try a different search."),
                "themeViewed": __(ctx, "Theme details: %s"),
                "collapseSidebar": __(ctx, "Collapse Sidebar"),
                "expandSidebar": __(ctx, "Expand Sidebar"),
                "selectFeatureFilter": __(ctx, "Select one or more Theme features to filter by"),
            },
            "installedThemes": installed,
            "activeTheme": rf_theme::dirs::get_stylesheet(ctx),
        }),
    );
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "theme");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    if !tab.is_empty() {
        do_action(ctx, &format!("install_themes_pre_{tab}"), &[]);
        ctx.check_exit()?;
    }
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        let overview = format!(
            "<p>{}</p><p>{} <span id=\"live-search-desc\">{}</span></p><p>{}</p><p>{}</p>",
            sprintf(
                &__(ctx, "You can find additional themes for your site by using the Theme Browser/Installer on this screen, which will display themes from the <a href=\"%s\">WordPress Theme Directory</a>. These themes are designed and developed by third parties, are available free of charge, and are compatible with the license WordPress uses."),
                &[&__(ctx, "https://wordpress.org/themes/")]
            ),
            __(ctx, "You can Search for themes by keyword, author, or tag, or can get more specific and search by criteria listed in the feature filter."),
            __(ctx, "The search results will be updated as you type."),
            __(ctx, "Alternately, you can browse the themes that are Popular or Latest. When you find a theme you like, you can preview it or install it."),
            sprintf(
                &__(ctx, "You can Upload a theme manually if you have already downloaded its ZIP archive onto your computer (make sure it is from a trusted and original source). You can also do it the old-fashioned way and copy a downloaded theme&#8217;s folder via FTP into your %s directory."),
                &["<code>/wp-content/themes</code>"]
            )
        );
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &overview));
        let installing = format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "Once you have generated a list of themes, you can preview and install any of them. Click on the thumbnail of the theme you are interested in previewing. It will open up in a full-screen Preview page to give you a better idea of how that theme will look."),
            __(ctx, "To install the theme so you can preview it with your site&#8217;s content and customize its theme options, click the \"Install\" button at the top of the left-hand pane. The theme files will be downloaded to your website automatically. When this is complete, the theme is now available for activation, which you can do by clicking the \"Activate\" link, or by navigating to your Manage Themes screen and clicking the \"Live Preview\" link under any installed theme&#8217;s thumbnail image.")
        );
        sc.add_help_tab(ctx, HelpTab::new("installing", &__(ctx, "Previewing and Installing"), &installing));
        let block = format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "A block theme is a theme that uses blocks for all parts of a site including navigation menus, header, content, and site footer. These themes are built for the features that allow you to edit and customize all parts of your site."),
            __(ctx, "With a block theme, you can place and edit blocks without affecting your content by customizing or creating new templates.")
        );
        sc.add_help_tab(ctx, HelpTab::new("block_themes", &__(ctx, "Block themes"), &block));
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/appearance-themes-screen/#install-themes\">Documentation on Adding New Themes</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/block-themes/\">Documentation on Block Themes</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    let paged = req_int(ctx, "paged");
    admin_header(ctx)?;
    e(ctx, "<div class=\"wrap\">\n\t<h1 class=\"wp-heading-inline\">");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n\n\t");
    let tabs = apply_filters(ctx, "install_themes_tabs", json!({"upload": __(ctx, "Upload Theme")}), &[]);
    if tabs.get("upload").is_some_and(truthy) && can(ctx, "upload_themes") {
        e(ctx, &format!(" <button type=\"button\" class=\"upload-view-toggle page-title-action hide-if-no-js\" aria-expanded=\"false\">{}</button>", __(ctx, "Upload Theme")));
    }
    e(ctx, "\n\t<hr class=\"wp-header-end\">\n\n\t");
    wp_admin_notice(ctx, &__(ctx, "The Theme Installer screen requires JavaScript."), &NoticeArgs { additional_classes: vec!["error".into(), "hide-if-js".into()], ..Default::default() });
    e(ctx, "\n\t<div class=\"upload-theme\">\n\t");
    install_themes_upload(ctx);
    e(ctx, "\t</div>\n\n\t<h2 class=\"screen-reader-text hide-if-no-js\">\n\t\t");
    e(ctx, &__(ctx, "Filter themes list"));
    e(ctx, "\t</h2>\n\n\t<div class=\"wp-filter hide-if-no-js\">\n\t\t<div class=\"filter-count\">\n\t\t\t<span class=\"count theme-count\"></span>\n\t\t</div>\n\n\t\t<ul class=\"filter-links\">\n\t\t\t<li><a href=\"#\" data-sort=\"popular\">");
    e(ctx, &_x(ctx, "Popular", "themes"));
    e(ctx, "</a></li>\n\t\t\t<li><a href=\"#\" data-sort=\"new\">");
    e(ctx, &_x(ctx, "Latest", "themes"));
    e(ctx, "</a></li>\n\t\t\t<li><a href=\"#\" data-sort=\"block-themes\">");
    e(ctx, &_x(ctx, "Block Themes", "themes"));
    e(ctx, "</a></li>\n\t\t\t<li><a href=\"#\" data-sort=\"favorites\">");
    e(ctx, &_x(ctx, "Favorites", "themes"));
    e(ctx, "</a></li>\n\t\t</ul>\n\n\t\t<button type=\"button\" class=\"button drawer-toggle\" aria-expanded=\"false\">");
    e(ctx, &__(ctx, "Feature Filter"));
    e(ctx, "</button>\n\n\t\t<form class=\"search-form\"><p class=\"search-box\"></p></form>\n\n\t\t<div class=\"favorites-form\">\n\t\t\t");
    let uid = current_user_id(ctx);
    let action = format!("save_wporg_username_{uid}");
    let user = match get(ctx, "_wpnonce") {
        Some(n) if rf_auth::nonces::wp_verify_nonce(ctx, &n, &action).is_some() => {
            let user = get(ctx, "user").map(Value::String).unwrap_or_else(|| rf_models::users::get_user_option(ctx, "wporg_favorites", 0));
            rf_models::users::update_user_meta(ctx, uid, "wporg_favorites", user.clone())?;
            user
        }
        _ => rf_models::users::get_user_option(ctx, "wporg_favorites", 0),
    };
    let user = if user == Value::Bool(false) { String::new() } else { vs(&user) };
    e(ctx, "\t\t\t<p class=\"install-help\">");
    e(ctx, &__(ctx, "If you have marked themes as favorites on WordPress.org, you can browse them here."));
    e(ctx, "</p>\n\n\t\t\t<p class=\"favorites-username\">\n\t\t\t\t<label for=\"wporg-username-input\">");
    e(ctx, &__(ctx, "Your WordPress.org username:"));
    e(ctx, "</label>\n\t\t\t\t<input type=\"hidden\" id=\"wporg-username-nonce\" name=\"_wpnonce\" value=\"");
    e(ctx, &esc_attr(ctx, &create_nonce(ctx, &action)));
    e(ctx, "\" />\n\t\t\t\t<input type=\"search\" id=\"wporg-username-input\" value=\"");
    e(ctx, &esc_attr(ctx, &user));
    e(ctx, "\" />\n\t\t\t\t<input type=\"button\" class=\"button favorites-form-submit\" value=\"");
    e(ctx, &esc_attr__(ctx, "Get Favorites"));
    e(ctx, "\" />\n\t\t\t</p>\n\t\t</div>\n\n\t\t<div class=\"filter-drawer\">\n\t\t\t<div class=\"buttons\">\n\t\t\t\t<button type=\"button\" class=\"apply-filters button\">");
    e(ctx, &__(ctx, "Apply Filters"));
    e(ctx, "<span></span></button>\n\t\t\t\t<button type=\"button\" class=\"clear-filters button\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Clear current filters"));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Clear"));
    e(ctx, "</button>\n\t\t\t</div>\n\t\t");
    for (group, features) in get_theme_feature_list() {
        e(ctx, "<fieldset class=\"filter-group\">");
        e(ctx, &format!("<legend>{}</legend>", esc_html(ctx, &__(ctx, group))));
        e(ctx, "<div class=\"filter-group-feature\">");
        for (feature, name) in features {
            let feature = esc_attr(ctx, feature);
            e(ctx, &format!("<input type=\"checkbox\" id=\"filter-id-{feature}\" value=\"{feature}\" /> "));
            e(ctx, &format!("<label for=\"filter-id-{feature}\">{}</label>", esc_html(ctx, &__(ctx, name))));
        }
        e(ctx, "</div>");
        e(ctx, "</fieldset>");
    }
    e(ctx, "\t\t\t<div class=\"buttons\">\n\t\t\t\t<button type=\"button\" class=\"apply-filters button\">");
    e(ctx, &__(ctx, "Apply Filters"));
    e(ctx, "<span></span></button>\n\t\t\t\t<button type=\"button\" class=\"clear-filters button\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Clear current filters"));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Clear"));
    e(ctx, "</button>\n\t\t\t</div>\n\t\t\t<div class=\"filtered-by\">\n\t\t\t\t<span>");
    e(ctx, &__(ctx, "Filtering by:"));
    e(ctx, "</span>\n\t\t\t\t<div class=\"tags\"></div>\n\t\t\t\t<button type=\"button\" class=\"button-link edit-filters\">");
    e(ctx, &__(ctx, "Edit Filters"));
    e(ctx, "</button>\n\t\t\t</div>\n\t\t</div>\n\t</div>\n\t<h2 class=\"screen-reader-text hide-if-no-js\">\n\t\t");
    e(ctx, &__(ctx, "Themes list"));
    e(ctx, "\t</h2>\n\t<div class=\"theme-browser content-filterable\"></div>\n\t<div class=\"theme-install-overlay wp-full-overlay expanded\"></div>\n\n\t<p class=\"no-themes\">");
    e(ctx, &__(ctx, "No themes found. Try a different search."));
    e(ctx, "</p>\n\t<span class=\"spinner\"></span>\n\n");
    if !tab.is_empty() {
        do_action(ctx, &format!("install_themes_{tab}"), &[json!(paged)]);
    }
    e(ctx, "</div>\n\n<script id=\"tmpl-theme\" type=\"text/template\">\n\t<# if ( data.screenshot_url ) { #>\n\t\t<div class=\"theme-screenshot\">\n\t\t\t<img src=\"{{ data.screenshot_url }}?ver={{ data.version }}\" alt=\"\" />\n\t\t</div>\n\t<# } else { #>\n\t\t<div class=\"theme-screenshot blank\"></div>\n\t<# } #>\n\n\t<# if ( data.installed ) { #>\n\t\t");
    wp_admin_notice(ctx, &_x(ctx, "Installed", "theme"), &NoticeArgs { kind: "success".into(), additional_classes: vec!["notice-alt".into()], ..Default::default() });
    e(ctx, "\t<# } #>\n\n\t<# if ( ! data.compatible_wp || ! data.compatible_php ) { #>\n\t\t<div class=\"notice notice-error notice-alt\"><p>\n\t\t\t<# if ( ! data.compatible_wp && ! data.compatible_php ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Both, true));
    e(ctx, "\t\t\t<# } else if ( ! data.compatible_wp ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Wp, true));
    e(ctx, "\t\t\t<# } else if ( ! data.compatible_php ) { #>\n\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Php, true));
    e(ctx, "\t\t\t<# } #>\n\t\t</p></div>\n\t<# } #>\n\n\t<span class=\"more-details\">");
    e(ctx, &_x(ctx, "Details &amp; Preview", "theme"));
    e(ctx, "</span>\n\t<div class=\"theme-author\">\n\t\t");
    printf(ctx, &__(ctx, "By %s"), &["{{ data.author }}"]);
    e(ctx, "\t</div>\n\n\t<div class=\"theme-id-container\">\n\t\t<h3 class=\"theme-name\">{{ data.name }}</h3>\n\n\t\t<div class=\"theme-actions\">\n\t\t\t<# if ( data.installed ) { #>\n\t\t\t\t<# if ( data.compatible_wp && data.compatible_php ) { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<# if ( data.activate_url ) { #>\n\t\t\t\t\t\t<# if ( ! data.active ) { #>\n\t\t\t\t\t\t\t<a class=\"button button-primary button-compact activate\" href=\"{{ data.activate_url }}\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<button class=\"button button-primary button-compact disabled\">");
    e(ctx, &_x(ctx, "Activated", "theme"));
    e(ctx, "</button>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<# if ( data.customize_url ) { #>\n\t\t\t\t\t\t<# if ( ! data.active ) { #>\n\t\t\t\t\t\t\t<# if ( ! data.block_theme ) { #>\n\t\t\t\t\t\t\t\t<a class=\"button button-compact load-customize\" href=\"{{ data.customize_url }}\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<a class=\"button button-compact load-customize\" href=\"{{ data.customize_url }}\">");
    e(ctx, &__(ctx, "Customize"));
    e(ctx, "</a>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<button class=\"button button-compact preview install-theme-preview\">");
    e(ctx, &esc_html_x(ctx, "Preview", "verb"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Cannot Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<# if ( data.activate_url ) { #>\n\t\t\t\t\t\t<a class=\"button button-primary button-compact disabled\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &_x(ctx, "Cannot Activate", "theme"));
    e(ctx, "</a>\n\t\t\t\t\t<# } #>\n\t\t\t\t\t<# if ( data.customize_url ) { #>\n\t\t\t\t\t\t<a class=\"button button-compact disabled\">");
    e(ctx, &__(ctx, "Live Preview"));
    e(ctx, "</a>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<button class=\"button button-compact disabled\">");
    e(ctx, &esc_html_x(ctx, "Preview", "verb"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } #>\n\t\t\t<# } else { #>\n\t\t\t\t<# if ( data.compatible_wp && data.compatible_php ) { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Install %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-primary button-compact theme-install\" data-name=\"{{ data.name }}\" data-slug=\"{{ data.id }}\" href=\"{{ data.install_url }}\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Install"));
    e(ctx, "</a>\n\t\t\t\t\t<button class=\"button button-compact preview install-theme-preview\">");
    e(ctx, &esc_html_x(ctx, "Preview", "verb"));
    e(ctx, "</button>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Cannot Install %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<a class=\"button button-primary button-compact disabled\" data-name=\"{{ data.name }}\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &_x(ctx, "Cannot Install", "theme"));
    e(ctx, "</a>\n\t\t\t\t\t<button class=\"button button-compact disabled\">");
    e(ctx, &esc_html_x(ctx, "Preview", "verb"));
    e(ctx, "</button>\n\t\t\t\t<# } #>\n\t\t\t<# } #>\n\t\t</div>\n\t</div>\n</script>\n\n<script id=\"tmpl-theme-preview\" type=\"text/template\">\n\t<div class=\"wp-full-overlay-sidebar\">\n\t\t<div class=\"wp-full-overlay-header\">\n\t\t\t<button class=\"close-full-overlay\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Close"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<button class=\"previous-theme\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Previous theme"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<button class=\"next-theme\"><span class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Next theme"));
    e(ctx, "\t\t\t</span></button>\n\t\t\t<# if ( data.installed ) { #>\n\t\t\t\t<# if ( data.compatible_wp && data.compatible_php ) { #>\n\t\t\t\t\t");
    let aria_label = sprintf(&_x(ctx, "Activate %s", "theme"), &["{{ data.name }}"]);
    e(ctx, "\t\t\t\t\t<# if ( ! data.active ) { #>\n\t\t\t\t\t\t<a class=\"button button-primary activate\" href=\"{{ data.activate_url }}\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &aria_label));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Activate"));
    e(ctx, "</a>\n\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t<button class=\"button button-primary disabled\">");
    e(ctx, &_x(ctx, "Activated", "theme"));
    e(ctx, "</button>\n\t\t\t\t\t<# } #>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t<a class=\"button button-primary disabled\" >");
    e(ctx, &_x(ctx, "Cannot Activate", "theme"));
    e(ctx, "</a>\n\t\t\t\t<# } #>\n\t\t\t<# } else { #>\n\t\t\t\t<# if ( data.compatible_wp && data.compatible_php ) { #>\n\t\t\t\t\t<a href=\"{{ data.install_url }}\" class=\"button button-primary theme-install\" data-name=\"{{ data.name }}\" data-slug=\"{{ data.id }}\">");
    e(ctx, &__(ctx, "Install"));
    e(ctx, "</a>\n\t\t\t\t<# } else { #>\n\t\t\t\t\t<a class=\"button button-primary disabled\" >");
    e(ctx, &_x(ctx, "Cannot Install", "theme"));
    e(ctx, "</a>\n\t\t\t\t<# } #>\n\t\t\t<# } #>\n\t\t</div>\n\t\t<div class=\"wp-full-overlay-sidebar-content\">\n\t\t\t<div class=\"install-theme-info\">\n\t\t\t\t<h3 class=\"theme-name\">{{ data.name }}</h3>\n\t\t\t\t\t<span class=\"theme-by\">\n\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "By %s"), &["{{ data.author }}"]);
    e(ctx, "\t\t\t\t\t</span>\n\n\t\t\t\t\t<div class=\"theme-screenshot\">\n\t\t\t\t\t\t<img class=\"theme-screenshot\" src=\"{{ data.screenshot_url }}?ver={{ data.version }}\" alt=\"\" />\n\t\t\t\t\t</div>\n\n\t\t\t\t\t<div class=\"theme-details\">\n\t\t\t\t\t\t<# if ( data.rating ) { #>\n\t\t\t\t\t\t\t<div class=\"theme-rating\">\n\t\t\t\t\t\t\t\t{{{ data.stars }}}\n\t\t\t\t\t\t\t\t<a class=\"num-ratings\" href=\"{{ data.reviews_url }}\">\n\t\t\t\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "(%s ratings)"), &["{{ data.num_ratings }}"]);
    e(ctx, "\t\t\t\t\t\t\t\t</a>\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t<span class=\"no-rating\">");
    e(ctx, &__(ctx, "This theme has not been rated yet."));
    e(ctx, "</span>\n\t\t\t\t\t\t<# } #>\n\n\t\t\t\t\t\t<div class=\"theme-version\">\n\t\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "Version: %s"), &["{{ data.version }}"]);
    e(ctx, "\t\t\t\t\t\t</div>\n\n\t\t\t\t\t\t<# if ( ! data.compatible_wp || ! data.compatible_php ) { #>\n\t\t\t\t\t\t\t<div class=\"notice notice-error notice-alt notice-large\"><p>\n\t\t\t\t\t\t\t\t<# if ( ! data.compatible_wp && ! data.compatible_php ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Both, true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } else if ( ! data.compatible_wp ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Wp, true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } else if ( ! data.compatible_php ) { #>\n\t\t\t\t\t\t\t\t\t");
    e(ctx, &theme_incompat(ctx, Need::Php, true));
    e(ctx, "\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t</p></div>\n\t\t\t\t\t\t<# } #>\n\n\t\t\t\t\t\t<div class=\"theme-description\">{{{ data.description }}}</div>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t<div class=\"wp-full-overlay-footer\">\n\t\t\t\t<button type=\"button\" class=\"collapse-sidebar button\" aria-expanded=\"true\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Collapse Sidebar"));
    e(ctx, "\">\n\t\t\t\t\t<span class=\"collapse-sidebar-arrow\" aria-hidden=\"true\"></span>\n\t\t\t\t\t<span class=\"collapse-sidebar-label\">");
    e(ctx, &__(ctx, "Collapse"));
    e(ctx, "</span>\n\t\t\t\t</button>\n\t\t\t</div>\n\t\t</div>\n\t\t<div class=\"wp-full-overlay-main\">\n\t\t<iframe src=\"{{ data.preview_url }}\" title=\"");
    e(ctx, &esc_attr_x(ctx, "Preview", "noun"));
    e(ctx, "\"></iframe>\n\t</div>\n</script>\n\n");
    wp_print_request_filesystem_credentials_modal(ctx);
    wp_print_admin_notice_templates(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// The theme-install.php hooks of admin-filters.php.
pub fn register_hooks(h: &mut rf_core::hooks::Hooks) {
    h.add_action("install_themes_pre_theme-information", "install_theme_information", 10, |ctx, _| {
        crate::plugin_install_screen::exit_on_halt(ctx, install_theme_information(ctx))
    });
}

/// `install_theme_information()` (the `install_themes_pre_theme-information` action):
/// offline the API error is fatal.
fn install_theme_information(ctx: &Ctx) -> RfResult<()> {
    let slug = req(ctx, "theme").map(Value::String).unwrap_or(Value::Null);
    match crate::wporg::themes_api(ctx, "theme_information", json!({"slug": slug})) {
        Err(err) => Err(rf_auth::die::wp_die(ctx, &err, "", rf_auth::die::DieArgs::default())),
        Ok(_) => Err(die_status(ctx, crate::upgrader::OFFLINE_MESSAGE, 500)),
    }
}
