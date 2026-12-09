//! Simple screens: `wp-admin/tools.php`, `wp-admin/privacy.php`, `wp-admin/freedoms.php`,
//! `wp-admin/contribute.php`.

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::util::*;
use rf_core::hooks::do_action;
use rf_core::{Ctx, Response, RfResult};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `wp_redirect( $url, 301 ); exit;`.
fn redirect_301(ctx: &Ctx, url: &str) -> rf_core::RfError {
    match rf_auth::redirect::wp_redirect(ctx, url, 301) {
        Ok(_) => rf_auth::redirect::exit(),
        Err(e) => e,
    }
}

/// `wp-admin/privacy.php`.
pub fn privacy_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if rf_auth::branding::enabled(ctx) {
        return crate::rustfolio_about::page(ctx, "privacy.php");
    }
    crate::state::set_title(ctx, &__(ctx, "Privacy"));
    admin_header(ctx)?;
    e(ctx, "<div class=\"wrap about__container\">\n\n\t<div class=\"about__header\">\n\t\t<div class=\"about__header-title\">\n\t\t\t<h1>\n\t\t\t\t");
    e(ctx, &__(ctx, "Privacy"));
    e(ctx, "\t\t\t</h1>\n\t\t</div>\n\n\t\t<div class=\"about__header-text\">\n\t\t\t");
    e(ctx, &__(ctx, "WordPress.org takes privacy and transparency very seriously"));
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &__(ctx, "Secondary menu")));
    e(ctx, "\">\n\t\t<a href=\"about.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "What&#8217;s New"));
    e(ctx, "</a>\n\t\t<a href=\"credits.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Credits"));
    e(ctx, "</a>\n\t\t<a href=\"freedoms.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Freedoms"));
    e(ctx, "</a>\n\t\t<a href=\"privacy.php\" class=\"nav-tab nav-tab-active\" aria-current=\"page\">");
    e(ctx, &__(ctx, "Privacy"));
    e(ctx, "</a>\n\t\t<a href=\"contribute.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Get Involved"));
    e(ctx, "</a>\n\t</nav>\n\n\t<div class=\"about__section has-2-columns is-wider-right\">\n\t\t<div class=\"column about__image\">\n\t\t\t<img class=\"privacy-image\" src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/privacy.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" />\n\t\t</div>\n\t\t<div class=\"column is-vertically-aligned-center\">\n\t\t\t<p>");
    e(ctx, &__(ctx, "From time to time, your WordPress site may send data to WordPress.org &#8212; including, but not limited to &#8212; the version you are using, and a list of installed plugins and themes."));
    e(ctx, "</p>\n\n\t\t\t<p>\n\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "This data is used to provide general enhancements to WordPress, which includes helping to protect your site by finding and automatically installing new updates. It is also used to calculate statistics, such as those shown on the <a href=\"%s\">WordPress.org stats page</a>."), &[&__(ctx, "https://wordpress.org/about/stats/")]));
    e(ctx, "\t\t\t</p>\n\n\t\t\t<p>\n\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "WordPress.org takes privacy and transparency very seriously. To learn more about what data is collected, and how it is used, please visit <a href=\"%s\">the WordPress.org Privacy Policy</a>."), &[&__(ctx, "https://wordpress.org/about/privacy/")]));
    e(ctx, "\t\t\t</p>\n\t\t</div>\n\t</div>\n\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/freedoms.php`.
pub fn freedoms_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if get_isset(ctx, "privacy-notice") {
        return Err(redirect_301(ctx, &admin_url(ctx, "privacy.php")));
    }
    if rf_auth::branding::enabled(ctx) {
        return crate::rustfolio_about::page(ctx, "freedoms.php");
    }
    crate::state::set_title(ctx, &__(ctx, "Freedoms"));
    admin_header(ctx)?;
    e(ctx, "<div class=\"wrap about__container\">\n\n\t<div class=\"about__header\">\n\t\t<div class=\"about__header-title\">\n\t\t\t<h1>\n\t\t\t\t");
    e(ctx, &__(ctx, "The Four Freedoms"));
    e(ctx, "\t\t\t</h1>\n\t\t</div>\n\n\t\t<div class=\"about__header-text\">\n\t\t\t");
    e(ctx, &__(ctx, "WordPress is free and open source software"));
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &__(ctx, "Secondary menu")));
    e(ctx, "\">\n\t\t<a href=\"about.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "What&#8217;s New"));
    e(ctx, "</a>\n\t\t<a href=\"credits.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Credits"));
    e(ctx, "</a>\n\t\t<a href=\"freedoms.php\" class=\"nav-tab nav-tab-active\" aria-current=\"page\">");
    e(ctx, &__(ctx, "Freedoms"));
    e(ctx, "</a>\n\t\t<a href=\"privacy.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Privacy"));
    e(ctx, "</a>\n\t\t<a href=\"contribute.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Get Involved"));
    e(ctx, "</a>\n\t</nav>\n\n\t<div class=\"about__section is-feature\">\n\t\t<p class=\"about-description\">\n\t\t");
    e(ctx, &sprintf(&__(ctx, "WordPress comes with some awesome, worldview-changing rights courtesy of its <a href=\"%s\">license</a>, the GPL."), &[&__(ctx, "https://wordpress.org/about/license/")]));
    e(ctx, "\t\t</p>\n\t</div>\n\n\t<div class=\"about__section has-2-columns\">\n\t\t<div class=\"column aligncenter\">\n\t\t\t<img class=\"freedom-image\" src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/freedom-1.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" />\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "The 1st Freedom"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "To run the program for any purpose."));
    e(ctx, "</p>\n\t\t</div>\n\t\t<div class=\"column aligncenter\">\n\t\t\t<img class=\"freedom-image\" src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/freedom-2.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" />\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "The 2nd Freedom"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "To study how the program works and change it to make it do what you wish."));
    e(ctx, "</p>\n\t\t</div>\n\t\t<div class=\"column aligncenter\">\n\t\t\t<img class=\"freedom-image\" src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/freedom-3.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" />\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "The 3rd Freedom"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "To redistribute."));
    e(ctx, "</p>\n\t\t</div>\n\t\t<div class=\"column aligncenter\">\n\t\t\t<img class=\"freedom-image\" src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/freedom-4.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" />\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "The 4th Freedom"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "To distribute copies of your modified versions to others."));
    e(ctx, "</p>\n\t\t</div>\n\t</div>\n\n\t<div class=\"about__section has-1-column\">\n\t\t<div class=\"column\">\n\t\t\t<p>\n\t\t\t");
    e(ctx, &sprintf(&__(ctx, "WordPress grows when people like you tell their friends about it, and the thousands of businesses and services that are built on and around WordPress share that fact with their users. The WordPress community is flattered every time someone spreads the good word, just make sure to <a href=\"%s\">check out the WordPress Foundation trademark guidelines</a> first."), &["https://wordpressfoundation.org/trademark-policy/"]));
    e(ctx, "\t\t\t</p>\n\n\t\t\t<p>\n\t\t\t");
    let plugins_url = if can(ctx, "activate_plugins") { admin_url(ctx, "plugins.php") } else { __(ctx, "https://wordpress.org/plugins/") };
    let themes_url = if can(ctx, "switch_themes") { admin_url(ctx, "themes.php") } else { __(ctx, "https://wordpress.org/themes/") };
    e(ctx, &sprintf(
        &__(ctx, "Every plugin and theme in WordPress.org&#8217;s directory is 100%% GPL or a similarly free and compatible license, so you can feel safe finding <a href=\"%1$s\">plugins</a> and <a href=\"%2$s\">themes</a> there. If you get a plugin or theme from another source, make sure to <a href=\"%3$s\">ask them if it&#8217;s GPL</a> first. If they do not respect the WordPress license, it is not recommended to use them."),
        &[&plugins_url, &themes_url, &__(ctx, "https://wordpress.org/about/license/")],
    ));
    e(ctx, "\t\t\t</p>\n\t\t</div>\n\t</div>\n\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/tools.php` (the personal-data `page=` POST forwards are not ported: those
/// screens are not implemented).
pub fn tools_php(ctx: &Ctx) -> RfResult<Response> {
    if get_isset(ctx, "wp-privacy-policy-guide") {
        return Err(redirect_301(ctx, &admin_url(ctx, "options-privacy.php?tab=policyguide")));
    }
    match get(ctx, "page").as_deref() {
        Some("export_personal_data") => return Err(redirect_301(ctx, &admin_url(ctx, "export-personal-data.php"))),
        Some("remove_personal_data") => return Err(redirect_301(ctx, &admin_url(ctx, "erase-personal-data.php"))),
        _ => {}
    }
    admin_bootstrap(ctx)?;
    let title = __(ctx, "Tools");
    crate::state::set_title(ctx, &title);
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("converter", &__(ctx, "Categories and Tags Converter"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "Categories have hierarchy, meaning that you can nest sub-categories. Tags do not have hierarchy and cannot be nested. Sometimes people start out using one on their posts, then later realize that the other would work better for their content."),
            __(ctx, "The Categories and Tags Converter link on this screen will take you to the Import screen, where that Converter is one of the plugins you can install. Once that plugin is installed, the Activate Plugin &amp; Run Importer link will take you to a screen where you can choose to convert tags into categories or vice versa.")
        )));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/tools-screen/\">Documentation on Tools</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    admin_header(ctx)?;
    e(ctx, "<div class=\"wrap\">\n<h1>");
    e(ctx, &esc_html(ctx, &title));
    e(ctx, "</h1>\n");
    let show_converter = can(ctx, "import") && {
        let cap = |t: &str| rf_models::taxonomies::get_taxonomy(ctx, t).and_then(|x| x.cap.get("manage_terms").cloned()).unwrap_or_default();
        can(ctx, &cap("category")) || can(ctx, &cap("post_tag"))
    };
    if show_converter {
        e(ctx, "\t\t<div class=\"card\">\n\t\t\t<h2 class=\"title\">");
        e(ctx, &__(ctx, "Categories and Tags Converter"));
        e(ctx, "</h2>\n\t\t\t<p>\n\t\t\t");
        e(ctx, &sprintf(&__(ctx, "If you want to convert your categories to tags (or vice versa), use the <a href=\"%s\">Categories and Tags Converter</a> available from the Import screen."), &["import.php"]));
        e(ctx, "\t\t\t</p>\n\t\t</div>\n\t\t");
    }
    do_action(ctx, "tool_box", &[]);
    e(ctx, "</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/contribute.php`.
pub fn contribute_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if rf_auth::branding::enabled(ctx) {
        return crate::rustfolio_about::page(ctx, "contribute.php");
    }
    crate::state::set_title(ctx, &__(ctx, "Get Involved"));
    admin_header(ctx)?;
    e(ctx, "<div class=\"wrap about__container\">\n\n\t<div class=\"about__header\">\n\t\t<div class=\"about__header-title\">\n\t\t\t<h1>\n\t\t\t\t");
    e(ctx, &__(ctx, "Get Involved"));
    e(ctx, "\t\t\t</h1>\n\t\t</div>\n\n\t\t<div class=\"about__header-text\">\n\t\t\t");
    e(ctx, &__(ctx, "Be the future of WordPress"));
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &__(ctx, "Secondary menu")));
    e(ctx, "\">\n\t\t<a href=\"about.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "What&#8217;s New"));
    e(ctx, "</a>\n\t\t<a href=\"credits.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Credits"));
    e(ctx, "</a>\n\t\t<a href=\"freedoms.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Freedoms"));
    e(ctx, "</a>\n\t\t<a href=\"privacy.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Privacy"));
    e(ctx, "</a>\n\t\t<a href=\"contribute.php\" class=\"nav-tab nav-tab-active\" aria-current=\"page\">");
    e(ctx, &__(ctx, "Get Involved"));
    e(ctx, "</a>\n\t</nav>\n\n\t<div class=\"about__section has-2-columns is-wider-right\">\n\t\t<div class=\"column\">\n\t\t\t<img src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/contribute-main.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" width=\"290\" height=\"290\" />\n\t\t</div>\n\t\t<div class=\"column is-vertically-aligned-center\">\n\t\t\t<p>");
    e(ctx, &__(ctx, "Do you use WordPress for work, for personal projects, or even just for fun? You can help shape the long-term success of the open source project that powers millions of websites around the world."));
    e(ctx, "</p>\n\t\t\t<p>");
    e(ctx, &__(ctx, "Join the diverse WordPress contributor community and connect with other people who are passionate about maintaining a free and open web."));
    e(ctx, "</p>\n\n\t\t\t<ul>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "Be part of a global open source community."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "Apply your skills or learn new ones."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "Grow your network and make friends."));
    e(ctx, "</li>\n\t\t\t</ul>\n\t\t</div>\n\t</div>\n\n\t<div class=\"about__section has-2-columns is-wider-left\">\n\t\t<div class=\"column is-vertically-aligned-center\">\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "No-code contribution"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "WordPress may thrive on technical contributions, but you don&#8217;t have to code to contribute. Here are some of the ways you can make an impact without writing a single line of code:"));
    e(ctx, "</p>\n\t\t\t<ul>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Share</strong> your knowledge in the WordPress support forums."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Write</strong> or improve documentation for WordPress."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Translate</strong> WordPress into your local language."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Create</strong> and improve WordPress educational materials."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Promote</strong> the WordPress project to your community."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Curate</strong> submissions or take photos for the Photo Directory."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Organize</strong> or participate in local Meetups and WordCamps."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Lend</strong> your creative imagination to the WordPress UI design."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Edit</strong> videos and add captions to WordPress.tv."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Explore</strong> ways to reduce the environmental impact of websites."));
    e(ctx, "</li>\n\t\t\t</ul>\n\t\t</div>\n\t\t<div class=\"column\">\n\t\t\t<img src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/contribute-no-code.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" width=\"290\" height=\"290\" />\n\t\t</div>\n\t</div>\n\t<div class=\"about__section has-2-columns is-wider-right\">\n\t\t<div class=\"column\">\n\t\t\t<img src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/contribute-code.svg?ver=6.5")));
    e(ctx, "\" alt=\"\" width=\"290\" height=\"290\" />\n\t\t</div>\n\t\t<div class=\"column is-vertically-aligned-center\">\n\t\t\t<h2 class=\"is-smaller-heading\">");
    e(ctx, &__(ctx, "Code-based contribution"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "If you do code, or want to learn how, you can contribute technically in numerous ways:"));
    e(ctx, "</p>\n\t\t\t<ul>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Find</strong> and report bugs in the WordPress core software."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Test</strong> new releases and proposed features for the Block Editor."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Write</strong> and submit patches to fix bugs or help build new features."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "<strong>Contribute</strong> to the code, improve the UX, and test the WordPress app."));
    e(ctx, "</li>\n\t\t\t</ul>\n\t\t\t<p>");
    e(ctx, &__(ctx, "WordPress embraces new technologies, while being committed to backward compatibility. The WordPress project uses the following languages and libraries:"));
    e(ctx, "</p>\n\t\t\t<ul>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "WordPress Core and Block Editor: HTML, CSS, PHP, SQL, JavaScript, and React."));
    e(ctx, "</li>\n\t\t\t\t<li>");
    e(ctx, &__(ctx, "WordPress app: Kotlin, Java, Swift, Objective-C, Vue, Python, and TypeScript."));
    e(ctx, "</li>\n\t\t\t</ul>\n\t\t</div>\n\t</div>\n\n\t<div class=\"about__section is-feature has-subtle-background-color\">\n\t\t<div class=\"column\">\n\t\t\t<h2>");
    e(ctx, &__(ctx, "Shape the future of the web with WordPress"));
    e(ctx, "</h2>\n\t\t\t<p>");
    e(ctx, &__(ctx, "Finding the area that aligns with your skills and interests is the first step toward meaningful contribution. With more than 20 Make WordPress teams working on different parts of the open source WordPress project, there&#8217;s a place for everyone, no matter what your skill set is."));
    e(ctx, "</p>\n\t\t\t<p><a href=\"");
    e(ctx, &esc_url(ctx, &__(ctx, "https://make.wordpress.org/contribute/")));
    e(ctx, "\">");
    e(ctx, &__(ctx, "Find your team &rarr;"));
    e(ctx, "</a></p>\n\t\t</div>\n\t</div>\n\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/my-sites.php` (single site: `wp_die( 'Multisite support is not enabled.' )`).
pub fn my_sites_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    Err(die(ctx, &__(ctx, "Multisite support is not enabled.")))
}

/// `wp-admin/link-manager.php`, `link-add.php`, `link.php`: the Links Manager is disabled
/// by default (`link_manager_enabled` = 0 maps `manage_links` to `do_not_allow`), so these
/// end in `admin.php`'s access check or the capability check below.
/// TODO: the Links Manager screens themselves (`WP_Links_List_Table`, link editing) for
/// sites that re-enable it.
pub fn link_manager_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    match crate::state::pagenow(ctx).as_str() {
        "link.php" => {
            if !can(ctx, "manage_links") {
                wp_link_manager_disabled_message(ctx);
                ctx.check_exit()?;
            }
            // No action (or an action needing the Links Manager): PHP outputs nothing.
            Ok(finish(ctx))
        }
        "link-add.php" => Err(die(ctx, &__(ctx, "Sorry, you are not allowed to add links to this site."))),
        _ => Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit the links for this site."))),
    }
}

/// `wp_link_manager_disabled_message()` (`admin_page_access_denied`): on the Links Manager
/// screens, tell users who could manage links to install/activate the Link Manager plugin.
pub fn wp_link_manager_disabled_message(ctx: &Ctx) {
    let pagenow = crate::state::pagenow(ctx);
    if !["link-manager.php", "link-add.php", "link.php"].contains(&pagenow.as_str()) {
        return;
    }
    rf_core::hooks::add_filter(ctx, "pre_option_link_manager_enabled", "__return_true", 100, |_, _, _| rf_core::Value::Bool(true));
    let really = can(ctx, "manage_links");
    rf_core::hooks::remove_filter(ctx, "pre_option_link_manager_enabled", "__return_true", Some(100));
    if !really {
        return;
    }
    let file = "link-manager/link-manager.php";
    let installed = ctx.app.plugins.iter().any(|p| p.file() == file);
    let r = if !installed {
        if !can(ctx, "install_plugins") {
            return;
        }
        let url = rf_auth::nonces::wp_nonce_url(ctx, &self_admin_url(ctx, "update.php?action=install-plugin&plugin=link-manager"), "install-plugin_link-manager", "_wpnonce");
        sprintf(&__(ctx, "If you are looking to use the link manager, please install the <a href=\"%s\">Link Manager plugin</a>."), &[&esc_url(ctx, &url)])
    } else if !rf_core::plugin::is_plugin_active(ctx, file) {
        if !can(ctx, "activate_plugins") {
            return;
        }
        let url = rf_auth::nonces::wp_nonce_url(ctx, &self_admin_url(ctx, &format!("plugins.php?action=activate&plugin={file}")), &format!("activate-plugin_{file}"), "_wpnonce");
        sprintf(&__(ctx, "Please activate the <a href=\"%s\">Link Manager plugin</a> to use the link manager."), &[&esc_url(ctx, &url)])
    } else {
        return;
    };
    let err = die(ctx, &r);
    if let rf_core::RfError::Halt(resp) = err {
        ctx.exit(Some(*resp));
    }
}

/// `wp-admin/moderation.php`: redirects to the pending comments. It only loads
/// `wp-load.php` (no admin bootstrap, no auth check, no admin headers).
pub fn moderation_php(ctx: &Ctx) -> RfResult<Response> {
    Err(redirect_exit(ctx, &admin_url(ctx, "edit-comments.php?comment_status=moderated")))
}

/// `wp_credits( $version, $locale )`: the cached `wordpress_credits_{locale}` site transient
/// when it matches the running version. The api.wordpress.org request PHP makes on a miss is
/// not made (no outgoing HTTP), so a miss is PHP's failed-request `false` (`None`).
pub fn wp_credits(ctx: &Ctx) -> Option<rf_core::Value> {
    let version = rf_core::WP_VERSION;
    let locale = rf_l10n::get_user_locale(ctx, 0);
    let results = rf_core::options::get_site_transient(ctx, &format!("wordpress_credits_{locale}"));
    let is_array = results.is_object() || results.is_array();
    let data_version = results.get("data").and_then(|d| d.get("version")).map(rf_core::php::to_php_string);
    if !is_array || version.contains('-') || data_version.is_some_and(|v| !version.starts_with(&v)) {
        return None;
    }
    Some(results)
}

/// `wp_credits_section_title( $group_data )`.
pub fn wp_credits_section_title(ctx: &Ctx, group: Option<&rf_core::Value>) {
    use rf_core::php::{to_php_string, truthy};
    let Some(g) = group.filter(|g| g.as_object().is_some_and(|m| !m.is_empty()) || g.as_array().is_some_and(|a| !a.is_empty())) else { return };
    let name = g.get("name").cloned().unwrap_or_default();
    if !truthy(&name) {
        return;
    }
    let name = to_php_string(&name);
    let title = if name == "Translators" {
        _x(ctx, "Translators", "Translate this to be the equivalent of English Translators in your language for the credits page Translators section")
    } else if let Some(ph) = g.get("placeholders").filter(|p| !p.is_null()) {
        let args: Vec<String> = match ph {
            rf_core::Value::Array(a) => a.iter().map(to_php_string).collect(),
            rf_core::Value::Object(m) => m.values().map(to_php_string).collect(),
            other => vec![to_php_string(other)],
        };
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        sprintf(&rf_l10n::l10n::translate(ctx, &name, "default"), &refs)
    } else {
        rf_l10n::l10n::translate(ctx, &name, "default")
    };
    ctx.echo(&format!("<h2 class=\"wp-people-group-title\">{}</h2>\n", esc_html(ctx, &title)));
}

/// `wp_credits_section_list( $credits, $slug )` (`shuffle` groups keep their API order).
pub fn wp_credits_section_list(ctx: &Ctx, credits: &rf_core::Value, slug: &str) {
    use rf_core::Value;
    use rf_core::php::to_php_string;
    let Some(g) = credits.get("groups").and_then(|g| g.get(slug)).filter(|g| g.as_object().is_some_and(|m| !m.is_empty())) else { return };
    let profiles = credits.get("data").and_then(|d| d.get("profiles")).map(to_php_string).unwrap_or_default();
    let items: Vec<Value> = match g.get("data") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        _ => Vec::new(),
    };
    let idx = |v: &Value, i: usize| match v {
        Value::Array(a) => a.get(i).map(to_php_string).unwrap_or_default(),
        Value::Object(m) => m.get(&i.to_string()).map(to_php_string).unwrap_or_default(),
        other if i == 0 => to_php_string(other),
        _ => String::new(),
    };
    let kind = g.get("type").map(to_php_string).unwrap_or_default();
    match kind.as_str() {
        "list" => {
            let links: Vec<Value> = match g.get("data") {
                Some(Value::Object(m)) => m
                    .iter()
                    .map(|(user, name)| Value::String(format!("<a href=\"{}\">{}</a>", esc_url(ctx, &sprintf(&profiles, &[user])), esc_html(ctx, &to_php_string(name)))))
                    .collect(),
                _ => Vec::new(),
            };
            ctx.echo(&format!("<p class=\"wp-credits-list\">{}</p>\n\n", rf_formatting::text::wp_sprintf_l(ctx, "%l.", &Value::Array(links))));
        }
        "libraries" => {
            let links: Vec<Value> = items.iter().map(|d| Value::String(format!("<a href=\"{}\">{}</a>", esc_url(ctx, &idx(d, 1)), esc_html(ctx, &idx(d, 0))))).collect();
            ctx.echo(&format!("<p class=\"wp-credits-list\">{}</p>\n\n", rf_formatting::text::wp_sprintf_l(ctx, "%l.", &Value::Array(links))));
        }
        _ => {
            let compact = kind == "compact";
            ctx.echo(&format!("<ul class=\"wp-people-group {}\" id=\"wp-people-group-{slug}\">\n", if compact { "compact" } else { "" }));
            for p in &items {
                ctx.echo(&format!("<li class=\"wp-person\" id=\"wp-person-{}\">\n\t", esc_attr(ctx, &idx(p, 2))));
                ctx.echo(&format!("<a href=\"{}\" class=\"web\">", esc_url(ctx, &sprintf(&profiles, &[&idx(p, 2)]))));
                let size = if compact { 80 } else { 160 };
                let who = crate::avatar::AvatarFor::Email(format!("{}@sha256.gravatar.com", idx(p, 1)));
                let url = |s: i64| crate::avatar::get_avatar_data(ctx, &who, &rf_core::json!({"size": s})).get("url").map(to_php_string).unwrap_or_default();
                ctx.echo(&format!(
                    "<span class=\"wp-person-avatar\"><img src=\"{}\" srcset=\"{} 2x\" class=\"gravatar\" alt=\"\" /></span>\n",
                    esc_url(ctx, &url(size)),
                    esc_url(ctx, &url(size * 2))
                ));
                ctx.echo(&format!("{}</a>\n\t", esc_html(ctx, &idx(p, 0))));
                let title = idx(p, 3);
                if !compact && !title.is_empty() && title != "0" {
                    ctx.echo(&format!("<span class=\"title\">{}</span>\n", rf_l10n::l10n::translate(ctx, &title, "default")));
                }
                ctx.echo("</li>\n");
            }
            ctx.echo("</ul>\n");
        }
    }
}

/// `wp-admin/credits.php`.
pub fn credits_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if rf_auth::branding::enabled(ctx) {
        return crate::rustfolio_about::page(ctx, "credits.php");
    }
    crate::state::set_title(ctx, &__(ctx, "Credits"));
    admin_header(ctx)?;
    let credits = wp_credits(ctx);
    e(ctx, &format!(
        "<div class=\"wrap about__container\">\n\n\t<div class=\"about__header\">\n\t\t<div class=\"about__header-title\">\n\t\t\t<h1>\n\t\t\t\t{}\t\t\t</h1>\n\t\t</div>\n\n\t\t<div class=\"about__header-text\">\n\t\t\t{}\t\t</div>\n\t</div>\n\n\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"{}\">\n\t\t<a href=\"about.php\" class=\"nav-tab\">{}</a>\n\t\t<a href=\"credits.php\" class=\"nav-tab nav-tab-active\" aria-current=\"page\">{}</a>\n\t\t<a href=\"freedoms.php\" class=\"nav-tab\">{}</a>\n\t\t<a href=\"privacy.php\" class=\"nav-tab\">{}</a>\n\t\t<a href=\"contribute.php\" class=\"nav-tab\">{}</a>\n\t</nav>\n\n\t<div class=\"about__section has-1-column has-gutters\">\n\t\t<div class=\"column aligncenter\">\n\t\t\t\n\t\t\t<p>\n\t\t\t\t",
        __(ctx, "Contributors"),
        __(ctx, "Created by a worldwide team of passionate individuals"),
        esc_attr(ctx, &__(ctx, "Secondary menu")),
        __(ctx, "What&#8217;s New"),
        __(ctx, "Credits"),
        __(ctx, "Freedoms"),
        __(ctx, "Privacy"),
        __(ctx, "Get Involved"),
    ));
    if credits.is_none() {
        e(ctx, &sprintf(&__(ctx, "WordPress is created by a <a href=\"%1$s\">worldwide team</a> of passionate individuals."), &[&__(ctx, "https://wordpress.org/about/")]));
    } else {
        e(ctx, &__(ctx, "Want to see your name in lights on this page?"));
    }
    e(ctx, &format!(
        "\t\t\t\t<br />\n\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t</p>\n\n\t\t\t\t\t</div>\n\t</div>\n\n",
        esc_url(ctx, &__(ctx, "https://make.wordpress.org/contribute/")),
        __(ctx, "Get involved in WordPress.")
    ));
    let Some(credits) = credits else {
        e(ctx, "</div>");
        admin_footer(ctx);
        return Ok(finish(ctx));
    };
    let group = |slug: &str| credits.get("groups").and_then(|g| g.get(slug));
    e(ctx, "\n\t<hr class=\"is-large\" />\n\n\t<div class=\"about__section\">\n\t\t<div class=\"column is-edge-to-edge\">\n\t\t\t");
    wp_credits_section_title(ctx, group("core-developers"));
    e(ctx, "\t\t\t");
    wp_credits_section_list(ctx, &credits, "core-developers");
    e(ctx, "\t\t\t");
    wp_credits_section_list(ctx, &credits, "contributing-developers");
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<hr />\n\n\t<div class=\"about__section\">\n\t\t<div class=\"column\">\n\t\t\t");
    wp_credits_section_title(ctx, group("props"));
    e(ctx, "\t\t\t");
    wp_credits_section_list(ctx, &credits, "props");
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<hr />\n\n\t");
    if group("translators").is_some() || group("validators").is_some() {
        e(ctx, "\t<div class=\"about__section\">\n\t\t<div class=\"column\">\n\t\t\t");
        wp_credits_section_title(ctx, group("validators"));
        e(ctx, "\t\t\t");
        wp_credits_section_list(ctx, &credits, "validators");
        e(ctx, "\t\t\t");
        wp_credits_section_list(ctx, &credits, "translators");
        e(ctx, "\t\t</div>\n\t</div>\n\n\t<hr />\n\t");
    }
    e(ctx, "\n\t<div class=\"about__section\">\n\t\t<div class=\"column\">\n\t\t\t");
    wp_credits_section_title(ctx, group("libraries"));
    e(ctx, "\t\t\t");
    wp_credits_section_list(ctx, &credits, "libraries");
    e(ctx, "\t\t</div>\n\t</div>\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/ms-admin.php`, `ms-edit.php`, `ms-options.php`, `ms-sites.php`, `ms-themes.php`,
/// `ms-upgrade-network.php`, `ms-users.php`: admin.php, then
/// `wp_redirect( network_admin_url( $path ) )` (`admin_url( $path )` on a single site).
pub fn ms_redirect_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let path = match crate::state::pagenow(ctx).as_str() {
        "ms-options.php" => "settings.php",
        "ms-sites.php" => "sites.php",
        "ms-themes.php" => "themes.php",
        "ms-upgrade-network.php" => "upgrade.php",
        "ms-users.php" => "users.php",
        _ => "",
    };
    Err(redirect_exit(ctx, &admin_url(ctx, path)))
}

/// `wp-admin/ms-delete-site.php` on a single site: admin.php, then
/// `wp_die( __( 'Multisite support is not enabled.' ) )`.
pub fn ms_delete_site_php(ctx: &Ctx) -> RfResult<Response> {
    network_admin_php(ctx)
}

/// `wp-admin/network/*.php` on a single site: `network/admin.php` runs admin.php and then
/// `wp_die( __( 'Multisite support is not enabled.' ) )`.
pub fn network_admin_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    Err(die(ctx, &__(ctx, "Multisite support is not enabled.")))
}

/// `wp-admin/user/*.php` on a single site: `user/admin.php` runs admin.php and then
/// redirects to `admin_url()`.
pub fn user_admin_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    Err(redirect_exit(ctx, &admin_url(ctx, "")))
}

/// `wp-admin/press-this.php` (`wp_load_press_this()`). The Press This plugin is PHP, so it
/// never counts as active in RustFolio; the screen offers to activate / install it.
pub fn press_this_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let plugin_slug = "press-this";
    let plugin_file = "press-this/press-this-plugin.php";
    let create_posts = rf_models::post_types::get_post_type_object(ctx, "post")
        .and_then(|p| p.cap.get("create_posts").cloned())
        .unwrap_or_else(|| "edit_posts".into());
    if !can(ctx, "edit_posts") || !can(ctx, &create_posts) {
        return Err(rf_auth::die::wp_die(
            ctx,
            __(ctx, "Sorry, you are not allowed to create posts as this user."),
            &__(ctx, "You need a higher level of permission."),
            403u16,
        ));
    }
    if !can(ctx, "activate_plugins") {
        return Err(rf_auth::die::wp_die(
            ctx,
            __(ctx, "Press This is not available. Please contact your site administrator."),
            &__(ctx, "Installation Required"),
            200u16,
        ));
    }
    let action = if ctx.cfg().plugins_dir().join(plugin_file).is_file() {
        let url = rf_auth::nonces::wp_nonce_url(
            ctx,
            &rf_core::util::add_query_arg(
                &[("action", Some("activate")), ("plugin", Some(plugin_file)), ("from", Some("press-this"))],
                &admin_url(ctx, "plugins.php"),
            ),
            &format!("activate-plugin_{plugin_file}"),
            "_wpnonce",
        );
        format!(
            "<a href=\"{0}\" aria-label=\"{1}\">{1}</a>",
            rf_formatting::escape::esc_url(ctx, &url),
            __(ctx, "Activate Press This")
        )
    } else {
        // is_main_site() on a single site.
        let url = rf_auth::nonces::wp_nonce_url(
            ctx,
            &rf_core::util::add_query_arg(
                &[("action", Some("install-plugin")), ("plugin", Some(plugin_slug)), ("from", Some("press-this"))],
                &self_admin_url(ctx, "update.php"),
            ),
            &format!("install-plugin_{plugin_slug}"),
            "_wpnonce",
        );
        format!(
            "<a href=\"{0}\" class=\"install-now\" data-slug=\"{1}\" data-name=\"{1}\" aria-label=\"{2}\">{2}</a>",
            rf_formatting::escape::esc_url(ctx, &url),
            rf_formatting::escape::esc_attr(ctx, plugin_slug),
            _x(ctx, "Install Now", "plugin")
        )
    };
    Err(rf_auth::die::wp_die(
        ctx,
        format!("{}<br />{action}", __(ctx, "The Press This plugin is required.")),
        &__(ctx, "Installation Required"),
        200u16,
    ))
}
