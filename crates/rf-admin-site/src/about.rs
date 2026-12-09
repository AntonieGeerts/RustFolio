//! `wp-admin/about.php` (About → What's New).

use crate::util::*;
use rf_core::{Ctx, Response, RfResult};

/// `wp-admin/about.php`.
pub fn about_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if rf_auth::branding::enabled(ctx) {
        return rf_admin::rustfolio_about::page(ctx, "about.php");
    }
    rf_admin::state::set_title(ctx, &_x(ctx, "About", "page title"));
    let display_version = wp_version().split('-').next().unwrap_or("").to_string();
    let major = "7.1";
    let release_notes_url = sprintf(&__(ctx, "https://wordpress.org/documentation/wordpress-version/version-%s/"), &[&sanitize_title(ctx, major)]);
    let field_guide_url = sprintf(&__(ctx, "https://make.wordpress.org/core/wordpress-%s-field-guide/"), &[&sanitize_title(ctx, major)]);
    let release_page_url = sprintf(&__(ctx, "https://wordpress.org/download/releases/%s/"), &[&sanitize_title(ctx, major)]);
    let version_text = sprintf(&__(ctx, "WordPress %s"), &[&display_version]);
    admin_header(ctx)?;
    e(ctx, "\t<div class=\"wrap about__container\">\n\n\t\t<div class=\"about__header\">\n\t\t\t<div class=\"about__header-title\">\n\t\t\t\t<h1>");
    e(ctx, &esc_html(ctx, &version_text));
    e(ctx, "</h1>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Secondary menu"));
    e(ctx, "\">\n\t\t\t<a href=\"about.php\" class=\"nav-tab nav-tab-active\" aria-current=\"page\">");
    e(ctx, &__(ctx, "What&#8217;s New"));
    e(ctx, "</a>\n\t\t\t<a href=\"credits.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Credits"));
    e(ctx, "</a>\n\t\t\t<a href=\"freedoms.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Freedoms"));
    e(ctx, "</a>\n\t\t\t<a href=\"privacy.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Privacy"));
    e(ctx, "</a>\n\t\t\t<a href=\"contribute.php\" class=\"nav-tab\">");
    e(ctx, &__(ctx, "Get Involved"));
    e(ctx, "</a>\n\t\t</nav>\n\n\t\t<div class=\"about__section changelog has-subtle-background-color\">\n\t\t\t<div class=\"column\">\n\t\t\t\t<h2>");
    e(ctx, &__(ctx, "Maintenance and Security Releases"));
    e(ctx, "</h2>\n");
    let notes = |ver: &str| {
        sprintf(
            &__(ctx, "For more information, see <a href=\"%s\">the release notes</a>."),
            &[&sprintf(&esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/wordpress-version/version-%s/")), &[&sanitize_title(ctx, ver)])],
        )
    };
    let some = __(ctx, "<strong>Version %s</strong> addressed some security issues.");
    let releases: Vec<(String, &str)> = vec![
        (sprintf(&some, &["7.1.5"]), "7.1.5"),
        (sprintf(&some, &["7.1.4"]), "7.1.4"),
        (
            sprintf(
                &_n(ctx, "<strong>Version %1$s</strong> addressed some security issues and fixed %2$s bug.", "<strong>Version %1$s</strong> addressed some security issues and fixed %2$s bugs.", 4),
                &["7.1.3", "4"],
            ),
            "7.1.3",
        ),
        (sprintf(&__(ctx, "<strong>Version %s</strong> addressed one security issue."), &["7.1.2"]), "7.1.2"),
        (
            sprintf(
                &_n(ctx, "<strong>Version %1$s</strong> addressed some security issues and fixed %2$s bug.", "<strong>Version %1$s</strong> addressed some security issues and fixed %2$s bugs.", 36),
                &["7.1.1", &number_format_i18n(ctx, 36)],
            ),
            "7.1.1",
        ),
    ];
    for (text, ver) in releases {
        e(ctx, "\t\t\t\t<p>\n\t\t\t\t\t");
        e(ctx, &text);
        e(ctx, "\t\t\t\t\t");
        e(ctx, &notes(ver));
        e(ctx, "\t\t\t\t</p>\n");
    }
    e(ctx, "\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"about__section\">\n\t\t\t<div class=\"column is-left-padding-zero is-right-padding-zero\">\n\t\t\t\t<h2>");
    e(ctx, &__(ctx, "Welcome to WordPress 7.1"));
    e(ctx, "</h2>\n\t\t\t\t<p class=\"is-subheading\">");
    e(ctx, &__(ctx, "WordPress 7.1 makes styling and collaborating easier. Style how all blocks look across screen sizes and how the Button block responds to hover, focus, and active states, all without writing custom CSS. A streamlined media editor brings cropping, rotation, and metadata editing together in one workflow. Notes now support rich text and @mentions, and the admin bar travels with you into every editor, so the tools you rely on stay with you wherever you&#8217;re working."));
    e(ctx, "</p>\n\t\t\t</div>\n\t\t</div>\n\n");
    // Feature rows: (image first?, image number, title, strong, text).
    let feats: [(bool, u8, &str, &str, &str); 4] = [
        (false, 1, "Apply responsive styles", "Style content your way, on every screen.", "WordPress 7.1 takes a major step toward built-in responsive design. Set how a block looks at different screen sizes directly in the editor, for both Global Styles and individual blocks, all without writing custom CSS."),
        (true, 2, "Admin bar, now in every editor", "Consistent navigation, from dashboard to editor.", "The admin bar now stays with you across all editors, so you always know where you are. The admin bar also gets a small visual refresh."),
        (false, 3, "A new way to crop", "One dedicated workflow for editing your images.", "A new media editor modal replaces the old inline cropping tool, bringing freeform and aspect-ratio cropping, flip, precise rotation, and metadata editing together in a single streamlined workflow. The familiar Crop button still gets you there, now opening a dedicated space to crop, rotate, and adjust images before publishing."),
        (true, 4, "Inline notes with mentions and rich text", "More ways to leave feedback.", "Notes now support rich text and @mentions. Add bold, italic, code, and links so feedback reads clearly. Type &#8220;@&#8221; to pull up a list of collaborators to tag the right person directly, with built-in email notifications. Leave a note on a specific text selection instead of an entire block. Start more than one conversation on the same block. Collapse long notes to keep the margin tidy."),
    ];
    for (img_first, n, title, strong, text) in feats {
        let lazy = if n == 1 { "" } else { "loading=\"lazy\" " };
        let img = format!("<div class=\"about__image\">\n\t\t\t\t\t<img {lazy}src=\"https://s.w.org/images/core/7.1/about-feature-0{n}.webp?ver=20260814\" alt=\"\" height=\"900\" width=\"900\" />\n\t\t\t\t</div>\n");
        let txt = format!(
            "<h3>{}</h3>\n\t\t\t\t<p>\n\t\t\t\t\t<strong>{}</strong><br />\n\t\t\t\t\t{}\t\t\t\t</p>\n",
            __(ctx, title),
            __(ctx, strong),
            __(ctx, text)
        );
        let (left, right) = if img_first { (img, txt) } else { (txt, img) };
        e(ctx, "\t\t<div class=\"about__section has-2-columns\">\n\t\t\t<div class=\"column is-vertically-aligned-center is-left-padding-zero\">\n\t\t\t\t");
        e(ctx, &left);
        e(ctx, "\t\t\t</div>\n\t\t\t<div class=\"column is-vertically-aligned-center is-right-padding-zero\">\n\t\t\t\t");
        e(ctx, &right);
        e(ctx, "\t\t\t</div>\n\t\t</div>\n\n");
    }
    e(ctx, "\t\t<hr class=\"is-invisible is-large\" />\n\n\t\t<div class=\"about__section has-2-columns\">\n\t\t\t<div class=\"column is-left-padding-zero\">\n\t\t\t\t<div class=\"about__image\">\n\t\t\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" d=\"M32.455 17.72a1.592 1.592 0 0 1 .599 2.195l-7.637 12.99a1.653 1.653 0 0 1-2.235.589 1.592 1.592 0 0 1-.599-2.195l7.637-12.99a1.653 1.653 0 0 1 2.235-.589ZM13.774 23.21a1.653 1.653 0 0 0-2.236.589 1.592 1.592 0 0 0 .6 2.195l.944.536c.783.444 1.783.18 2.235-.588a1.592 1.592 0 0 0-.599-2.196l-.944-.535ZM16.432 17.72a1.653 1.653 0 0 1 2.236.588l.545.928a1.592 1.592 0 0 1-.599 2.196 1.653 1.653 0 0 1-2.235-.588l-.546-.928a1.592 1.592 0 0 1 .6-2.196ZM25.637 16.5c0-.888-.733-1.607-1.637-1.607s-1.636.72-1.636 1.607v1.071c0 .888.732 1.608 1.636 1.608.904 0 1.637-.72 1.637-1.608V16.5Z\"/>\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" fill-rule=\"evenodd\" d=\"M4.91 27.75C4.91 17.395 13.455 9 24 9s19.091 8.395 19.091 18.75c0 3.909-1.22 7.542-3.305 10.548l-.488.702H8.702l-.488-.702A18.438 18.438 0 0 1 4.91 27.75ZM24 12.214c-8.736 0-15.818 6.956-15.818 15.536 0 2.943.832 5.692 2.277 8.036h27.082a15.25 15.25 0 0 0 2.277-8.036c0-8.58-7.082-15.536-15.818-15.536Z\" clip-rule=\"evenodd\"/>\n\t\t\t\t\t</svg>\n\t\t\t\t</div>\n\t\t\t\t<h3>");
    e(ctx, &__(ctx, "Improved media handling"));
    e(ctx, "</h3>\n\t\t\t\t<p>");
    e(ctx, &__(ctx, "Image compression, resizing, and thumbnail generation now happen in the browser, via a WebAssembly build of libvips, so large uploads won&#8217;t hit PHP memory limits or time out on shared hosts. This also frees up server CPU and memory, while producing smaller files for visitors. Media handling includes built-in support for AVIF, HEIC and HDR gain maps."));
    e(ctx, "</p>\n\t\t\t</div>\n\t\t\t<div class=\"column is-right-padding-zero\">\n\t\t\t\t<div class=\"about__image\">\n\t\t\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" d=\"M24 13.84c-.752 0-1.397-.287-1.936-.86a2.902 2.902 0 0 1-.809-2.06c0-.8.27-1.487.809-2.06S23.248 8 24 8c.753 0 1.398.287 1.937.86.54.573.809 1.26.809 2.06s-.27 1.487-.809 2.06-1.184.86-1.937.86ZM19.976 40V18.68a69.562 69.562 0 0 1-4.945-.56 45.877 45.877 0 0 1-4.57-.92l.565-2.4a46.79 46.79 0 0 0 6.356 1.14c2.106.227 4.312.34 6.618.34 2.307 0 4.513-.113 6.62-.34a46.786 46.786 0 0 0 6.355-1.14l.564 2.4c-1.454.373-2.977.68-4.57.92a69.55 69.55 0 0 1-4.945.56V40h-2.256V29.6h-3.535V40h-2.257Z\"/>\n\t\t\t\t\t</svg>\n\t\t\t\t</div>\n\t\t\t\t<h3>");
    e(ctx, &__(ctx, "Accessibility"));
    e(ctx, "</h3>\n\t\t\t\t<p>");
    e(ctx, &__(ctx, "WordPress 7.1 continues to polish accessibility across WordPress Core and Gutenberg, advancing the goals to meet accessibility standards. In this release, high impact changes include the new accessible tooltips API, improved predictability for screen readers, and improved labeling in many places in the admin. The editor adds extensive improvements to navigation and interaction."));
    e(ctx, "</p>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<hr class=\"is-invisible is-large\" style=\"margin-bottom:calc(2 * var(--gap));\" />\n\n\t\t<div class=\"about__section has-2-columns is-wider-left has-subtle-background-color is-feature\">\n\t\t\t<h3 class=\"is-section-header\">");
    e(ctx, &__(ctx, "And much more"));
    e(ctx, "</h3>\n\t\t\t<div class=\"column\">\n\t\t\t\t<p>\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "For a comprehensive overview of all the new features and enhancements in WordPress %s, please visit the feature-showcase website."), &[major]);
    e(ctx, "\t\t\t\t</p>\n\t\t\t</div>\n\t\t\t<div class=\"column aligncenter\">\n\t\t\t\t<div class=\"about__image\">\n\t\t\t\t\t<a href=\"");
    e(ctx, &esc_url(ctx, &release_page_url));
    e(ctx, "\" class=\"button button-primary button-hero\">");
    e(ctx, &__(ctx, "See everything new"));
    e(ctx, "</a>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<hr class=\"is-large\" style=\"margin-top:calc(2 * var(--gap));\" />\n\n\t\t<div class=\"about__section has-3-columns\">\n\t\t\t<div class=\"column about__image is-vertically-aligned-top is-left-padding-zero\">\n\t\t\t\t<img src=\"");
    e(ctx, &esc_url(ctx, &admin_url(ctx, "images/about-release-badge.svg?ver=7.1")));
    e(ctx, "\" alt=\"");
    e(ctx, &esc_attr(ctx, &version_text));
    e(ctx, "\" height=\"280\" width=\"280\" />\n\t\t\t</div>\n\t\t\t<div class=\"column is-vertically-aligned-center is-right-padding-zero\" style=\"grid-column-end:span 2\">\n\t\t\t\t<h3>\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "Learn more about WordPress %s"), &[major]);
    e(ctx, "\t\t\t\t</h3>\n\t\t\t\t<p>\n\t\t\t\t\t");
    printf(
        ctx,
        &__(ctx, "<a href=\"%1$s\">Learn WordPress</a> is a free resource for new and experienced WordPress users. Learn is stocked with how-to videos on using various features in WordPress, <a href=\"%2$s\">interactive workshops</a> for exploring topics in-depth, and lesson plans for diving deep into specific areas of WordPress."),
        &["https://learn.wordpress.org/", "https://learn.wordpress.org/online-workshops/"],
    );
    e(ctx, "\t\t\t\t</p>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"about__section has-2-columns\">\n\t\t\t<div class=\"column is-left-padding-zero\">\n\t\t\t\t<div class=\"about__image\">\n\t\t\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" d=\"M32 15.5H16v3h16v-3ZM16 22h16v3H16v-3ZM28 28.5H16v3h12v-3Z\"/>\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" fill-rule=\"evenodd\" d=\"M34 8H14a4 4 0 0 0-4 4v24a4 4 0 0 0 4 4h20a4 4 0 0 0 4-4V12a4 4 0 0 0-4-4Zm-20 3h20a1 1 0 0 1 1 1v24a1 1 0 0 1-1 1H14a1 1 0 0 1-1-1V12a1 1 0 0 1 1-1Z\" clip-rule=\"evenodd\"/>\n\t\t\t\t\t</svg>\n\t\t\t\t</div>\n\t\t\t\t<h4 style=\"margin-top: calc(var(--gap) / 2); margin-bottom: calc(var(--gap) / 2);\">\n\t\t\t\t\t<a href=\"");
    e(ctx, &esc_url(ctx, &release_notes_url));
    e(ctx, "\">\n\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "WordPress %s Release Notes"), &[major]);
    e(ctx, "\t\t\t\t\t</a>\n\t\t\t\t</h4>\n\t\t\t\t<p>\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "Read the WordPress %s Release Notes for information on installation, enhancements, fixed issues, release contributors, learning resources, and the list of file changes."), &[major]);
    e(ctx, "\t\t\t\t</p>\n\t\t\t</div>\n\t\t\t<div class=\"column is-right-padding-zero\">\n\t\t\t\t<div class=\"about__image\">\n\t\t\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t\t\t<path fill=\"#1e1e1e\" stroke=\"#fff\" stroke-width=\".5\" d=\"M26.5 24.25h13.75v11.5h-14v8h-3.5v-8H12.604L8.09 31.237a1.75 1.75 0 0 1 0-2.474l4.513-4.513H22.75v-4.5h-14V8.25h14v-4h3.5v4h10.146l4.513 4.513a1.75 1.75 0 0 1 0 2.474l-4.513 4.513H26.25v4.5h.25ZM12.25 16v.25h22.704l.073-.073 1.293-1.293a1.25 1.25 0 0 0 0-1.768l-1.293-1.293-.073-.073H12.25V16Zm1.723 16.177.073.073H36.75v-4.5H14.046l-.073.073-1.293 1.293a1.25 1.25 0 0 0 0 1.768l1.293 1.293Z\"/>\n\t\t\t\t\t</svg>\n\t\t\t\t</div>\n\t\t\t\t<h4 style=\"margin-top: calc(var(--gap) / 2); margin-bottom: calc(var(--gap) / 2);\">\n\t\t\t\t\t<a href=\"");
    e(ctx, &esc_url(ctx, &field_guide_url));
    e(ctx, "\">\n\t\t\t\t\t\t");
    printf(ctx, &__(ctx, "WordPress %s Field Guide"), &[major]);
    e(ctx, "\t\t\t\t\t</a>\n\t\t\t\t</h4>\n\t\t\t\t<p>\n\t\t\t\t\t");
    printf(ctx, &__(ctx, "Explore the WordPress %s Field Guide. Learn about the changes in this release with detailed developer notes to help you build with WordPress."), &[major]);
    e(ctx, "\t\t\t\t</p>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<hr class=\"is-large\" />\n\n\t\t<div class=\"return-to-dashboard\">\n\t\t\t");
    if get_isset(ctx, "updated") && can(ctx, "update_core") {
        printf(ctx, "<a href=\"%1$s\">%2$s</a> | ", &[&esc_url(ctx, &self_admin_url(ctx, "update-core.php")), &__(ctx, "Go to Dashboard &rarr; Updates")]);
    }
    printf(ctx, "<a href=\"%1$s\">%2$s</a>", &[&esc_url(ctx, &self_admin_url(ctx, "")), &__(ctx, "Go to Dashboard &rarr; Home")]);
    e(ctx, "\t\t</div>\n\t</div>\n\n");
    admin_footer(ctx);
    e(ctx, "\n");
    Ok(finish(ctx))
}
