//! Settings screens: `options-media.php`, `options-writing.php`, `options-reading.php`,
//! `options-discussion.php`, `options-permalink.php`, `options-privacy.php`,
//! `options-general.php`.

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::{do_settings_fields, do_settings_sections, settings_fields, submit_button};
use crate::util::*;
use crate::dropdowns::{wp_dropdown_categories, wp_dropdown_pages};
use crate::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{apply_filters, apply_filters_bool, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, json};

/// `form_option( $option )`: `echo esc_attr( get_option( $option ) )`.
pub fn form_option(ctx: &Ctx, option: &str) -> String {
    esc_attr(ctx, &opt(ctx, option))
}

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// Common screen preamble: `manage_options` check, title, parent file, help.
fn settings_screen(ctx: &Ctx, title: &str, help: &str, doc_link: &str) -> RfResult<()> {
    settings_screen_tabs(ctx, title, &[("overview", __(ctx, "Overview"), help.to_string())], doc_link)
}

/// [`settings_screen`] with several help tabs `(id, title, content)`.
pub(crate) fn settings_screen_tabs(ctx: &Ctx, title: &str, tabs: &[(&str, String, String)], doc_link: &str) -> RfResult<()> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "manage_options") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage options for this site.")));
    }
    crate::state::set_title(ctx, title);
    crate::state::set_parent_file(ctx, "options-general.php");
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        for (id, t, c) in tabs {
            s.add_help_tab(ctx, HelpTab::new(id, t, c));
        }
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, doc_link),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    Ok(())
}

fn size_row(ctx: &Ctx, title: &str, w: &str, h: &str, wl: &str, hl: &str, close_fieldset_td: bool) {
    e(ctx, &format!("<tr>\n<th scope=\"row\">{title}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{title}</span></legend>\n"));
    e(ctx, &format!(
        "<label for=\"{w}\">{}</label>\n<input name=\"{w}\" type=\"number\" step=\"1\" min=\"0\" id=\"{w}\" value=\"{}\" class=\"small-text\" />\n<br />\n",
        __(ctx, wl),
        form_option(ctx, w)
    ));
    e(ctx, &format!(
        "<label for=\"{h}\">{}</label>\n<input name=\"{h}\" type=\"number\" step=\"1\" min=\"0\" id=\"{h}\" value=\"{}\" class=\"small-text\" />\n",
        __(ctx, hl),
        form_option(ctx, h)
    ));
    if close_fieldset_td {
        e(ctx, "</fieldset></td>\n</tr>\n\n");
    } else {
        e(ctx, "</fieldset>\n");
    }
}

/// `wp-admin/options-media.php`.
pub fn options_media(ctx: &Ctx) -> RfResult<Response> {
    let mut help = format!(
        "<p>{}</p>",
        __(ctx, "You can set maximum sizes for images inserted into your written content; you can also insert an image as Full Size.")
    );
    let custom_upload = {
        let up = opt(ctx, "upload_path");
        !opt(ctx, "upload_url_path").is_empty() || (!up.is_empty() && up != "wp-content/uploads")
    };
    if custom_upload {
        help.push_str(&format!("<p>{}</p>", __(ctx, "Uploading Files allows you to choose the folder and path for storing your uploaded files.")));
    }
    help.push_str(&format!("<p>{}</p>", __(ctx, "You must click the Save Changes button at the bottom of the screen for new settings to take effect.")));
    settings_screen(
        ctx,
        &__(ctx, "Media Settings"),
        &help,
        "<a href=\"https://wordpress.org/documentation/article/settings-media-screen/\">Documentation on Media Settings</a>",
    )?;
    admin_header(ctx)?;
    let title = crate::state::read_state(ctx, |s| s.title.clone()).unwrap_or_default();
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<form action=\"options.php\" method=\"post\">\n", esc_html(ctx, &title)));
    settings_fields(ctx, "media");
    e(ctx, &format!(
        "\n<h2 id=\"wp-settings-section-image-sizes\" class=\"title\">{}</h2>\n<p>{}</p>\n\n<table class=\"form-table\" role=\"presentation\">\n",
        __(ctx, "Image sizes"),
        __(ctx, "The sizes listed below determine the maximum dimensions in pixels to use when adding an image to the Media Library.")
    ));
    size_row(ctx, &__(ctx, "Thumbnail size"), "thumbnail_size_w", "thumbnail_size_h", "Width", "Height", false);
    e(ctx, &format!(
        "<input name=\"thumbnail_crop\" type=\"checkbox\" id=\"thumbnail_crop\" value=\"1\"{} />\n<label for=\"thumbnail_crop\">{}</label>\n</td>\n</tr>\n\n",
        checked("1", &opt(ctx, "thumbnail_crop")),
        __(ctx, "Crop thumbnail to exact dimensions (normally thumbnails are proportional)")
    ));
    size_row(ctx, &__(ctx, "Medium size"), "medium_size_w", "medium_size_h", "Max Width", "Max Height", true);
    size_row(ctx, &__(ctx, "Large size"), "large_size_w", "large_size_h", "Max Width", "Max Height", true);
    do_settings_fields(ctx, "media", "default");
    e(ctx, "</table>\n\n");
    // `isset( $GLOBALS['wp_settings']['media']['embeds'] )`: nothing sets that global, so
    // the Embeds section never renders in WordPress either.
    let has_embeds = false;
    if has_embeds {
        e(ctx, &format!("<h2 id=\"wp-settings-section-embeds\" class=\"title\">{}</h2>\n<table class=\"form-table\" role=\"presentation\">\n\t", __(ctx, "Embeds")));
        do_settings_fields(ctx, "media", "embeds");
        e(ctx, "</table>\n");
    }
    e(ctx, "\n");
    e(ctx, &format!("<h2 id=\"wp-settings-section-uploading-files\" class=\"title\">{}</h2>\n<table class=\"form-table\" role=\"presentation\">\n\t", __(ctx, "Uploading Files")));
    if custom_upload {
        e(ctx, &format!(
            "<tr>\n<th scope=\"row\"><label for=\"upload_path\">{}</label></th>\n<td><input name=\"upload_path\" type=\"text\" id=\"upload_path\" value=\"{}\" class=\"regular-text code\" />\n<p class=\"description\">\n\t\t{}</p>\n</td>\n</tr>\n\n",
            __(ctx, "Store uploads in this folder"),
            esc_attr(ctx, &opt(ctx, "upload_path")),
            sprintf(&__(ctx, "Default is %s"), &["<code>wp-content/uploads</code>"])
        ));
        e(ctx, &format!(
            "<tr>\n<th scope=\"row\"><label for=\"upload_url_path\">{}</label></th>\n<td><input name=\"upload_url_path\" type=\"text\" id=\"upload_url_path\" value=\"{}\" class=\"regular-text code\" />\n<p class=\"description\">{}</p>\n</td>\n</tr>\n<tr>\n<td colspan=\"2\" class=\"td-full\">\n",
            __(ctx, "Full URL path to files"),
            esc_attr(ctx, &opt(ctx, "upload_url_path")),
            __(ctx, "Configuring this is optional. By default, it should be blank.")
        ));
    } else {
        e(ctx, "<tr>\n<td class=\"td-full\">\n");
    }
    e(ctx, &format!(
        "<label for=\"uploads_use_yearmonth_folders\">\n<input name=\"uploads_use_yearmonth_folders\" type=\"checkbox\" id=\"uploads_use_yearmonth_folders\" value=\"1\"{} />\n\t{}</label>\n</td>\n</tr>\n\n\t",
        checked("1", &opt(ctx, "uploads_use_yearmonth_folders")),
        __(ctx, "Organize my uploads into month- and year-based folders")
    ));
    do_settings_fields(ctx, "media", "uploads");
    e(ctx, "</table>\n");
    e(ctx, "\n");
    do_settings_sections(ctx, "media");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "\n</form>\n\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

pub(crate) fn title_h1(ctx: &Ctx) -> String {
    esc_html(ctx, &crate::state::read_state(ctx, |s| s.title.clone()).unwrap_or_default())
}

fn p_tag(ctx: &Ctx, text: &str) -> String {
    format!("<p>{}</p>", __(ctx, text))
}

/// `wp-admin/options-writing.php`.
pub fn options_writing(ctx: &Ctx) -> RfResult<Response> {
    let mut tabs = vec![(
        "overview",
        __(ctx, "Overview"),
        p_tag(ctx, "You can submit content in several different ways; this screen holds the settings for all of them. The top section controls the editor within the dashboard, while the rest control external publishing methods. For more information on any of these methods, use the documentation links.")
            + &p_tag(ctx, "You must click the Save Changes button at the bottom of the screen for new settings to take effect."),
    )];
    let post_by_email = apply_filters_bool(ctx, "enable_post_by_email_configuration", true, &[]);
    if post_by_email {
        tabs.push(("options-postemail", __(ctx, "Post Via Email"), p_tag(ctx, "Post via email settings allow you to send your WordPress installation an email with the content of your post. You must set up a secret email account with POP3 access to use this, and any mail received at this address will be posted, so it&#8217;s a good idea to keep this address very secret.")));
    }
    let update_services = apply_filters_bool(ctx, "enable_update_services_configuration", true, &[]);
    if update_services {
        tabs.push(("options-services", __(ctx, "Update Services"), p_tag(ctx, "If desired, WordPress will automatically alert various services of your new posts.")));
    }
    settings_screen_tabs(
        ctx,
        &__(ctx, "Writing Settings"),
        &tabs,
        "<a href=\"https://wordpress.org/documentation/article/settings-writing-screen/\">Documentation on Writing Settings</a>",
    )?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "user-profile");
    admin_header(ctx)?;
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<form method=\"post\" action=\"options.php\">\n", title_h1(ctx)));
    settings_fields(ctx, "writing");
    e(ctx, "\n<table class=\"form-table\" role=\"presentation\">\n");
    let initial = value_intval(&rf_core::options::get_site_option(ctx, "initial_db_version", Value::Bool(false)));
    if initial < 32453 {
        let ft = __(ctx, "Formatting");
        e(ctx, &format!(
            "\t<tr>\n<th scope=\"row\">{ft}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{ft}</span></legend>\n<label for=\"use_smilies\">\n<input name=\"use_smilies\" type=\"checkbox\" id=\"use_smilies\" value=\"1\" {} />\n\t{}</label><br />\n<label for=\"use_balanceTags\"><input name=\"use_balanceTags\" type=\"checkbox\" id=\"use_balanceTags\" value=\"1\" {} /> {}</label>\n</fieldset></td>\n</tr>\n",
            checked("1", &opt(ctx, "use_smilies")),
            __(ctx, "Convert emoticons like <code>:-)</code> and <code>:-P</code> to graphics on display"),
            checked("1", &opt(ctx, "use_balanceTags")),
            __(ctx, "WordPress should correct invalidly nested XHTML automatically"),
        ));
    }
    e(ctx, &format!("<tr>\n<th scope=\"row\"><label for=\"default_category\">{}</label></th>\n<td>\n", __(ctx, "Default Post Category")));
    wp_dropdown_categories(ctx, &json!({"hide_empty": 0, "name": "default_category", "orderby": "name", "selected": opt_value(ctx, "default_category"), "hierarchical": true}));
    e(ctx, "</td>\n</tr>\n");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\"><label for=\"default_post_format\">{}</label></th>\n<td>\n\t<select name=\"default_post_format\" id=\"default_post_format\">\n\t\t<option value=\"0\">{}</option>\n",
        __(ctx, "Default Post Format"),
        post_format_string(ctx, "standard")
    ));
    let current_format = opt(ctx, "default_post_format");
    for (slug, _) in rf_models::posts::formats::get_post_format_strings() {
        if slug == "standard" {
            continue;
        }
        e(ctx, &format!(
            "\t\t<option{} value=\"{}\">{}</option>\n",
            selected(&current_format, slug),
            esc_attr(ctx, slug),
            esc_html(ctx, &post_format_string(ctx, slug))
        ));
    }
    e(ctx, "\t</select>\n</td>\n</tr>\n");
    if truthy(&opt_value(ctx, "link_manager_enabled")) {
        e(ctx, &format!("<tr>\n<th scope=\"row\"><label for=\"default_link_category\">{}</label></th>\n<td>\n\t", __(ctx, "Default Link Category")));
        wp_dropdown_categories(ctx, &json!({"hide_empty": 0, "name": "default_link_category", "orderby": "name", "selected": opt_value(ctx, "default_link_category"), "hierarchical": true, "taxonomy": "link_category"}));
        e(ctx, "</td>\n</tr>\n");
    }
    e(ctx, "\n");
    do_settings_fields(ctx, "writing", "default");
    do_settings_fields(ctx, "writing", "remote_publishing");
    e(ctx, "</table>\n\n");
    if post_by_email {
        let kbd = || format!("<kbd>{}</kbd>", rf_auth::password::wp_generate_password(ctx, 8, false, false));
        let (a, b, c) = (kbd(), kbd(), kbd());
        e(ctx, &format!(
            "<h2 id=\"wp-settings-section-post-via-email\" class=\"title\">{}</h2>\n<p>\n\t{}</p>\n\n<table class=\"form-table\" role=\"presentation\">\n<tr>\n<th scope=\"row\"><label for=\"mailserver_url\">{}</label></th>\n<td><input name=\"mailserver_url\" type=\"text\" id=\"mailserver_url\" value=\"{}\" class=\"regular-text code\" />\n<label for=\"mailserver_port\">{}</label>\n<input name=\"mailserver_port\" type=\"text\" id=\"mailserver_port\" value=\"{}\" class=\"small-text\" />\n</td>\n</tr>\n<tr>\n<th scope=\"row\"><label for=\"mailserver_login\">{}</label></th>\n<td><input name=\"mailserver_login\" type=\"text\" id=\"mailserver_login\" value=\"{}\" class=\"regular-text ltr\" /></td>\n</tr>\n<tr class=\"mailserver-pass-wrap\">\n\t<th scope=\"row\">\n\t\t<label for=\"mailserver_pass\">\n\t\t\t{}\t\t</label>\n\t</th>\n\t<td>\n\t\t<input type=\"hidden\" value=\" \" /><!-- #24364 workaround -->\n\t\t<span class=\"wp-pwd\">\n\t\t\t<input type=\"text\" name=\"mailserver_pass\" id=\"mailserver_pass\" class=\"regular-text ltr\" autocomplete=\"off\" data-reveal=\"1\" data-pw=\"{}\" />\n\t\t\t<button type=\"button\" class=\"button wp-hide-pw hide-if-no-js\" data-toggle=\"0\" data-start-masked=\"1\" aria-label=\"{}\">\n\t\t\t\t<span class=\"dashicons dashicons-visibility\" aria-hidden=\"true\"></span>\n\t\t\t</button>\n\t\t</span>\n\t</td>\n</tr>\n<tr>\n<th scope=\"row\"><label for=\"default_email_category\">{}</label></th>\n<td>\n\t",
            __(ctx, "Post via email"),
            sprintf(&__(ctx, "To post to WordPress by email, you must set up a secret email account with POP3 access. Any mail received at this address will be posted, so it&#8217;s a good idea to keep this address very secret. Here are three random strings you could use: %1$s, %2$s, %3$s."), &[&a, &b, &c]),
            __(ctx, "Mail Server"),
            form_option(ctx, "mailserver_url"),
            __(ctx, "Port"),
            form_option(ctx, "mailserver_port"),
            __(ctx, "Login Name"),
            form_option(ctx, "mailserver_login"),
            __(ctx, "Password"),
            esc_attr(ctx, &opt(ctx, "mailserver_pass")),
            esc_attr__(ctx, "Hide password"),
            __(ctx, "Default Mail Category"),
        ));
        wp_dropdown_categories(ctx, &json!({"hide_empty": 0, "name": "default_email_category", "orderby": "name", "selected": opt_value(ctx, "default_email_category"), "hierarchical": true}));
        e(ctx, "</td>\n</tr>\n\t");
        do_settings_fields(ctx, "writing", "post_via_email");
        e(ctx, "</table>\n");
    }
    e(ctx, "\n");
    if update_services {
        e(ctx, &format!("<h2 id=\"wp-settings-section-update-services\" class=\"title\">{}</h2>\n\n\t", __(ctx, "Update Services")));
        let doc = __(ctx, "https://developer.wordpress.org/advanced-administration/wordpress/update-services/");
        if opt(ctx, "blog_public") == "1" {
            e(ctx, &format!(
                "\n\t<p><label for=\"ping_sites\">\n\t\t{}\t</label></p>\n\n\t<textarea name=\"ping_sites\" id=\"ping_sites\" class=\"large-text code\" rows=\"3\">{}</textarea>\n\n\t",
                sprintf(&__(ctx, "When you publish a new post, WordPress automatically notifies the following site update services. For more about this, see the <a href=\"%s\">Update Services</a> documentation article. Separate multiple service URLs with line breaks."), &[&doc]),
                esc_textarea(ctx, &opt(ctx, "ping_sites"))
            ));
        } else {
            e(ctx, &format!(
                "\n\t<p>\n\t\t{}\t</p>\n\n\t",
                sprintf(&__(ctx, "WordPress is not notifying any <a href=\"%1$s\">Update Services</a> because of your site&#8217;s <a href=\"%2$s\">visibility settings</a>."), &[&doc, "options-reading.php"])
            ));
        }
    }
    e(ctx, "\n");
    do_settings_sections(ctx, "writing");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "</form>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `get_post_format_string( $slug )` (translated).
fn post_format_string(ctx: &Ctx, slug: &str) -> String {
    let s = rf_models::posts::formats::get_post_format_string(slug);
    _x(ctx, s, "Post format")
}

/// `is_utf8_charset()` for `blog_charset`.
fn is_utf8_charset(ctx: &Ctx) -> bool {
    let c = opt(ctx, "blog_charset").to_ascii_lowercase();
    c == "utf-8" || c == "utf8"
}

/// `options_reading_blog_charset()`.
pub fn options_reading_blog_charset(ctx: &Ctx) {
    e(ctx, &format!("<input name=\"blog_charset\" type=\"text\" id=\"blog_charset\" value=\"{}\" class=\"regular-text\" />", esc_attr(ctx, &opt(ctx, "blog_charset"))));
    e(ctx, &format!("<p class=\"description\">{}</p>", __(ctx, "The <a href=\"https://wordpress.org/documentation/article/wordpress-glossary/#character-set\">character encoding</a> of your site (UTF-8 is recommended)")));
}

/// `wp-admin/options-reading.php`.
pub fn options_reading(ctx: &Ctx) -> RfResult<Response> {
    let feeds = __(ctx, "https://developer.wordpress.org/advanced-administration/wordpress/feeds/");
    let overview = p_tag(ctx, "This screen contains the settings that affect the display of your content.")
        + &format!("<p>{}</p>", sprintf(&__(ctx, "You can choose what&#8217;s displayed on the homepage of your site. It can be posts in reverse chronological order (classic blog), or a fixed/static page. To set a static homepage, you first need to create two <a href=\"%s\">Pages</a>. One will become the homepage, and the other will be where your posts are displayed."), &["post-new.php?post_type=page"]))
        + &format!("<p>{}</p>", sprintf(&__(ctx, "You can also control the display of your content in RSS feeds, including the maximum number of posts to display and whether to show full text or an excerpt. <a href=\"%s\">Learn more about feeds</a>."), &[&feeds]))
        + &p_tag(ctx, "You must click the Save Changes button at the bottom of the screen for new settings to take effect.");
    let has_selector = has_filter(ctx, "blog_privacy_selector");
    let vis_title = if has_selector { __(ctx, "Site visibility") } else { __(ctx, "Search engine visibility") };
    let vis = p_tag(ctx, "You can choose whether or not your site will be crawled by robots, ping services, and spiders. If you want those services to ignore your site, click the checkbox next to &#8220;Discourage search engines from indexing this site&#8221; and click the Save Changes button at the bottom of the screen.")
        + &p_tag(ctx, "Note that even when set to discourage search engines, your site is still visible on the web and not all search engines adhere to this directive.")
        + &p_tag(ctx, "When this setting is in effect, a reminder is shown in the At a Glance box of the Dashboard that says, &#8220;Search engines discouraged&#8221;, to remind you that you have directed search engines to not crawl your site.");
    settings_screen_tabs(
        ctx,
        &__(ctx, "Reading Settings"),
        &[("overview", __(ctx, "Overview"), overview), ("site-visibility", vis_title.clone(), vis)],
        "<a href=\"https://wordpress.org/documentation/article/settings-reading-screen/\">Documentation on Reading Settings</a>",
    )?;
    rf_core::hooks::add_action(ctx, "admin_head", "options_reading_add_js", 10, |ctx, _| {
        ctx.echo(crate::options_js::OPTIONS_READING_JS);
    });
    admin_header(ctx)?;
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<form method=\"post\" action=\"options.php\">\n", title_h1(ctx)));
    settings_fields(ctx, "reading");
    if !is_utf8_charset(ctx) {
        crate::template::add_settings_field(
            ctx,
            "blog_charset",
            &__(ctx, "Encoding for pages and feeds"),
            Some(std::sync::Arc::new(|ctx, _| options_reading_blog_charset(ctx))),
            "reading",
            "default",
            json!({"label_for": "blog_charset"}),
        );
    }
    e(ctx, "\n");
    let has_pages = rf_models::posts::query::get_pages(ctx, &json!({})).ok().flatten().is_some_and(|p| !p.is_empty());
    if !has_pages {
        e(ctx, "<input name=\"show_on_front\" type=\"hidden\" value=\"posts\" />\n<table class=\"form-table\" role=\"presentation\">\n\t");
        if opt(ctx, "show_on_front") != "posts" {
            rf_core::options::update_option(ctx, "show_on_front", json!("posts"), None)?;
        }
    } else {
        if opt(ctx, "show_on_front") == "page" && !truthy(&opt_value(ctx, "page_on_front")) && !truthy(&opt_value(ctx, "page_for_posts")) {
            rf_core::options::update_option(ctx, "show_on_front", json!("posts"), None)?;
        }
        let t = __(ctx, "Your homepage displays");
        let sof = opt(ctx, "show_on_front");
        e(ctx, &format!(
            "<table class=\"form-table\" role=\"presentation\">\n<tr>\n<th scope=\"row\">{t}</th>\n<td id=\"front-static-pages\"><fieldset>\n\t<legend class=\"screen-reader-text\"><span>{t}</span></legend>\n\t<p><label>\n\t\t<input name=\"show_on_front\" type=\"radio\" value=\"posts\" {} />\n\t\t{}\t</label>\n\t</p>\n\t<p><label>\n\t\t<input name=\"show_on_front\" type=\"radio\" value=\"page\" {} />\n\t\t{}\t</label>\n\t</p>\n<ul>\n\t<li><label for=\"page_on_front\">\n\t",
            checked("posts", &sof),
            __(ctx, "Your latest posts"),
            checked("page", &sof),
            sprintf(&__(ctx, "A <a href=\"%s\">static page</a> (select below)"), &["edit.php?post_type=page"]),
        ));
        let dd = |name: &str| {
            wp_dropdown_pages(ctx, &json!({"name": name, "echo": 0, "show_option_none": __(ctx, "&mdash; Select &mdash;"), "option_none_value": "0", "selected": opt_value(ctx, name)}))
        };
        e(ctx, &sprintf(&__(ctx, "Homepage: %s"), &[&dd("page_on_front")]));
        e(ctx, "</label></li>\n\t<li><label for=\"page_for_posts\">\n\t");
        e(ctx, &sprintf(&__(ctx, "Posts page: %s"), &[&dd("page_for_posts")]));
        e(ctx, "</label></li>\n</ul>\n\t");
        let pfp = opt_value(ctx, "page_for_posts");
        let pof = opt_value(ctx, "page_on_front");
        if opt(ctx, "show_on_front") == "page" && pfp == pof {
            wp_admin_notice(ctx, &__(ctx, "<strong>Warning:</strong> these pages should not be the same!"), &NoticeArgs {
                kind: "warning".into(),
                id: "front-page-warning".into(),
                additional_classes: vec!["inline".into()],
                ..Default::default()
            });
        }
        let pp = opt_value(ctx, "wp_page_for_privacy_policy");
        if truthy(&pp) && (pfp == pp || pof == pp) {
            wp_admin_notice(ctx, &__(ctx, "<strong>Warning:</strong> these pages should not be the same as your Privacy Policy page!"), &NoticeArgs {
                kind: "warning".into(),
                id: "privacy-policy-page-warning".into(),
                additional_classes: vec!["inline".into()],
                ..Default::default()
            });
        }
        e(ctx, "</fieldset></td>\n</tr>\n");
    }
    let rss_t = __(ctx, "For each post in a feed, include");
    let rue = opt(ctx, "rss_use_excerpt");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\"><label for=\"posts_per_page\">{}</label></th>\n<td>\n<input name=\"posts_per_page\" type=\"number\" step=\"1\" min=\"1\" id=\"posts_per_page\" value=\"{}\" class=\"small-text\" />\n</td>\n</tr>\n<tr>\n<th scope=\"row\"><label for=\"posts_per_rss\">{}</label></th>\n<td><input name=\"posts_per_rss\" type=\"number\" step=\"1\" min=\"1\" id=\"posts_per_rss\" value=\"{}\" class=\"small-text\" /></td>\n</tr>\n\n<tr>\n<th scope=\"row\">{rss_t} </th>\n<td><fieldset>\n\t<legend class=\"screen-reader-text\"><span>{rss_t}</span></legend>\n\t<p>\n\t\t<label><input name=\"rss_use_excerpt\" type=\"radio\" value=\"0\" {}\t/> {}</label><br />\n\t\t<label><input name=\"rss_use_excerpt\" type=\"radio\" value=\"1\" {} /> {}</label>\n\t</p>\n\t<p class=\"description\">\n\t\t{}\t</p>\n</fieldset></td>\n</tr>\n\n",
        __(ctx, "Number of recent posts shown on archive pages"),
        form_option(ctx, "posts_per_page"),
        __(ctx, "Number of recent items shown in syndication feeds"),
        form_option(ctx, "posts_per_rss"),
        checked("0", &rue),
        __(ctx, "Full text"),
        checked("1", &rue),
        __(ctx, "Excerpt"),
        sprintf(&__(ctx, "Your theme determines how content is displayed in browsers. <a href=\"%s\">Learn more about feeds</a>."), &[&feeds]),
    ));
    let bp = opt(ctx, "blog_public");
    e(ctx, &format!(
        "<tr class=\"option-site-visibility\">\n<th scope=\"row\">{vis_title} </th>\n<td><fieldset>\n\t<legend class=\"screen-reader-text\"><span>{vis_title}</span></legend>\n"
    ));
    if has_selector {
        e(ctx, &format!(
            "\t<input id=\"blog-public\" type=\"radio\" name=\"blog_public\" value=\"1\" {} />\n\t<label for=\"blog-public\">{}</label><br />\n\t<input id=\"blog-norobots\" type=\"radio\" name=\"blog_public\" value=\"0\" {} />\n\t<label for=\"blog-norobots\">{}</label>\n\t<p class=\"description\">{}</p>\n\t",
            checked("1", &bp),
            __(ctx, "Allow search engines to index this site"),
            checked("0", &bp),
            __(ctx, "Discourage search engines from indexing this site"),
            __(ctx, "Note: Neither of these options blocks access to your site &mdash; it is up to search engines to honor your request."),
        ));
        crate::header::print_action(ctx, "blog_privacy_selector", &[]);
    } else {
        e(ctx, &format!(
            "\t<label for=\"blog_public\"><input name=\"blog_public\" type=\"checkbox\" id=\"blog_public\" value=\"0\" {} />\n\t{}</label>\n\t<p class=\"description\">{}</p>\n",
            checked("0", &bp),
            __(ctx, "Discourage search engines from indexing this site"),
            __(ctx, "It is up to search engines to honor this request."),
        ));
    }
    e(ctx, "</fieldset></td>\n</tr>\n\n");
    do_settings_fields(ctx, "reading", "default");
    e(ctx, "</table>\n\n");
    do_settings_sections(ctx, "reading");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "</form>\n</div>\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/options-discussion.php`.
pub fn options_discussion(ctx: &Ctx) -> RfResult<Response> {
    settings_screen(
        ctx,
        &__(ctx, "Discussion Settings"),
        &(p_tag(ctx, "This screen provides many options for controlling the management and display of comments and links to your posts/pages. So many, in fact, they will not all fit here! :) Use the documentation links to get information on what each discussion setting does.")
            + &p_tag(ctx, "You must click the Save Changes button at the bottom of the screen for new settings to take effect.")),
        "<a href=\"https://wordpress.org/documentation/article/settings-discussion-screen/\">Documentation on Discussion Settings</a>",
    )?;
    rf_core::hooks::add_action(ctx, "admin_print_footer_scripts", "options_discussion_add_js", 10, |ctx, _| {
        ctx.echo(crate::options_js::OPTIONS_DISCUSSION_JS);
    });
    admin_header(ctx)?;
    let o = |n: &str| opt(ctx, n);
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<form method=\"post\" action=\"options.php\">\n", title_h1(ctx)));
    settings_fields(ctx, "discussion");
    let t1 = __(ctx, "Default post settings");
    e(ctx, &format!(
        "\n<table class=\"form-table indent-children\" role=\"presentation\">\n<tr>\n<th scope=\"row\">{t1}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t1}</span></legend>\n<label for=\"default_pingback_flag\">\n<input name=\"default_pingback_flag\" type=\"checkbox\" id=\"default_pingback_flag\" value=\"1\" {} />\n{}</label>\n<br />\n<label for=\"default_ping_status\">\n<input name=\"default_ping_status\" type=\"checkbox\" id=\"default_ping_status\" value=\"open\" {} />\n{}</label>\n<br />\n<label for=\"default_comment_status\">\n<input name=\"default_comment_status\" type=\"checkbox\" id=\"default_comment_status\" value=\"open\" {} />\n{}</label>\n<br />\n<p class=\"description\">{}</p>\n</fieldset></td>\n</tr>\n",
        checked("1", &o("default_pingback_flag")),
        __(ctx, "Attempt to notify any blogs linked to from the post"),
        checked("open", &o("default_ping_status")),
        __(ctx, "Allow link notifications from other blogs (pingbacks and trackbacks) on new posts"),
        checked("open", &o("default_comment_status")),
        __(ctx, "Allow people to submit comments on new posts"),
        __(ctx, "Individual posts may override these settings. Changes here will only be applied to new posts."),
    ));
    let t2 = __(ctx, "Other comment settings");
    let maxdeep = value_intval(&apply_filters(ctx, "thread_comments_depth_max", json!(10), &[]));
    let mut depth_select = String::from("<select name=\"thread_comments_depth\" id=\"thread_comments_depth\">");
    let cur_depth = value_intval(&opt_value(ctx, "thread_comments_depth"));
    for i in 2..=maxdeep {
        depth_select.push_str(&format!("<option value='{i}'"));
        if cur_depth == i {
            depth_select.push_str(" selected='selected'");
        }
        depth_select.push_str(&format!(">{i}</option>"));
    }
    depth_select.push_str("</select>");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t2}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t2}</span></legend>\n<label for=\"require_name_email\"><input type=\"checkbox\" name=\"require_name_email\" id=\"require_name_email\" value=\"1\" {} /> {}</label>\n<br />\n<label for=\"comment_registration\">\n<input name=\"comment_registration\" type=\"checkbox\" id=\"comment_registration\" value=\"1\" {} />\n{}</label>\n<br />\n<input name=\"close_comments_for_old_posts\" type=\"checkbox\" id=\"close_comments_for_old_posts\" value=\"1\" {} /> <label for=\"close_comments_for_old_posts\">{}</label>\n<ul>\n\t<li>\n\t\t<label for=\"close_comments_days_old\">{}</label>\n\t\t<input name=\"close_comments_days_old\" type=\"number\" step=\"1\" min=\"0\" id=\"close_comments_days_old\" value=\"{}\" class=\"small-text\" />\n\t</li>\n</ul>\n\n<input name=\"show_comments_cookies_opt_in\" type=\"checkbox\" id=\"show_comments_cookies_opt_in\" value=\"1\" {} />\n<label for=\"show_comments_cookies_opt_in\">{}</label>\n<br />\n<input name=\"thread_comments\" type=\"checkbox\" id=\"thread_comments\" value=\"1\" {} />\n<label for=\"thread_comments\">{}</label>\n\n<ul>\n\t<li>\n\t\t<label for=\"thread_comments_depth\">{}</label>\n\t\t{depth_select}\t</li>\n</ul>\n</fieldset></td>\n</tr>\n\n",
        checked("1", &o("require_name_email")),
        __(ctx, "Comment author must fill out name and email"),
        checked("1", &o("comment_registration")),
        __(ctx, "Users must be registered and logged in to comment"),
        checked("1", &o("close_comments_for_old_posts")),
        __(ctx, "Automatically close comments on old posts"),
        __(ctx, "Close comments when post is how many days old"),
        esc_attr(ctx, &o("close_comments_days_old")),
        checked("1", &o("show_comments_cookies_opt_in")),
        __(ctx, "Show comments cookies opt-in checkbox, allowing comment author cookies to be set"),
        checked("1", &o("thread_comments")),
        __(ctx, "Enable threaded (nested) comments"),
        __(ctx, "Number of levels for threaded (nested) comments"),
    ));
    let t3 = __(ctx, "Comment Pagination");
    let dcp = o("default_comments_page");
    let co = o("comment_order");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t3}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t3}</span></legend>\n<input name=\"page_comments\" type=\"checkbox\" id=\"page_comments\" value=\"1\" {} />\n<label for=\"page_comments\">{}</label>\n<ul>\n\t<li>\n\t\t<label for=\"comments_per_page\">{}</label>\n\t\t<input name=\"comments_per_page\" type=\"number\" step=\"1\" min=\"0\" id=\"comments_per_page\" value=\"{}\" class=\"small-text\" />\n\t</li>\n\t<li>\n\t\t<label for=\"default_comments_page\">{}</label>\n\t\t<select name=\"default_comments_page\" id=\"default_comments_page\">\n\t\t\t<option value=\"newest\" {}>{}</option>\n\t\t\t<option value=\"oldest\" {}>{}</option>\n\t\t</select>\n\t</li>\n\t<li>\n\t\t<label for=\"comment_order\">{}</label>\n\t\t<select name=\"comment_order\" id=\"comment_order\">\n\t\t\t<option value=\"asc\" {}>{}</option>\n\t\t\t<option value=\"desc\" {}>{}</option>\n\t\t</select>\n\t</li>\n</ul>\n</fieldset></td>\n</tr>\n",
        checked("1", &o("page_comments")),
        __(ctx, "Break comments into pages"),
        __(ctx, "Top level comments per page"),
        esc_attr(ctx, &o("comments_per_page")),
        __(ctx, "Comments page to display by default"),
        selected("newest", &dcp),
        __(ctx, "last page"),
        selected("oldest", &dcp),
        __(ctx, "first page"),
        __(ctx, "Comments to display at the top of each page"),
        selected("asc", &co),
        __(ctx, "older"),
        selected("desc", &co),
        __(ctx, "newer"),
    ));
    let t4 = __(ctx, "Email me whenever");
    let notes = {
        let v = rf_core::options::get_option_or(ctx, "wp_notes_notify", json!(1));
        to_php_string(&v)
    };
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t4}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t4}</span></legend>\n<label for=\"comments_notify\">\n<input name=\"comments_notify\" type=\"checkbox\" id=\"comments_notify\" value=\"1\" {} />\n{} </label>\n<br />\n<label for=\"moderation_notify\">\n<input name=\"moderation_notify\" type=\"checkbox\" id=\"moderation_notify\" value=\"1\" {} />\n{} </label>\n<br />\n<label for=\"wp_notes_notify\">\n<input name=\"wp_notes_notify\" type=\"checkbox\" id=\"wp_notes_notify\" value=\"1\" {} />\n{} </label>\n\n</fieldset></td>\n</tr>\n",
        checked("1", &o("comments_notify")),
        __(ctx, "Anyone posts a comment"),
        checked("1", &o("moderation_notify")),
        __(ctx, "A comment is held for moderation"),
        checked("1", &notes),
        __(ctx, "Anyone posts a note"),
    ));
    let t5 = __(ctx, "Before a comment appears");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t5}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t5}</span></legend>\n<label for=\"comment_moderation\">\n<input name=\"comment_moderation\" type=\"checkbox\" id=\"comment_moderation\" value=\"1\" {} />\n{} </label>\n<br />\n<label for=\"comment_previously_approved\"><input type=\"checkbox\" name=\"comment_previously_approved\" id=\"comment_previously_approved\" value=\"1\" {} /> {}</label>\n</fieldset></td>\n</tr>\n",
        checked("1", &o("comment_moderation")),
        __(ctx, "Comment must be manually approved"),
        checked("1", &o("comment_previously_approved")),
        __(ctx, "Comment author must have a previously approved comment"),
    ));
    let t6 = __(ctx, "Comment Moderation");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t6}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t6}</span></legend>\n<p><label for=\"comment_max_links\">{}</label>\n<input name=\"comment_max_links\" type=\"number\" step=\"1\" min=\"0\" id=\"comment_max_links\" value=\"{}\" class=\"small-text\" aria-describedby=\"comment_links_moderation_desc\" />\n<span id=\"comment_links_moderation_desc\">{}</span>\n</p>\n\n<p><label for=\"moderation_keys\">{}</label></p>\n<p>\n<textarea name=\"moderation_keys\" rows=\"10\" cols=\"50\" id=\"moderation_keys\" class=\"large-text code\">{}</textarea>\n</p>\n</fieldset></td>\n</tr>\n",
        __(ctx, "Number of links to allow in a comment before holding for moderation:"),
        esc_attr(ctx, &o("comment_max_links")),
        __(ctx, "(A common characteristic of comment spam is a large number of hyperlinks.)"),
        __(ctx, "When a comment contains any of these words in its content, author name, URL, email, IP address, or browser&#8217;s user agent string, it will be held in the <a href=\"edit-comments.php?comment_status=moderated\">moderation queue</a>. One word or IP address per line. It will match inside words, so &#8220;press&#8221; will match &#8220;WordPress&#8221;."),
        esc_textarea(ctx, &o("moderation_keys")),
    ));
    let t7 = __(ctx, "Disallowed Comment Keys");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{t7}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t7}</span></legend>\n<p><label for=\"disallowed_keys\">{}</label></p>\n<p>\n<textarea name=\"disallowed_keys\" rows=\"10\" cols=\"50\" id=\"disallowed_keys\" class=\"large-text code\">{}</textarea>\n</p>\n</fieldset></td>\n</tr>\n",
        __(ctx, "When a comment contains any of these words in its content, author name, URL, email, IP address, or browser&#8217;s user agent string, it will be put in the Trash. One word or IP address per line. It will match inside words, so &#8220;press&#8221; will match &#8220;WordPress&#8221;."),
        esc_textarea(ctx, &o("disallowed_keys")),
    ));
    do_settings_fields(ctx, "discussion", "default");
    let show_avatars = opt(ctx, "show_avatars");
    let sa_class = if truthy(&opt_value(ctx, "show_avatars")) { "" } else { " hide-if-js" };
    e(ctx, &format!(
        "</table>\n\n<h2 id=\"wp-settings-section-avatars\" class=\"title\">{}</h2>\n\n<p>{}</p>\n\n\n<table class=\"form-table\" role=\"presentation\">\n<tr>\n<th scope=\"row\">{}</th>\n<td>\n\t<label for=\"show_avatars\">\n\t\t<input type=\"checkbox\" id=\"show_avatars\" name=\"show_avatars\" value=\"1\" {} />\n\t\t{}\t</label>\n</td>\n</tr>\n",
        __(ctx, "Avatars"),
        __(ctx, "An avatar is an image that can be associated with a user across multiple websites. In this area, you can choose to display avatars of users who interact with the site."),
        __(ctx, "Avatar Display"),
        checked(&show_avatars, "1"),
        __(ctx, "Show Avatars"),
    ));
    let t8 = __(ctx, "Maximum Rating");
    e(ctx, &format!("<tr class=\"avatar-settings{sa_class}\">\n<th scope=\"row\">{t8}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{t8}</span></legend>\n\n"));
    let rating = o("avatar_rating");
    for (key, label) in [
        ("G", "G &#8212; Suitable for all audiences"),
        ("PG", "PG &#8212; Possibly offensive, usually for audiences 13 and above"),
        ("R", "R &#8212; Intended for adult audiences above 17"),
        ("X", "X &#8212; Even more mature than above"),
    ] {
        let sel = if rating == key { "checked=\"checked\"" } else { "" };
        e(ctx, &format!("\n\t<label><input type='radio' name='avatar_rating' value='{}' {sel}/> {}</label><br />", esc_attr(ctx, key), __(ctx, label)));
    }
    let t9 = __(ctx, "Default Avatar");
    e(ctx, &format!(
        "\n</fieldset></td>\n</tr>\n<tr class=\"avatar-settings{sa_class}\">\n<th scope=\"row\">{t9}</th>\n<td class=\"defaultavatarpicker\"><fieldset><legend class=\"screen-reader-text\"><span>{t9}</span></legend>\n\n<p>\n{}<br />\n</p>\n\n",
        __(ctx, "For users without a custom avatar of their own, you can either display a generic logo or a generated one based on their email address."),
    ));
    let mut defaults = rf_core::Map::new();
    for (k, l) in [
        ("mystery", "Mystery Person"),
        ("blank", "Blank"),
        ("gravatar_default", "Gravatar Logo"),
        ("identicon", "Identicon (Generated)"),
        ("wavatar", "Wavatar (Generated)"),
        ("monsterid", "MonsterID (Generated)"),
        ("retro", "Retro (Generated)"),
        ("robohash", "RoboHash (Generated)"),
        ("initials", "Initials (Generated)"),
        ("color", "Color (Generated)"),
    ] {
        defaults.insert(k.into(), json!(__(ctx, l)));
    }
    let defaults = apply_filters(ctx, "avatar_defaults", Value::Object(defaults), &[]);
    let default = to_php_string(&rf_core::options::get_option_or(ctx, "avatar_default", json!("mystery")));
    let mut list = String::new();
    // `$user_email`: the global set by `setup_userdata()` for the current user.
    let user_email = rf_models::users::wp_get_current_user(ctx).user_email;
    rf_core::hooks::add_filter(ctx, "pre_option_show_avatars", "__return_true", 100, |_, _, _| json!(true));
    if let Value::Object(m) = &defaults {
        for (k, name) in m {
            let sel = if &default == k { "checked=\"checked\" " } else { "" };
            list.push_str(&format!("\n\t<label><input type='radio' name='avatar_default' id='avatar_{k}' value='{}' {sel}/> ", esc_attr(ctx, k)));
            list.push_str(
                &crate::avatar::get_avatar(ctx, &crate::avatar::AvatarFor::Email(user_email.clone()), 32, k, "", &json!({"force_default": true}))
                    .unwrap_or_default(),
            );
            list.push_str(&format!(" {}</label><br />", to_php_string(name)));
        }
    }
    rf_core::hooks::remove_filter(ctx, "pre_option_show_avatars", "__return_true", Some(100));
    e(ctx, &to_php_string(&apply_filters(ctx, "default_avatar_select", json!(list), &[])));
    e(ctx, "\n</fieldset></td>\n</tr>\n");
    do_settings_fields(ctx, "discussion", "avatars");
    e(ctx, "</table>\n\n");
    do_settings_sections(ctx, "discussion");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "</form>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp_can_install_language_pack()`: `file_mod_allowed` plus a writable languages
/// directory (RustFolio never downloads language packs over the network).
pub fn wp_can_install_language_pack(ctx: &Ctx) -> bool {
    let allowed = apply_filters_bool(ctx, "file_mod_allowed", true, &[json!("can_install_language_pack")]);
    if !allowed {
        return false;
    }
    let dir = ctx.app.cfg.web_root.join("wp-content");
    std::fs::metadata(&dir).map(|m| !m.permissions().readonly()).unwrap_or(false)
}

/// `wp-admin/options-general.php`.
pub fn options_general(ctx: &Ctx) -> RfResult<Response> {
    let mut help = p_tag(ctx, "The fields on this screen determine some of the basics of your site setup.")
        + &p_tag(ctx, "Most themes show the site title at the top of every page, in the title bar of the browser, and as the identifying name for syndicated feeds. Many themes also show the tagline.");
    help += &p_tag(ctx, "Two terms you will want to know are the WordPress URL and the site URL. The WordPress URL is where the core WordPress installation files are, and the site URL is the address a visitor uses in the browser to go to your site.");
    help += &format!(
        "<p>{}</p>",
        sprintf(
            &__(ctx, "Though the terms refer to two different concepts, in practice, they can be the same address or different. For example, you can have the core WordPress installation files in the root directory (<code>https://example.com</code>), in which case the two URLs would be the same. Or the <a href=\"%s\">WordPress files can be in a subdirectory</a> (<code>https://example.com/wordpress</code>). In that case, the WordPress URL and the site URL would be different."),
            &[&__(ctx, "https://developer.wordpress.org/advanced-administration/server/wordpress-in-directory/")]
        )
    );
    help += &format!(
        "<p>{}</p>",
        sprintf(
            &__(ctx, "Both WordPress URL and site URL can start with either %1$s or %2$s. A URL starting with %2$s requires an SSL certificate, so be sure that you have one before changing to %2$s. With %2$s, a padlock will appear next to the address in the browser address bar. Both %2$s and the padlock signal that your site meets some basic security requirements, which can build trust with your visitors and with search engines."),
            &["<code>http://</code>", "<code>https://</code>"]
        )
    );
    help += &p_tag(ctx, "If you want site visitors to be able to register themselves, check the membership box. If you want the site administrator to register every new user, leave the box unchecked. In either case, you can set a default user role for all new users.");
    help += &p_tag(ctx, "You can set the language, and WordPress will automatically download and install the translation files (available if your filesystem is writable).");
    help += &p_tag(ctx, "UTC means Coordinated Universal Time.");
    help += &p_tag(ctx, "You must click the Save Changes button at the bottom of the screen for new settings to take effect.");
    admin_bootstrap(ctx)?;
    if !can(ctx, "manage_options") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage options for this site.")));
    }
    let timezone_format = _x(ctx, "Y-m-d H:i:s", "timezone date format");
    rf_core::hooks::add_action(ctx, "admin_head", "options_general_add_js", 10, |ctx, _| {
        let home = rf_core::util::php_json_encode(
            &json!(rf_core::links::home_url(ctx, "")),
            rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() },
        );
        ctx.echo(crate::options_js::OPTIONS_GENERAL_JS_1);
        ctx.echo(&home);
        ctx.echo(crate::options_js::OPTIONS_GENERAL_JS_2);
    });
    settings_screen_tabs(
        ctx,
        &__(ctx, "General Settings"),
        &[("overview", __(ctx, "Overview"), help)],
        "<a href=\"https://wordpress.org/documentation/article/settings-general-screen/\">Documentation on General Settings</a>",
    )?;
    admin_header(ctx)?;
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n\n<form method=\"post\" action=\"options.php\" novalidate=\"novalidate\">\n", title_h1(ctx)));
    settings_fields(ctx, "general");
    e(ctx, &format!(
        "\n<table class=\"form-table\" role=\"presentation\">\n\n<tr>\n<th scope=\"row\"><label for=\"blogname\">{}</label></th>\n<td><input name=\"blogname\" type=\"text\" id=\"blogname\" value=\"{}\" class=\"regular-text\" /></td>\n</tr>\n\n",
        __(ctx, "Site Title"),
        form_option(ctx, "blogname")
    ));
    let sample_tagline = __(ctx, "Just another WordPress site");
    let tagline_description = sprintf(&__(ctx, "In a few words, explain what this site is about. Example: &#8220;%s.&#8221;"), &[&sample_tagline]);
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\"><label for=\"blogdescription\">{}</label></th>\n<td><input name=\"blogdescription\" type=\"text\" id=\"blogdescription\" aria-describedby=\"tagline-description\" value=\"{}\" class=\"regular-text\" />\n<p class=\"description\" id=\"tagline-description\">{}</p></td>\n</tr>\n\n",
        __(ctx, "Tagline"),
        form_option(ctx, "blogdescription"),
        tagline_description
    ));
    if can(ctx, "upload_files") {
        e(ctx, &format!("<tr class=\"hide-if-no-js site-icon-section\">\n<th scope=\"row\">{}</th>\n<td>\n\t", __(ctx, "Site Icon")));
        if let Some(f) = crate::slots::slots(ctx).enqueue_media {
            f(ctx, None);
        }
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "site-icon");
        let has_icon = crate::admin_bar::has_site_icon(ctx);
        let upload_cls = "upload-button button-hero button";
        let update_cls = "button";
        let (wrapper, btn, btn_change) = if has_icon { (" has-site-icon", update_cls, upload_cls) } else { (" hidden", upload_cls, update_cls) };
        let site_icon_id = value_intval(&opt_value(ctx, "site_icon"));
        let site_icon_url = crate::admin_bar::get_site_icon_url(ctx, 512);
        let (mut app_alt, mut browser_alt) = (String::new(), String::new());
        if site_icon_id != 0 {
            let img_alt = to_php_string(&rf_models::meta::get_metadata(ctx, "post", site_icon_id as u64, "_wp_attachment_image_alt", true).unwrap_or(Value::Null));
            let filename = basename(&site_icon_url, "");
            app_alt = sprintf(&__(ctx, "App icon preview: The current image has no alternative text. The file name is: %s"), &[&filename]);
            browser_alt = sprintf(&__(ctx, "Browser icon preview: The current image has no alternative text. The file name is: %s"), &[&filename]);
            if !img_alt.is_empty() && img_alt != "0" {
                app_alt = sprintf(&__(ctx, "App icon preview: Current image: %s"), &[&img_alt]);
                browser_alt = sprintf(&__(ctx, "Browser icon preview: Current image: %s"), &[&img_alt]);
            }
        }
        let icon = esc_url(ctx, &site_icon_url);
        e(ctx, &format!("\n\t<style>\n\t:root {{\n\t\t--site-icon-url: url( '{icon}' );\n\t}}\n\t</style>\n\n"));
        e(ctx, &format!(
            "\t<div id=\"site-icon-preview\" class=\"site-icon-preview settings {}\">\n\t\t<div class=\"direction-wrap\">\n\t\t\t<img id=\"app-icon-preview\" src=\"{icon}\" class=\"app-icon-preview\" alt=\"{}\" />\n\t\t\t<div class=\"site-icon-preview-browser\">\n\t\t\t\t<svg role=\"img\" aria-hidden=\"true\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" class=\"browser-buttons\"><path fill-rule=\"evenodd\" clip-rule=\"evenodd\" d=\"M0 20a6 6 0 1 1 12 0 6 6 0 0 1-12 0Zm18 0a6 6 0 1 1 12 0 6 6 0 0 1-12 0Zm24-6a6 6 0 1 0 0 12 6 6 0 0 0 0-12Z\" /></svg>\n\t\t\t\t<div class=\"site-icon-preview-tab\">\n\t\t\t\t\t<img id=\"browser-icon-preview\" src=\"{icon}\" class=\"browser-icon-preview\" alt=\"{}\" />\n\t\t\t\t\t<div class=\"site-icon-preview-site-title\" id=\"site-icon-preview-site-title\" aria-hidden=\"true\">{}</div>\n\t\t\t\t\t\t<svg role=\"img\" aria-hidden=\"true\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" class=\"close-button\">\n\t\t\t\t\t\t\t<path d=\"M12 13.0607L15.7123 16.773L16.773 15.7123L13.0607 12L16.773 8.28772L15.7123 7.22706L12 10.9394L8.28771 7.22705L7.22705 8.28771L10.9394 12L7.22706 15.7123L8.28772 16.773L12 13.0607Z\" />\n\t\t\t\t\t\t</svg>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</div>\n\t</div>\n\n",
            esc_attr(ctx, wrapper),
            esc_attr(ctx, &app_alt),
            esc_attr(ctx, &browser_alt),
            get_bloginfo_filter(ctx, "name", "display"),
        ));
        e(ctx, &format!(
            "\t<input type=\"hidden\" name=\"site_icon\" id=\"site_icon_hidden_field\" value=\"{}\" />\n\t<div class=\"site-icon-action-buttons\">\n\t\t<button type=\"button\"\n\t\t\tid=\"choose-from-library-button\"\n\t\t\tclass=\"{}\"\n\t\t\tdata-alt-classes=\"{}\"\n\t\t\tdata-size=\"512\"\n\t\t\tdata-choose-text=\"{}\"\n\t\t\tdata-update-text=\"{}\"\n\t\t\tdata-update=\"{}\"\n\t\t\tdata-state=\"{}\"\n\n\t\t>\n",
            form_option(ctx, "site_icon"),
            esc_attr(ctx, btn),
            esc_attr(ctx, btn_change),
            esc_attr__(ctx, "Choose a Site Icon"),
            esc_attr__(ctx, "Change Site Icon"),
            esc_attr__(ctx, "Set as Site Icon"),
            if has_icon { "1" } else { "" },
        ));
        if has_icon {
            e(ctx, &format!("\t\t\t\t\t\t\t{}\t\t\t\t\t</button>\n", __(ctx, "Change Site Icon")));
        } else {
            e(ctx, &format!("\t\t\t\t\t\t\t{}\t\t\t\t\t</button>\n", __(ctx, "Choose a Site Icon")));
        }
        e(ctx, &format!(
            "\t\t<button\n\t\t\tid=\"js-remove-site-icon\"\n\t\t\ttype=\"button\"\n\t\t\t{}\t\t>\n\t\t\t{}\t\t</button>\n\t</div>\n\n\t<p class=\"description\">\n\t\t{}\t</p>\n\n</td>\n</tr>\n\n\t",
            if has_icon { "class=\"button button-secondary reset remove-site-icon\"" } else { "class=\"button button-secondary reset remove-site-icon hidden\"" },
            __(ctx, "Remove Site Icon"),
            sprintf(&__(ctx, "The Site Icon is what you see in browser tabs, bookmark bars, and within the WordPress mobile apps. It should be square and at least <strong>%1$s by %2$s</strong> pixels."), &["512", "512"]),
        ));
    }
    // WP_SITEURL / WP_HOME constants.
    let siteurl_const = ctx.app.cfg.constants.contains_key("WP_SITEURL");
    let home_const = ctx.app.cfg.constants.contains_key("WP_HOME");
    e(ctx, &format!(
        "\n<tr>\n<th scope=\"row\"><label for=\"siteurl\">{}</label></th>\n<td><input name=\"siteurl\" type=\"url\" id=\"siteurl\" value=\"{}\"{} class=\"regular-text code{}\" /></td>\n</tr>\n\n",
        __(ctx, "WordPress Address (URL)"),
        form_option(ctx, "siteurl"),
        disabled_bool(siteurl_const),
        if siteurl_const { " disabled" } else { "" }
    ));
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\"><label for=\"home\">{}</label></th>\n<td><input name=\"home\" type=\"url\" id=\"home\" aria-describedby=\"home-description\" value=\"{}\"{} class=\"regular-text code{}\" />\n\t",
        __(ctx, "Site Address (URL)"),
        form_option(ctx, "home"),
        disabled_bool(home_const),
        if home_const { " disabled" } else { "" }
    ));
    if !home_const {
        e(ctx, "<p class=\"description\" id=\"home-description\">\n\t\t");
        e(ctx, &sprintf(
            &__(ctx, "Enter the same address here unless you <a href=\"%s\">want your site home page to be different from your WordPress installation directory</a>."),
            &[&__(ctx, "https://developer.wordpress.org/advanced-administration/server/wordpress-in-directory/")],
        ));
        e(ctx, "</p>\n");
    }
    e(ctx, "</td>\n</tr>\n\n\n");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\"><label for=\"new_admin_email\">{}</label></th>\n<td><input name=\"new_admin_email\" type=\"email\" id=\"new_admin_email\" aria-describedby=\"new-admin-email-description\" value=\"{}\" class=\"regular-text ltr\" />\n<p class=\"description\" id=\"new-admin-email-description\">{}</p>\n",
        __(ctx, "Administration Email Address"),
        form_option(ctx, "admin_email"),
        __(ctx, "This address is used for admin purposes. If you change this, an email will be sent to your new address to confirm it. <strong>The new address will not become active until confirmed.</strong>")
    ));
    let new_admin_email = opt(ctx, "new_admin_email");
    if !new_admin_email.is_empty() && new_admin_email != "0" && opt(ctx, "admin_email") != new_admin_email {
        let mut msg = sprintf(&__(ctx, "There is a pending change of the admin email to %s."), &[&format!("<code>{}</code>", esc_html(ctx, &new_admin_email))]);
        let url = rf_auth::nonces::wp_nonce_url(ctx, &admin_url(ctx, "options.php?dismiss=new_admin_email"), "dismiss-1-new_admin_email", "_wpnonce");
        msg.push_str(&format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &url), __(ctx, "Cancel")));
        wp_admin_notice(ctx, &msg, &NoticeArgs { additional_classes: vec!["updated".into(), "inline".into()], ..Default::default() });
    }
    e(ctx, "</td>\n</tr>\n\n");
    let membership = __(ctx, "Membership");
    e(ctx, &format!(
        "<tr>\n<th scope=\"row\">{membership}</th>\n<td><fieldset><legend class=\"screen-reader-text\"><span>{membership}</span></legend><label for=\"users_can_register\">\n<input name=\"users_can_register\" type=\"checkbox\" id=\"users_can_register\" value=\"1\" {} />\n\t{}</label>\n</fieldset></td>\n</tr>\n\n",
        checked("1", &opt(ctx, "users_can_register")),
        __(ctx, "Anyone can register")
    ));
    e(ctx, &format!("<tr>\n<th scope=\"row\"><label for=\"default_role\">{}</label></th>\n<td>\n\t", __(ctx, "New User Default Role")));
    let excluded = crate::screen::value_to_str_list(&apply_filters(ctx, "default_role_dropdown_excluded_roles", json!(["administrator", "editor"]), &[]));
    let selected_role = opt(ctx, "default_role");
    let mut roles = crate::users::get_editable_roles(ctx);
    roles.retain(|role, _| !(excluded.contains(role) && *role != selected_role));
    e(ctx, &format!(
        "\t<select name=\"default_role\" id=\"default_role\">{}</select>\n</td>\n</tr>\n\n\t",
        crate::template::wp_dropdown_roles_from(ctx, &selected_role, &roles)
    ));
    let languages = rf_l10n::get_available_languages(ctx, None);
    let translations = rf_l10n::cached_available_translations(ctx);
    if !languages.is_empty() || !translations.is_empty() {
        e(ctx, &format!(
            "\t<tr>\n\t\t<th scope=\"row\"><label for=\"WPLANG\">{}<span class=\"dashicons dashicons-translation\" aria-hidden=\"true\"></span></label></th>\n\t\t<td>\n\t\t\t",
            __(ctx, "Site Language")
        ));
        let mut locale = rf_l10n::get_locale(ctx);
        if !languages.contains(&locale) {
            locale.clear();
        }
        let args = rf_l10n::DropdownLanguagesArgs {
            name: "WPLANG".into(),
            id: "WPLANG".into(),
            selected: locale,
            languages: languages.clone(),
            translations: translations.clone(),
            show_available_translations: can(ctx, "install_languages") && wp_can_install_language_pack(ctx),
            ..Default::default()
        };
        e(ctx, &rf_l10n::wp_dropdown_languages(ctx, &args).unwrap_or_default());
        e(ctx, "\t\t</td>\n\t</tr>\n\t");
    }
    e(ctx, "<tr>\n");
    let current_offset_v = opt_value(ctx, "gmt_offset");
    let current_offset = to_php_string(&current_offset_v);
    let tz_option = opt(ctx, "timezone_string");
    let mut tzstring = tz_option.clone();
    let mut check_zone_info = true;
    if tzstring.contains("Etc/GMT") {
        tzstring.clear();
    }
    let offset_f: f64 = current_offset.trim().parse().unwrap_or(0.0);
    if tzstring.is_empty() {
        check_zone_info = false;
        if offset_f as i64 == 0 {
            tzstring = "UTC+0".into();
        } else if offset_f < 0.0 {
            tzstring = format!("UTC{current_offset}");
        } else {
            tzstring = format!("UTC+{current_offset}");
        }
    }
    let user_locale = rf_l10n::get_user_locale(ctx, current_user_id(ctx));
    e(ctx, &format!(
        "<th scope=\"row\"><label for=\"timezone_string\">{}</label></th>\n<td>\n\n<select id=\"timezone_string\" name=\"timezone_string\" aria-describedby=\"timezone-description\">\n\t{}</select>\n\n<p class=\"description\" id=\"timezone-description\">\n",
        __(ctx, "Timezone"),
        crate::timezone::wp_timezone_choice(ctx, &tzstring, Some(&user_locale))
    ));
    e(ctx, &sprintf(&__(ctx, "Choose either a city in the same timezone as you or a %s (Coordinated Universal Time) time offset."), &["<abbr>UTC</abbr>"]));
    e(ctx, "</p>\n\n<p class=\"timezone-info\">\n\t<span id=\"utc-time\">\n\t");
    e(ctx, &sprintf(&__(ctx, "Universal time is %s."), &[&format!("<code>{}</code>", rf_l10n::date::date_i18n(ctx, &timezone_format, None, true))]));
    e(ctx, "\t</span>\n");
    let offset_nonempty = !matches!(current_offset.as_str(), "" | "0");
    if !tz_option.is_empty() || offset_nonempty {
        e(ctx, "\t<span id=\"local-time\">\n\t");
        e(ctx, &sprintf(&__(ctx, "Local time is %s."), &[&format!("<code>{}</code>", rf_l10n::date::date_i18n(ctx, &timezone_format, None, false))]));
        e(ctx, "\t</span>\n");
    }
    e(ctx, "</p>\n\n");
    if check_zone_info && !tzstring.is_empty() {
        let now = ctx.time();
        e(ctx, "<p class=\"timezone-info\">\n<span>\n\t");
        if crate::timezone::is_dst(&tzstring, now) {
            e(ctx, &__(ctx, "This timezone is currently in daylight saving time."));
        } else {
            e(ctx, &__(ctx, "This timezone is currently in standard time."));
        }
        e(ctx, "\t<br />\n\t");
        if crate::timezone::is_timezone_identifier_with_bc(&tzstring) {
            if let Some((ts, isdst)) = crate::timezone::next_transition(&tzstring, now) {
                e(ctx, " ");
                let message = if isdst { __(ctx, "Daylight saving time begins on: %s.") } else { __(ctx, "Standard time begins on: %s.") };
                e(ctx, &sprintf(&message, &[&format!("<code>{}</code>", rf_l10n::date::wp_date(ctx, &__(ctx, "F j, Y g:i a"), Some(ts), None))]));
            } else {
                e(ctx, &__(ctx, "This timezone does not observe daylight saving time."));
            }
        }
        e(ctx, "\t</span>\n</p>\n");
    }
    e(ctx, "</td>\n</tr>\n\n");
    for (kind, title, defaults) in [
        ("date", __(ctx, "Date Format"), json!([__(ctx, "F j, Y"), "Y-m-d", "m/d/Y", "d/m/Y", "d.m.Y"])),
        ("time", __(ctx, "Time Format"), json!([__(ctx, "g:i a"), "g:i A", "H:i"])),
    ] {
        e(ctx, &format!("<tr>\n<th scope=\"row\">{title}</th>\n<td>\n\t<fieldset><legend class=\"screen-reader-text\"><span>{title}</span></legend>\n"));
        let mut formats = crate::screen::value_to_str_list(&apply_filters(ctx, &format!("{kind}_formats"), defaults, &[]));
        let mut seen = std::collections::HashSet::new();
        formats.retain(|f| seen.insert(f.clone()));
        let current = opt(ctx, &format!("{kind}_format"));
        let mut custom = true;
        for f in &formats {
            e(ctx, &format!("\t<label><input type='radio' name='{kind}_format' value='{}'", esc_attr(ctx, f)));
            if &current == f {
                e(ctx, " checked='checked'");
                custom = false;
            }
            e(ctx, &format!(
                " /> <span class=\"date-time-text format-i18n\">{}</span><code>{}</code></label><br />\n",
                rf_l10n::date::date_i18n(ctx, f, None, false),
                esc_html(ctx, f)
            ));
        }
        e(ctx, &format!("<label><input type=\"radio\" name=\"{kind}_format\" id=\"{kind}_format_custom_radio\" value=\"\\c\\u\\s\\t\\o\\m\""));
        e(ctx, &checked_bool(custom));
        let (enter, custom_label) = if kind == "date" {
            ("enter a custom date format in the following field", "Custom date format:")
        } else {
            ("enter a custom time format in the following field", "Custom time format:")
        };
        e(ctx, &format!(
            "/> <span class=\"date-time-text date-time-custom-text\">{}<span class=\"screen-reader-text\"> {}</span></span></label><label for=\"{kind}_format_custom\" class=\"screen-reader-text\">{}</label><input type=\"text\" name=\"{kind}_format_custom\" id=\"{kind}_format_custom\" value=\"{}\" class=\"small-text\" /><br /><p><strong>{}</strong> <span class=\"example\">{}</span><span class='spinner'></span>\n</p>",
            __(ctx, "Custom:"),
            __(ctx, enter),
            __(ctx, custom_label),
            esc_attr(ctx, &current),
            __(ctx, "Preview:"),
            rf_l10n::date::date_i18n(ctx, &current, None, false)
        ));
        if kind == "time" {
            e(ctx, &format!(
                "\t<p class='date-time-doc'>{}</p>\n",
                __(ctx, "<a href=\"https://wordpress.org/documentation/article/customize-date-and-time-format/\">Documentation on date and time formatting</a>.")
            ));
        }
        e(ctx, "\t</fieldset>\n</td>\n</tr>\n");
        if kind == "date" {
            e(ctx, "\n");
        }
    }
    e(ctx, &format!("<tr>\n<th scope=\"row\"><label for=\"start_of_week\">{}</label></th>\n<td><select name=\"start_of_week\" id=\"start_of_week\">\n", __(ctx, "Week Starts On")));
    let sow = value_intval(&opt_value(ctx, "start_of_week"));
    let locale = rf_l10n::locale::wp_locale(ctx);
    for day in 0..=6usize {
        let sel = if sow == day as i64 { "selected=\"selected\"" } else { "" };
        e(ctx, &format!("\n\t<option value='{day}' {sel}>{}</option>", locale.get_weekday(day)));
    }
    e(ctx, "</select></td>\n</tr>\n");
    do_settings_fields(ctx, "general", "default");
    e(ctx, "</table>\n\n");
    do_settings_sections(ctx, "general");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "</form>\n\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `got_url_rewrite()`: `apply_filters( 'got_url_rewrite', got_mod_rewrite() || $is_nginx
/// || $is_caddy || iis7_supports_permalinks() )`. RustFolio is none of those servers, so
/// the default is `false` exactly like the reference PHP install served by PHP's built-in
/// server (the integrator adds a `got_url_rewrite` → `true` filter when its router serves
/// pretty permalinks without `/index.php`).
pub fn got_url_rewrite(ctx: &Ctx) -> bool {
    let got_mod = apply_filters_bool(ctx, "got_rewrite", false, &[]);
    apply_filters_bool(ctx, "got_url_rewrite", got_mod, &[])
}

/// `$wp_rewrite->using_index_permalinks()`.
pub fn using_index_permalinks(ctx: &Ctx) -> bool {
    let ps = opt(ctx, "permalink_structure");
    !ps.is_empty() && regex::Regex::new(r"^/?index\.php").unwrap().is_match(&ps)
}

/// `$wp_rewrite->set_permalink_structure()` / `set_category_base()` / `set_tag_base()`:
/// update the option when it changed (rf-rewrite rebuilds its `WP_Rewrite` per request);
/// the permalink structure also fires `permalink_structure_changed`.
fn set_rewrite_option(ctx: &Ctx, name: &str, value: &str) -> RfResult<()> {
    let old = opt(ctx, name);
    if old != value {
        rf_core::options::update_option(ctx, name, json!(value), None)?;
        if name == "permalink_structure" {
            rf_core::hooks::do_action(ctx, "permalink_structure_changed", &[json!(old), json!(value)]);
        }
    }
    Ok(())
}

/// `preg_replace( '#/+#', '/', '/' . str_replace( '#', '', $s ) )`.
fn collapse_slashes(s: &str) -> String {
    let s = format!("/{}", s.replace('#', ""));
    regex::Regex::new("/+").unwrap().replace_all(&s, "/").into_owned()
}

/// `wp-admin/options-permalink.php` (GET form + POST save; `.htaccess`/`web.config`
/// handling never applies: RustFolio is neither Apache nor IIS).
pub fn options_permalink(ctx: &Ctx) -> RfResult<Response> {
    let p = |t: &str| p_tag(ctx, t);
    let tabs = [
        (
            "overview",
            __(ctx, "Overview"),
            p("Permalinks are the permanent URLs to your individual pages and blog posts, as well as your category and tag archives. A permalink is the web address used to link to your content. The URL to each post should be permanent, and never change &#8212; hence the name permalink.")
                + &p("This screen allows you to choose your permalink structure. You can choose from common settings or create custom URL structures.")
                + &p("You must click the Save Changes button at the bottom of the screen for new settings to take effect."),
        ),
        (
            "permalink-settings",
            __(ctx, "Permalink Settings"),
            p("Permalinks can contain useful information, such as the post date, title, or other elements. You can choose from any of the suggested permalink formats, or you can craft your own if you select Custom Structure.")
                + &format!("<p>{}</p>", sprintf(&__(ctx, "If you pick an option other than Plain, your general URL path with structure tags (terms surrounded by %s) will also appear in the custom structure field and your path can be further modified there."), &["<code>%</code>"]))
                + &format!("<p>{}</p>", sprintf(&__(ctx, "When you assign multiple categories or tags to a post, only one can show up in the permalink: the lowest numbered category. This applies if your custom structure includes %1$s or %2$s."), &["<code>%category%</code>", "<code>%tag%</code>"]))
                + &p("You must click the Save Changes button at the bottom of the screen for new settings to take effect."),
        ),
        (
            "custom-structures",
            __(ctx, "Custom Structures"),
            p("The Optional fields let you customize the &#8220;category&#8221; and &#8220;tag&#8221; base names that will appear in archive URLs. For example, the page listing all posts in the &#8220;Uncategorized&#8221; category could be <code>/topics/uncategorized</code> instead of <code>/category/uncategorized</code>.")
                + &p("You must click the Save Changes button at the bottom of the screen for new settings to take effect."),
        ),
    ];
    admin_bootstrap(ctx)?;
    if !can(ctx, "manage_options") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to manage options for this site.")));
    }
    crate::state::set_title(ctx, &__(ctx, "Permalink Settings"));
    crate::state::set_parent_file(ctx, "options-general.php");
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        for (id, t, c) in &tabs {
            s.add_help_tab(ctx, HelpTab::new(id, t, c));
        }
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/settings-permalinks-screen/\">Documentation on Permalinks Settings</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/customize-permalinks/\">Documentation on Using Permalinks</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    let mut permalink_structure = opt(ctx, "permalink_structure");
    let index_php_prefix = if got_url_rewrite(ctx) { "" } else { "/index.php" };
    let blog_prefix = "";
    let mut category_base = opt(ctx, "category_base");
    let mut tag_base = opt(ctx, "tag_base");
    let mut structure_updated = false;
    if post_isset(ctx, "permalink_structure") || post_isset(ctx, "category_base") {
        check_admin_referer(ctx, "update-permalink", "_wpnonce")?;
        if post_isset(ctx, "permalink_structure") {
            permalink_structure = match post(ctx, "selection") {
                Some(sel) if sel != "custom" => sel,
                _ => post(ctx, "permalink_structure").unwrap_or_default(),
            };
            if !permalink_structure.is_empty() && permalink_structure != "0" {
                permalink_structure = format!("{blog_prefix}{}", collapse_slashes(&permalink_structure));
            }
            permalink_structure = to_php_string(&rf_core::options::sanitize_option(ctx, "permalink_structure", json!(permalink_structure)));
            set_rewrite_option(ctx, "permalink_structure", &permalink_structure)?;
            structure_updated = true;
        }
        if post_isset(ctx, "category_base") {
            category_base = post(ctx, "category_base").unwrap_or_default();
            if !category_base.is_empty() && category_base != "0" {
                category_base = format!("{blog_prefix}{}", collapse_slashes(&category_base));
            }
            set_rewrite_option(ctx, "category_base", &category_base)?;
        }
        if post_isset(ctx, "tag_base") {
            tag_base = post(ctx, "tag_base").unwrap_or_default();
            if !tag_base.is_empty() && tag_base != "0" {
                tag_base = format!("{blog_prefix}{}", collapse_slashes(&tag_base));
            }
            set_rewrite_option(ctx, "tag_base", &tag_base)?;
        }
    }
    if structure_updated {
        let message = __(ctx, "Permalink structure updated.");
        if crate::template::get_settings_errors(ctx, "", false).is_empty() {
            crate::template::add_settings_error(ctx, "general", "settings_updated", &message, "success");
        }
        let errs: Vec<Value> = crate::template::get_settings_errors(ctx, "", false).iter().map(|e| e.to_value()).collect();
        rf_core::options::set_transient(ctx, "settings_errors", Value::Array(errs), 30)?;
        return Err(redirect_exit(ctx, &admin_url(ctx, "options-permalink.php?settings-updated=true")));
    }
    flush_rewrite_rules(ctx, true);
    admin_header(ctx)?;
    e(ctx, &format!("<div class=\"wrap\">\n<h1>{}</h1>\n\n<form name=\"form\" action=\"options-permalink.php\" method=\"post\">\n", title_h1(ctx)));
    e(ctx, &crate::util::wp_nonce_field(ctx, "update-permalink", "_wpnonce", true));
    e(ctx, "\n<p>\n");
    e(ctx, &sprintf(
        &__(ctx, "WordPress offers you the ability to create a custom URL structure for your permalinks and archives. Custom URL structures can improve the aesthetics, usability, and forward-compatibility of your links. A <a href=\"%s\">number of tags are available</a>, and here are some examples to get you started."),
        &[&__(ctx, "https://wordpress.org/documentation/article/customize-permalinks/")],
    ));
    e(ctx, "</p>\n\n");
    let url_base = home_url(ctx, &format!("{blog_prefix}{index_php_prefix}"));
    let now = ctx.time();
    let gm = |f: &str| rf_l10n::datetime::DateTime::from_timestamp(now, rf_l10n::datetime::TimeZone::utc()).format(f);
    let sample = _x(ctx, "sample-post", "sample permalink structure");
    let archives = _x(ctx, "archives", "sample permalink base");
    let default_structures: Vec<(&str, String, String, String)> = vec![
        ("plain", __(ctx, "Plain"), String::new(), home_url(ctx, "/?p=123")),
        ("day-name", __(ctx, "Day and name"), format!("{index_php_prefix}/%year%/%monthnum%/%day%/%postname%/"), format!("{url_base}/{}/{sample}/", gm("Y/m/d"))),
        ("month-name", __(ctx, "Month and name"), format!("{index_php_prefix}/%year%/%monthnum%/%postname%/"), format!("{url_base}/{}/{sample}/", gm("Y/m"))),
        ("numeric", __(ctx, "Numeric"), format!("{index_php_prefix}/{archives}/%post_id%"), format!("{url_base}/{archives}/123")),
        ("post-name", __(ctx, "Post name"), format!("{index_php_prefix}/%postname%/"), format!("{url_base}/{sample}/")),
    ];
    let tags = json!({
        "year": __(ctx, "%s (The year of the post, four digits, for example 2004.)"),
        "monthnum": __(ctx, "%s (Month of the year, for example 05.)"),
        "day": __(ctx, "%s (Day of the month, for example 28.)"),
        "hour": __(ctx, "%s (Hour of the day, for example 15.)"),
        "minute": __(ctx, "%s (Minute of the hour, for example 43.)"),
        "second": __(ctx, "%s (Second of the minute, for example 33.)"),
        "post_id": __(ctx, "%s (The unique ID of the post, for example 423.)"),
        "postname": __(ctx, "%s (The sanitized post title (slug).)"),
        "category": __(ctx, "%s (Category slug. Nested sub-categories appear as nested directories in the URL.)"),
        "author": __(ctx, "%s (A sanitized version of the author name.)"),
    });
    let available_tags = crate::screen::value_to_str_map(&apply_filters(ctx, "available_permalink_structure_tags", tags, &[]));
    let tag_added = __(ctx, "%s added to permalink structure");
    let tag_removed = __(ctx, "%s removed from permalink structure");
    let tag_already_used = __(ctx, "%s (already used in permalink structure)");
    e(ctx, &format!("<h2 id=\"wp-settings-section-common-settings\" class=\"title\">{}</h2>\n<p>\n", __(ctx, "Common Settings")));
    e(ctx, &sprintf(
        &__(ctx, "Select the permalink structure for your website. Including the %s tag makes links easy to understand, and can help your posts rank higher in search engines."),
        &["<code>%postname%</code>"],
    ));
    let pst = __(ctx, "Permalink structure");
    e(ctx, &format!(
        "</p>\n<table class=\"form-table permalink-structure\" role=\"presentation\">\n<tbody>\n<tr>\n\t<th scope=\"row\">{pst}</th>\n\t<td>\n\t\t<fieldset class=\"structure-selection\">\n\t\t\t<legend class=\"screen-reader-text\">{pst}</legend>\n\t\t\t"
    ));
    for (id, label, value, example) in &default_structures {
        let id = esc_attr(ctx, id);
        e(ctx, &format!(
            "\t\t\t<div class=\"row\">\n\t\t\t\t<input id=\"permalink-input-{id}\"\n\t\t\t\t\tname=\"selection\" aria-describedby=\"permalink-{id}\"\n\t\t\t\t\ttype=\"radio\" value=\"{}\"\n\t\t\t\t\t{}\t\t\t\t/>\n\t\t\t\t<div>\n\t\t\t\t\t<label for=\"permalink-input-{id}\">\n\t\t\t\t\t\t{}\t\t\t\t\t</label>\n\t\t\t\t\t<p>\n\t\t\t\t\t\t<code id=\"permalink-{id}\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</code>\n\t\t\t\t\t</p>\n\t\t\t\t</div>\n\t\t\t</div><!-- .row -->\n\t\t\t",
            esc_attr(ctx, value),
            checked(value, &permalink_structure),
            esc_html(ctx, label),
            esc_html(ctx, example)
        ));
    }
    let is_custom = !default_structures.iter().any(|d| d.2 == permalink_structure);
    e(ctx, &format!(
        "\n\t\t\t<div class=\"row\">\n\t\t\t\t<input id=\"custom_selection\"\n\t\t\t\t\tname=\"selection\" type=\"radio\" value=\"custom\"\n\t\t\t\t\t{}\t\t\t\t/>\n\t\t\t\t<div>\n\t\t\t\t\t<label for=\"custom_selection\">{}</label>\n\t\t\t\t\t<p>\n\t\t\t\t\t\t<label for=\"permalink_structure\" class=\"screen-reader-text\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</label>\n\t\t\t\t\t\t<span class=\"code\">\n\t\t\t\t\t\t\t<code id=\"permalink-custom\">{}</code>\n\t\t\t\t\t\t\t<input name=\"permalink_structure\" id=\"permalink_structure\"\n\t\t\t\t\t\t\t\ttype=\"text\" value=\"{}\"\n\t\t\t\t\t\t\t\taria-describedby=\"permalink-custom\" class=\"regular-text code\"\n\t\t\t\t\t\t\t/>\n\t\t\t\t\t\t</span>\n\t\t\t\t\t</p>\n\n\t\t\t\t\t<div class=\"available-structure-tags hide-if-no-js\">\n\t\t\t\t\t\t<div id=\"custom_selection_updated\" aria-live=\"assertive\" class=\"screen-reader-text\"></div>\n\t\t\t\t\t\t",
        checked_bool(is_custom),
        __(ctx, "Custom Structure"),
        __(ctx, "Customize permalink structure by selecting available tags"),
        esc_url(ctx, &url_base),
        esc_attr(ctx, &permalink_structure)
    ));
    if !available_tags.is_empty() {
        e(ctx, &format!("\t\t\t\t\t\t<fieldset>\n\t\t\t\t\t\t\t<legend>{}</legend>\n\t\t\t\t\t\t\t<ul role=\"list\">\n\t\t\t\t\t\t\t", __(ctx, "Available tags:")));
        for (tag, explanation) in &available_tags {
            e(ctx, &format!(
                "\t\t\t\t\t\t\t\t<li>\n\t\t\t\t\t\t\t\t\t<button type=\"button\"\n\t\t\t\t\t\t\t\t\t\tclass=\"button button-secondary\"\n\t\t\t\t\t\t\t\t\t\taria-label=\"{}\"\n\t\t\t\t\t\t\t\t\t\tdata-added=\"{}\"\n\t\t\t\t\t\t\t\t\t\tdata-removed=\"{}\"\n\t\t\t\t\t\t\t\t\t\tdata-used=\"{}\">\n\t\t\t\t\t\t\t\t\t\t%{}%\t\t\t\t\t\t\t\t\t</button>\n\t\t\t\t\t\t\t\t</li>\n\t\t\t\t\t\t\t",
                esc_attr(ctx, &sprintf(explanation, &[tag])),
                esc_attr(ctx, &sprintf(&tag_added, &[tag])),
                esc_attr(ctx, &sprintf(&tag_removed, &[tag])),
                esc_attr(ctx, &sprintf(&tag_already_used, &[tag])),
                esc_html(ctx, tag)
            ));
        }
        e(ctx, "\t\t\t\t\t\t\t</ul>\n\t\t\t\t\t\t</fieldset>\n\t\t\t\t\t\t");
    }
    e(ctx, "\t\t\t\t\t</div><!-- .available-structure-tags -->\n\t\t\t\t</div>\n\t\t\t</div><!-- .row -->\n\t\t</fieldset><!-- .structure-selection -->\n\t</td>\n</tr>\n</tbody>\n</table>\n\n");
    e(ctx, &format!("<h2 id=\"wp-settings-section-optional\" class=\"title\">{}</h2>\n<p class=\"permalink-structure-optional-description\">\n", __(ctx, "Optional")));
    e(ctx, &sprintf(
        &__(ctx, "If you like, you may enter custom structures for your category and tag URLs here. For example, using <code>topics</code> as your category base would make your category links like <code>%s/topics/uncategorized/</code>. If you leave these blank the defaults will be used."),
        &[&url_base],
    ));
    e(ctx, &format!(
        "</p>\n\n<table class=\"form-table\" role=\"presentation\">\n\t<tr>\n\t\t<th>\n\t\t\t<label for=\"category_base\">\n\t\t\t\t{}\t\t\t</label>\n\t\t</th>\n\t\t<td>\n\t\t\t\t\t<input name=\"category_base\" id=\"category_base\" type=\"text\"\n\t\t\t\tvalue=\"{}\" class=\"regular-text code\"\n\t\t\t/>\n\t\t\t\t</td>\n\t</tr>\n\t<tr>\n\t\t<th>\n\t\t\t<label for=\"tag_base\">{}</label>\n\t\t</th>\n\t\t<td>\n\t\t\t\t\t<input name=\"tag_base\" id=\"tag_base\" type=\"text\"\n\t\t\t\tvalue=\"{}\" class=\"regular-text code\"\n\t\t\t/>\n\t\t\t\t</td>\n\t</tr>\n\t",
        __(ctx, "Category base"),
        esc_attr(ctx, &category_base),
        __(ctx, "Tag base"),
        esc_attr(ctx, &tag_base)
    ));
    do_settings_fields(ctx, "permalink", "optional");
    e(ctx, "</table>\n\n");
    do_settings_sections(ctx, "permalink");
    e(ctx, "\n");
    submit_button(ctx, "", "primary", "submit", true, None);
    e(ctx, "</form>\n\n\t\t\t\t\n</div><!-- .wrap -->\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
