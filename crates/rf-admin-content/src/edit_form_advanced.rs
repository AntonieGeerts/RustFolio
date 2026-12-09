//! The classic post form (`wp-admin/edit-form-advanced.php`) used by post types without the
//! block editor (attachments, `wp_navigation`, `show_in_rest => false` types), plus the
//! template helpers it hooks: `_admin_notice_post_locked()`, `_local_storage_notice()`,
//! `_wp_posts_page_notice()` (wp-admin/includes/post.php / template.php),
//! `edit_form_image_editor()` and `attachment_submitbox_metadata()`
//! (wp-admin/includes/media.php). The meta boxes live in [`crate::meta_boxes`].

use crate::meta_boxes::{ClassicState, post_comments_list_table_js_vars, publish_box_date};
use crate::util::*;
use rf_admin::header::admin_header;
use rf_admin::screen::HelpTab;
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{add_action, apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::types::Post;

pub use crate::meta_boxes::{meta_box_callback, strtotime_mysql};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn p(s: &str) -> String {
    format!("<p>{s}</p>")
}

/// `get_user_count()` (single site: the `user_count` option).
fn get_user_count(ctx: &Ctx) -> i64 {
    let v = rf_core::options::get_option(ctx, "user_count");
    if v.is_null() || v == json!(false) { -1 } else { value_intval(&v) }
}

/// `add_thickbox()` (wp-includes/general-template.php; not multisite).
fn add_thickbox(ctx: &Ctx) {
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "thickbox");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "thickbox");
}

/// The `post_updated_messages` table of edit-form-advanced.php.
fn updated_messages(ctx: &Ctx, post: &Post, viewable: bool) -> Value {
    let permalink = get_permalink(ctx, post.id);
    let preview_url = rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Post(post), &[], "").unwrap_or_default();
    let link = |url: &str, text: &str, blank: bool| {
        if !viewable {
            return String::new();
        }
        let t = if blank { " target=\"_blank\"" } else { "" };
        format!(" <a{t} href=\"{}\">{}</a>", esc_url(ctx, url), __(ctx, text))
    };
    let scheduled_date = publish_box_date(ctx, &post.post_date);
    let revision = get(ctx, "revision");
    let build = |noun: &str| -> Value {
        let preview = link(&preview_url, &format!("Preview {}", noun.to_lowercase()), true);
        let scheduled = link(&permalink, &format!("Preview {}", noun.to_lowercase()), true);
        let view = link(&permalink, &format!("View {}", noun.to_lowercase()), false);
        let restored = match &revision {
            Some(r) => json!(sprintf(
                &__(ctx, &format!("{noun} restored to revision from %s.")),
                &[&rf_query::post_template::wp_post_revision_title(ctx, rf_core::php::intval(r).max(0) as u64, false).unwrap_or_default()]
            )),
            None => json!(false),
        };
        json!([
            "",
            format!("{}{view}", __(ctx, &format!("{noun} updated."))),
            __(ctx, "Custom field updated."),
            __(ctx, "Custom field deleted."),
            __(ctx, &format!("{noun} updated.")),
            restored,
            format!("{}{view}", __(ctx, &format!("{noun} published."))),
            __(ctx, &format!("{noun} saved.")),
            format!("{}{preview}", __(ctx, &format!("{noun} submitted."))),
            format!("{}{scheduled}", sprintf(&__(ctx, &format!("{noun} scheduled for: %s.")), &[&format!("<strong>{scheduled_date}</strong>")])),
            format!("{}{preview}", __(ctx, &format!("{noun} draft updated."))),
        ])
    };
    let mut attachment = Map::new();
    for i in 1..=10 {
        attachment.insert(i.to_string(), json!(__(ctx, "Media file updated.")));
    }
    json!({"post": build("Post"), "page": build("Page"), "attachment": attachment})
}

fn message_at(v: Option<&Value>, n: u64) -> Option<Value> {
    match v? {
        Value::Array(a) => a.get(n as usize).cloned(),
        Value::Object(m) => m.get(&n.to_string()).cloned(),
        _ => None,
    }
    .filter(|v| !v.is_null())
}

/// The contextual help of edit-form-advanced.php.
fn add_help(ctx: &Ctx, post_type: &str) {
    let Some(screen) = rf_admin::screen::get_current_screen(ctx) else { return };
    let tab = |id: &str, title: &str, content: String| {
        screen.borrow_mut().add_help_tab(ctx, HelpTab::new(id, &__(ctx, title), &content));
    };
    let sidebar = |s: String| screen.borrow_mut().set_help_sidebar(&s);
    let more = p(&format!("<strong>{}</strong>", __(ctx, "For more information:")));
    let forums = p(&__(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>"));
    match post_type {
        "post" => {
            tab("customize-display", "Customizing This Display", p(&__(ctx, "The title field and the big Post Editing Area are fixed in place, but you can reposition all the other boxes using drag and drop. You can also minimize or expand them by clicking the title bar of each box. Use the Screen Options tab to unhide more boxes (Excerpt, Send Trackbacks, Custom Fields, Discussion, Slug, Author) or to choose a 1- or 2-column layout for this screen.")));
            let mut t = p(&__(ctx, "<strong>Title</strong> &mdash; Enter a title for your post. After you enter a title, you&#8217;ll see the permalink below, which you can edit."));
            t += &p(&__(ctx, "<strong>Post editor</strong> &mdash; Enter the text for your post. There are two modes of editing: Visual and Code. Choose the mode by clicking on the appropriate tab."));
            t += &p(&__(ctx, "Visual mode gives you an editor that is similar to a word processor. Click the Extended Toolbar button to get a second row of controls."));
            t += &p(&__(ctx, "The Code mode allows you to enter HTML along with your post text. Note that &lt;p&gt; and &lt;br&gt; tags are converted to line breaks when switching to the Code editor to make it less cluttered. When you type, a single line break can be used instead of typing &lt;br&gt;, and two line breaks instead of paragraph tags. The line breaks are converted back to tags automatically."));
            t += &p(&__(ctx, "You can insert media files by clicking the button above the post editor and following the directions. You can align or edit images using the inline formatting toolbar available in Visual mode."));
            t += &p(&__(ctx, "You can enable distraction-free writing mode using the icon to the right. This feature is not available for old browsers or devices with small screens, and requires that the full-height editor be enabled in Screen Options."));
            t += &p(&sprintf(&__(ctx, "Keyboard users: When you are working in the visual editor, you can use %s to access the toolbar."), &["<kbd>Alt + F10</kbd>"]));
            tab("title-post-editor", "Title and Post Editor", t);
            sidebar(format!(
                "{}{more}{}{forums}",
                p(&sprintf(&__(ctx, "You can also create posts with the <a href=\"%s\">Press This bookmarklet</a>."), &["tools.php"])),
                p(&__(ctx, "<a href=\"https://wordpress.org/documentation/article/write-posts-classic-editor/\">Documentation on Writing and Editing Posts</a>"))
            ));
        }
        "page" => {
            let about = p(&__(ctx, "Pages are similar to posts in that they have a title, body text, and associated metadata, but they are different in that they are not part of the chronological blog stream, kind of like permanent posts. Pages are not categorized or tagged, but can have a hierarchy. You can nest pages under other pages by making one the &#8220;Parent&#8221; of the other, creating a group of pages."))
                + &p(&__(ctx, "Creating a Page is very similar to creating a Post, and the screens can be customized in the same way using drag and drop, the Screen Options tab, and expanding/collapsing boxes as you choose. This screen also has the distraction-free writing space, available in both the Visual and Code modes via the Fullscreen buttons. The Page editor mostly works the same as the Post editor, but there are some Page-specific features in the Page Attributes box."));
            tab("about-pages", "About Pages", about);
            sidebar(format!(
                "{more}{}{}{forums}",
                p(&__(ctx, "<a href=\"https://wordpress.org/documentation/article/pages-add-new-screen/\">Documentation on Adding New Pages</a>")),
                p(&__(ctx, "<a href=\"https://wordpress.org/documentation/article/pages-screen/\">Documentation on Editing Pages</a>"))
            ));
        }
        "attachment" => {
            let c = p(&__(ctx, "This screen allows you to edit fields for metadata in a file within the media library."))
                + &p(&__(ctx, "For images only, you can click on Edit Image under the thumbnail to expand out an inline image editor with icons for cropping, rotating, or flipping the image as well as for undoing and redoing. The boxes on the right give you more options for scaling the image, for cropping it, and for cropping the thumbnail in a different way than you crop the original image. You can click on Help in those boxes to get more information."))
                + &p(&__(ctx, "Note that you crop the image by clicking on it (the Crop icon is already selected) and dragging the cropping frame to select the desired part. Then click Save to retain the cropping."))
                + &p(&__(ctx, "Remember to click Update to save metadata entered or changed."));
            tab("overview", "Overview", c);
            sidebar(format!("{more}{}{forums}", p(&__(ctx, "<a href=\"https://wordpress.org/documentation/article/edit-media/\">Documentation on Edit Media</a>"))));
        }
        _ => {}
    }
    if post_type == "post" || post_type == "page" {
        let m = p(&__(ctx, "You can upload and insert media (images, audio, documents, etc.) by clicking the Add Media button. You can select from the images and files already uploaded to the Media Library, or upload new media to add to your page or post. To create an image gallery, select the images to add and click the &#8220;Create a new gallery&#8221; button."))
            + &p(&__(ctx, "You can also embed media from many popular websites including Twitter, YouTube, Flickr and others by pasting the media URL on its own line into the content of your post/page. <a href=\"https://wordpress.org/documentation/article/embeds/\">Learn more about embeds</a>."));
        tab("inserting-media", "Inserting Media", m);
    }
    if post_type == "post" {
        let mut b = p(&__(ctx, "Several boxes on this screen contain settings for how your content will be published, including:"));
        b += "<ul><li>";
        b += &__(ctx, "<strong>Publish</strong> &mdash; You can set the terms of publishing your post in the Publish box. For Status, Visibility, and Publish (immediately), click on the Edit link to reveal more options. Visibility includes options for password-protecting a post or making it stay at the top of your blog indefinitely (sticky). The Password protected option allows you to set an arbitrary password for each post. The Private option hides the post from everyone except editors and administrators. Publish (immediately) allows you to set a future or past date and time, so you can schedule a post to be published in the future or backdate a post.");
        b += "</li>";
        if rf_theme::supports::current_theme_supports(ctx, "post-formats", &[]) && rf_models::post_types::post_type_supports(ctx, "post", "post-formats") {
            b += &format!("<li>{}</li>", __(ctx, "<strong>Format</strong> &mdash; Post Formats designate how your theme will display a specific post. For example, you could have a <em>standard</em> blog post with a title and paragraphs, or a short <em>aside</em> that omits the title and contains a short text blurb. Your theme could enable all or some of 10 possible formats. <a href=\"https://developer.wordpress.org/advanced-administration/wordpress/post-formats/#supported-formats\">Learn more about each post format</a>."));
        }
        if rf_theme::supports::current_theme_supports(ctx, "post-thumbnails", &[]) && rf_models::post_types::post_type_supports(ctx, "post", "thumbnail") {
            let label = rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.labels.get("featured_image").cloned()).unwrap_or_default();
            b += &format!(
                "<li>{}</li>",
                sprintf(
                    &__(ctx, "<strong>%s</strong> &mdash; This allows you to associate an image with your post without inserting it. This is usually useful only if your theme makes use of the image as a post thumbnail on the home page, a custom header, etc."),
                    &[&esc_html(ctx, &label)]
                )
            );
        }
        b += "</ul>";
        tab("publish-box", "Publish Settings", b);
        let d = p(&__(ctx, "<strong>Send Trackbacks</strong> &mdash; Trackbacks are a way to notify legacy blog systems that you&#8217;ve linked to them. Enter the URL(s) you want to send trackbacks. If you link to other WordPress sites they&#8217;ll be notified automatically using pingbacks, and this field is unnecessary."))
            + &p(&__(ctx, "<strong>Discussion</strong> &mdash; You can turn comments and pings on or off, and if there are comments on the post, you can see them here and moderate them."));
        tab("discussion-settings", "Discussion Settings", d);
    } else if post_type == "page" {
        let a = p(&__(ctx, "<strong>Parent</strong> &mdash; You can arrange your pages in hierarchies. For example, you could have an &#8220;About&#8221; page that has &#8220;Life Story&#8221; and &#8220;My Dog&#8221; pages under it. There are no limits to how many levels you can nest pages."))
            + &p(&__(ctx, "<strong>Template</strong> &mdash; Some themes have custom templates you can use for certain pages that might have additional features or custom layouts. If so, you&#8217;ll see them in this dropdown menu."))
            + &p(&__(ctx, "<strong>Order</strong> &mdash; Pages are usually ordered alphabetically, but you can choose your own order by entering a number (1 for first, etc.) in this field."));
        tab("page-attributes", "Page Attributes", a);
    }
}

/// `edit-form-advanced.php` (the caller prints the footer). `action` is post.php's
/// `$action` (`edit`, or empty on post-new.php); `post_new_file` is set by post.php only;
/// `post` is the (for post.php: `edit`-filtered) global `$post`.
pub fn edit_form_advanced(ctx: &Ctx, post: &Post, title: &str, action: &str, post_new_file: Option<&str>, active_post_lock: Option<(i64, u64)>) -> RfResult<()> {
    let post_type = post.post_type.clone();
    if let Some(s) = rf_admin::screen::get_current_screen(ctx) {
        s.borrow_mut().set_block_editor(false);
    }
    if get_user_count(ctx) > 1 {
        add_action(ctx, "admin_footer", "_admin_notice_post_locked", 10, |ctx, _| admin_notice_post_locked(ctx));
    }
    let supports = |f: &str| rf_models::post_types::post_type_supports(ctx, &post_type, f);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "post");
    let mut wp_editor_expand = false;
    let mut content_editor_dfw = false;
    if supports("editor") && !wp_is_mobile(ctx) && apply_filters_bool(ctx, "wp_editor_expand", true, &[json!(post_type)]) {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "editor-expand");
        content_editor_dfw = true;
        wp_editor_expand = rf_admin::usersettings::get_user_setting(ctx, "editor_expand", "on") == "on";
    }
    if wp_is_mobile(ctx) {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery-touch-punch");
    }
    if value_intval(&rf_core::options::get_option(ctx, "page_for_posts")) == post.id as i64 && post.post_content.is_empty() {
        add_action(ctx, "edit_form_after_title", "_wp_posts_page_notice", 10, |ctx, _| {
            wp_admin_notice(ctx, &__(ctx, "You are currently editing the page that shows your latest posts."), &NoticeArgs { kind: "warning".into(), additional_classes: vec!["inline".into()], ..Default::default() });
        });
        rf_models::post_types::remove_post_type_support(ctx, &post_type, "editor");
    }
    let theme_thumbs = |pt: &str| rf_theme::supports::current_theme_supports(ctx, "post-thumbnails", &[json!(pt)]);
    let mut thumbnail_support = theme_thumbs(&post_type) && supports("thumbnail");
    if !thumbnail_support && post_type == "attachment" && !post.post_mime_type.is_empty() {
        for kind in ["audio", "video"] {
            if rf_models::attachments::wp_attachment_is(ctx, kind, post.id)? {
                let sub = format!("attachment:{kind}");
                thumbnail_support = rf_models::post_types::post_type_supports(ctx, &sub, "thumbnail") || theme_thumbs(&sub);
                break;
            }
        }
    }
    if thumbnail_support {
        add_thickbox(ctx);
        rf_media::js::wp_enqueue_media(ctx, Some(post.id))?;
    }
    add_action(ctx, "admin_footer", "_local_storage_notice", 10, |ctx, _| local_storage_notice(ctx));

    let pto = rf_models::post_types::get_post_type_object(ctx, &post_type).cloned();
    let viewable = pto.as_ref().is_some_and(|p| rf_models::post_types::is_post_type_object_viewable(ctx, p));
    let messages = apply_filters(ctx, "post_updated_messages", updated_messages(ctx, post, viewable), &[]);
    let mut message: Option<Value> = None;
    if let Some(m) = get(ctx, "message") {
        let n = rf_core::php::absint(&json!(m));
        message = match message_at(messages.get(&post_type), n) {
            Some(v) => Some(v),
            None if messages.get(&post_type).is_none() => message_at(messages.get("post"), n),
            None => None,
        };
    }

    let mut post = post.clone();
    let mut notice: Option<String> = None;
    let mut form_extra = String::new();
    if post.post_status == "auto-draft" {
        if action == "edit" {
            post.post_title.clear();
        }
        form_extra.push_str("<input type='hidden' id='auto_draft' name='auto_draft' value='1' />");
    } else if let Some(autosave) = rf_models::revisions::wp_get_post_autosave(ctx, post.id, 0)? {
        let ts = |d: &str| rf_l10n::mysql2date(ctx, "U", d, false).map(|s| rf_core::php::intval(&s)).unwrap_or(0);
        if ts(&autosave.post_modified_gmt) > ts(&post.post_modified_gmt) {
            let pv = post.to_value();
            let av = autosave.to_value();
            for field in rf_models::revisions::_wp_post_revision_fields(ctx, &pv).keys() {
                if rf_models::revisions::normalize_whitespace(&vs(av.get(field))) != rf_models::revisions::normalize_whitespace(&vs(pv.get(field))) {
                    notice = Some(sprintf(
                        &__(ctx, "There is an autosave of this post that is more recent than the version below. <a href=\"%s\">View the autosave</a>"),
                        &[&get_edit_post_link(ctx, autosave.id, "display").unwrap_or_default()],
                    ));
                    break;
                }
            }
            if notice.is_none() {
                rf_models::revisions::wp_delete_post_revision(ctx, autosave.id)?;
            }
        }
    }
    form_extra.push_str(&format!("<input type='hidden' id='post_ID' name='post_ID' value='{}' />", post.id));
    {
        let st = ctx.st::<ClassicState>();
        let mut st = st.borrow_mut();
        st.action = action.to_string();
        st.post = Some(post.clone());
    }
    rf_query::state::set_global_post(ctx, Some(post.clone()));
    crate::post_screen::register_and_do_post_meta_boxes(ctx, &post)?;
    rf_admin::screen::add_screen_option(ctx, "layout_columns", json!({"max": 2, "default": 2}));
    add_help(ctx, &post_type);

    let pv = post.to_value();
    admin_header(ctx)?;
    e(ctx, "\n<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">\n");
    e(ctx, &esc_html(ctx, title));
    e(ctx, "</h1>\n\n");
    if let (Some(file), Some(pto)) = (post_new_file, &pto)
        && can(ctx, pto.cap.get("create_posts").map(String::as_str).unwrap_or("create_posts"))
    {
        e(ctx, &format!(
            " <a href=\"{}\" class=\"page-title-action\">{}</a>",
            esc_url(ctx, &admin_url(ctx, file)),
            esc_html(ctx, pto.labels.get("add_new_item").map(String::as_str).unwrap_or(""))
        ));
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    if let Some(n) = &notice {
        wp_admin_notice(ctx, &format!("<p id=\"has-newer-autosave\">{n}</p>"), &NoticeArgs { kind: "warning".into(), id: "notice".into(), paragraph_wrap: false, ..Default::default() });
    }
    if let Some(m) = message.filter(truthy) {
        wp_admin_notice(ctx, &to_php_string(&m), &NoticeArgs { kind: "success".into(), dismissible: true, id: "message".into(), additional_classes: vec!["updated".into()], ..Default::default() });
    }
    let lost = format!(
        "<span class=\"spinner\"></span> {} <span class=\"hide-if-no-sessionstorage\">{}</span>",
        __(ctx, "<strong>Connection lost.</strong> Saving has been disabled until you are reconnected."),
        __(ctx, "This post is being backed up in your browser, just in case.")
    );
    wp_admin_notice(ctx, &lost, &NoticeArgs { id: "lost-connection-notice".into(), additional_classes: vec!["error".into(), "hidden".into()], ..Default::default() });
    e(ctx, "<form name=\"post\" action=\"post.php\" method=\"post\" id=\"post\"\n");
    do_action(ctx, "post_edit_form_tag", std::slice::from_ref(&pv));
    let referer = rf_auth::nonces::wp_get_referer(ctx);
    e(ctx, ">\n");
    e(ctx, &wp_nonce_field(ctx, &format!("update-post_{}", post.id), "_wpnonce", true));
    e(ctx, "<input type=\"hidden\" id=\"user-id\" name=\"user_ID\" value=\"");
    e(ctx, &current_user_id(ctx).to_string());
    e(ctx, "\" />\n<input type=\"hidden\" id=\"hiddenaction\" name=\"action\" value=\"editpost\" />\n<input type=\"hidden\" id=\"originalaction\" name=\"originalaction\" value=\"editpost\" />\n<input type=\"hidden\" id=\"post_author\" name=\"post_author\" value=\"");
    e(ctx, &esc_attr(ctx, &post.post_author.to_string()));
    e(ctx, "\" />\n<input type=\"hidden\" id=\"post_type\" name=\"post_type\" value=\"");
    e(ctx, &esc_attr(ctx, &post_type));
    e(ctx, "\" />\n<input type=\"hidden\" id=\"original_post_status\" name=\"original_post_status\" value=\"");
    e(ctx, &esc_attr(ctx, &post.post_status));
    e(ctx, "\" />\n<input type=\"hidden\" id=\"referredby\" name=\"referredby\" value=\"");
    e(ctx, &referer.map(|r| esc_url(ctx, &r)).unwrap_or_default());
    e(ctx, "\" />\n");
    if let Some((t, u)) = active_post_lock {
        e(ctx, "<input type=\"hidden\" id=\"active_post_lock\" value=\"");
        e(ctx, &esc_attr(ctx, &format!("{t}:{u}")));
        e(ctx, "\" />\n\t");
    }
    let status = rf_models::posts::get_post_status(ctx, post.id).ok().flatten().unwrap_or_default();
    if status != "draft" {
        e(ctx, &rf_auth::nonces::wp_original_referer_field(ctx, "previous"));
    }
    e(ctx, &form_extra);
    e(ctx, &wp_nonce_field(ctx, "meta-box-order", "meta-box-order-nonce", false));
    e(ctx, &wp_nonce_field(ctx, "closedpostboxes", "closedpostboxesnonce", false));
    e(ctx, "\n");
    do_action(ctx, "edit_form_top", std::slice::from_ref(&pv));
    let columns = rf_admin::screen::get_current_screen(ctx).map(|s| s.borrow().get_columns()).unwrap_or(0);
    e(ctx, "\n<div id=\"poststuff\">\n<div id=\"post-body\" class=\"metabox-holder columns-");
    e(ctx, if columns == 1 { "1" } else { "2" });
    e(ctx, "\">\n<div id=\"post-body-content\">\n\n");
    if supports("title") {
        e(ctx, "<div id=\"titlediv\">\n<div id=\"titlewrap\">\n\t");
        let placeholder = apply_filters_str(ctx, "enter_title_here", __(ctx, "Add title"), std::slice::from_ref(&pv));
        e(ctx, "\t<label class=\"screen-reader-text\" id=\"title-prompt-text\" for=\"title\">");
        e(ctx, &placeholder);
        e(ctx, "</label>\n\t<input type=\"text\" name=\"post_title\" size=\"30\" value=\"");
        e(ctx, &esc_attr(ctx, &post.post_title));
        e(ctx, "\" id=\"title\" spellcheck=\"true\" autocomplete=\"off\" />\n\t");
        if supports("editor") {
            e(ctx, "\t\t<a href=\"#content\" class=\"button-secondary screen-reader-text skiplink\" onclick=\"if (tinymce) { tinymce.execCommand( 'mceFocus', false, 'content' ); }\">");
            e(ctx, &esc_html__(ctx, "Skip to Editor"));
            e(ctx, "</a>\n\t\t");
        }
        e(ctx, "</div>\n\t");
        do_action(ctx, "edit_form_before_permalink", std::slice::from_ref(&pv));
        e(ctx, "<div class=\"inside\">\n\t");
        if let Some(pto) = pto.as_ref().filter(|_| viewable) {
            let mut html = if pto.public { crate::post_screen::get_sample_permalink_html(ctx, post.id, None, None)? } else { String::new() };
            if has_filter(ctx, "pre_get_shortlink") || has_filter(ctx, "get_shortlink") {
                let shortlink = rf_rewrite::links::wp_get_shortlink(ctx, post.id, "post", true);
                let permalink = get_permalink(ctx, post.id);
                if !shortlink.is_empty() && shortlink != permalink && rf_core::links::home_url(ctx, &format!("?page_id={}", post.id)) != permalink {
                    html.push_str(&format!(
                        "<input id=\"shortlink\" type=\"hidden\" value=\"{}\" /><button type=\"button\" class=\"button button-small\" onclick=\"prompt(&#39;URL:&#39;, jQuery('#shortlink').val());\">{}</button>",
                        esc_attr(ctx, &shortlink),
                        __(ctx, "Get Shortlink")
                    ));
                }
            }
            let publish_cap = pto.cap.get("publish_posts").cloned().unwrap_or_else(|| "publish_posts".into());
            if pto.public && !(status == "pending" && !can(ctx, &publish_cap)) {
                e(ctx, "\t<div id=\"edit-slug-box\" class=\"hide-if-no-js\">\n\t\t\t");
                if !html.is_empty() && post.post_status != "auto-draft" {
                    e(ctx, &html);
                }
                e(ctx, "\t</div>\n\t\t\t");
            }
        }
        e(ctx, "</div>\n\t");
        e(ctx, &wp_nonce_field(ctx, "samplepermalink", "samplepermalinknonce", false));
        e(ctx, "</div><!-- /titlediv -->\n\t");
    }
    do_action(ctx, "edit_form_after_title", std::slice::from_ref(&pv));
    if supports("editor") {
        e(ctx, "<div id=\"postdivrich\" class=\"postarea");
        e(ctx, if wp_editor_expand { " wp-editor-expand" } else { "" });
        e(ctx, "\">\n\n\t");
        rf_admin::editor::wp_editor(
            ctx,
            &post.post_content,
            "content",
            &json!({
                "_content_editor_dfw": content_editor_dfw,
                "drag_drop_upload": true,
                "editor_height": 300,
                "tinymce": {"resize": false, "wp_autoresize_on": wp_editor_expand, "add_unload_trigger": false},
            }),
        );
        e(ctx, "<table id=\"post-status-info\" role=\"presentation\"><tbody><tr>\n\t<td id=\"wp-word-count\" class=\"hide-if-no-js\">\n\t");
        e(ctx, &sprintf(&__(ctx, "Word count: %s"), &["<span class=\"word-count\">0</span>"]));
        e(ctx, "\t</td>\n\t<td class=\"autosave-info\">\n\t<span class=\"autosave-message\">&nbsp;</span>\n\t");
        if post.post_status != "auto-draft" {
            e(ctx, "<span id=\"last-edit\">");
            let last = rf_models::meta::get_post_meta_str(ctx, post.id, "_edit_last").unwrap_or_default();
            let last_user = rf_models::users::get_userdata(ctx, rf_core::php::intval(&last).max(0) as u64)?;
            let d = |f: &str| rf_l10n::mysql2date(ctx, &__(ctx, f), &post.post_modified, true).unwrap_or_default();
            match last_user {
                Some(u) => e(ctx, &sprintf(&__(ctx, "Last edited by %1$s on %2$s at %3$s"), &[&esc_html(ctx, &u.display_name), &d("F j, Y"), &d("g:i a")])),
                None => e(ctx, &sprintf(&__(ctx, "Last edited on %1$s at %2$s"), &[&d("F j, Y"), &d("g:i a")])),
            }
            e(ctx, "</span>");
        }
        e(ctx, "\t</td>\n\t<td id=\"content-resize-handle\" class=\"hide-if-no-js\"><br /></td>\n</tr></tbody></table>\n\n</div>\n\t");
    }
    do_action(ctx, "edit_form_after_editor", std::slice::from_ref(&pv));
    e(ctx, "</div><!-- /post-body-content -->\n\n<div id=\"postbox-container-1\" class=\"postbox-container\">\n");
    do_action(ctx, if post_type == "page" { "submitpage_box" } else { "submitpost_box" }, std::slice::from_ref(&pv));
    let screen = rf_admin::screen::get_current_screen(ctx);
    rf_admin::template::do_meta_boxes(ctx, screen.as_ref(), "side", &pv);
    e(ctx, "</div>\n<div id=\"postbox-container-2\" class=\"postbox-container\">\n");
    rf_admin::template::do_meta_boxes(ctx, screen.as_ref(), "normal", &pv);
    do_action(ctx, if post_type == "page" { "edit_page_form" } else { "edit_form_advanced" }, std::slice::from_ref(&pv));
    rf_admin::template::do_meta_boxes(ctx, screen.as_ref(), "advanced", &pv);
    e(ctx, "</div>\n");
    do_action(ctx, "dbx_post_sidebar", std::slice::from_ref(&pv));
    e(ctx, "</div><!-- /post-body -->\n<br class=\"clear\" />\n</div><!-- /poststuff -->\n</form>\n</div>\n\n");
    if supports("comments") {
        // wp_comment_reply() creates its own WP_Post_Comments_List_Table (2 columns).
        post_comments_list_table_js_vars(ctx);
        rf_admin::comments_screen::wp_comment_reply(ctx, "1", false, "single", true, 2);
    }
    e(ctx, "\n");
    if !wp_is_mobile(ctx) && supports("title") && post.post_title.is_empty() {
        e(ctx, "<script>\ntry{document.post.title.focus();}catch(e){}\n</script>\n");
    }
    Ok(())
}

/// `_local_storage_notice()`.
pub fn local_storage_notice(ctx: &Ctx) {
    let mut m = String::from("<p class=\"local-restore\">");
    m.push_str(&__(ctx, "The backup of this post in your browser is different from the version below."));
    m.push_str(&format!("<button type=\"button\" class=\"button restore-backup\">{}</button></p>", __(ctx, "Restore the backup")));
    m.push_str("<p class=\"help\">");
    m.push_str(&__(ctx, "This will replace the current editor content with the last backup version. You can use undo and redo in the editor to get the old content back or to return to the restored version."));
    m.push_str("</p>");
    wp_admin_notice(ctx, &m, &NoticeArgs { id: "local-storage-notice".into(), additional_classes: vec!["hidden".into()], dismissible: true, paragraph_wrap: false, ..Default::default() });
}

/// `_admin_notice_post_locked()`.
pub fn admin_notice_post_locked(ctx: &Ctx) {
    let Some(post) = rf_query::state::global_post(ctx) else { return };
    let user = match rf_models::posts::extras::wp_check_post_lock(ctx, post.id).ok().flatten() {
        Some(uid) => rf_models::users::get_userdata(ctx, uid).ok().flatten(),
        None => None,
    };
    let pv = post.to_value();
    if let Some(u) = &user
        && !apply_filters_bool(ctx, "show_post_locked_dialog", true, &[pv.clone(), u.to_value()])
    {
        return;
    }
    let locked = user.is_some();
    let mut sendback = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
    let mut sendback_text = __(ctx, "Go back");
    if !locked || sendback.is_empty() || sendback.contains("post.php") || sendback.contains("post-new.php") {
        sendback = admin_url(ctx, "edit.php");
        if post.post_type != "post" {
            sendback = add_query_arg(&[("post_type", Some(&post.post_type))], &sendback);
        }
        if let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post.post_type) {
            sendback_text = pto.labels.get("all_items").cloned().unwrap_or_default();
        }
    }
    e(ctx, "\t<div id=\"post-lock-dialog\" class=\"notification-dialog-wrap");
    e(ctx, if locked { "" } else { " hidden" });
    e(ctx, "\">\n\t<div class=\"notification-dialog-background\"></div>\n\t<div class=\"notification-dialog\">\n\t");
    if let Some(user) = &user {
        let mut query_args: Vec<(String, String)> = Vec::new();
        if rf_models::post_types::get_post_type_object(ctx, &post.post_type).is_some_and(|p| p.public) && (post.post_status == "publish" || user.id != post.post_author) {
            query_args.push(("preview_id".into(), post.id.to_string()));
            query_args.push(("preview_nonce".into(), wp_create_nonce(ctx, &format!("post_preview_{}", post.id))));
        }
        let refs: Vec<(&str, &str)> = query_args.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let preview_link = rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Id(post.id), &refs, "").unwrap_or_default();
        let uv = user.to_value();
        let over = apply_filters_bool(ctx, "override_post_lock", true, &[pv.clone(), uv.clone()]);
        e(ctx, "\t\t<div class=\"post-locked-message\">\n\t\t<div class=\"post-locked-avatar\">");
        e(ctx, &rf_rewrite::avatar::get_avatar(ctx, &rf_rewrite::avatar::AvatarSubject::Id(user.id), 64, "", "", &json!({})).unwrap_or_default());
        e(ctx, "</div>\n\t\t<p class=\"currently-editing wp-tab-first\" tabindex=\"0\">\n\t\t");
        let fmt = if over { "%s is currently editing this post. Do you want to take over?" } else { "%s is currently editing this post." };
        e(ctx, &sprintf(&__(ctx, fmt), &[&esc_html(ctx, &user.display_name)]));
        e(ctx, "\t\t</p>\n\t\t");
        do_action(ctx, "post_locked_dialog", &[pv.clone(), uv]);
        e(ctx, "\t\t<p>\n\t\t<a class=\"button\" href=\"");
        e(ctx, &esc_url(ctx, &sendback));
        e(ctx, "\">");
        e(ctx, &sendback_text);
        e(ctx, "</a>\n\t\t");
        if !preview_link.is_empty() {
            e(ctx, "\t\t<a class=\"button");
            e(ctx, if over { "" } else { " wp-tab-last" });
            e(ctx, "\" href=\"");
            e(ctx, &esc_url(ctx, &preview_link));
            e(ctx, "\">");
            e(ctx, &esc_html(ctx, &_x(ctx, "Preview", "verb")));
            e(ctx, "</a>\n\t\t\t");
        }
        if over {
            let url = add_query_arg(&[("get-post-lock", Some("1"))], &wp_nonce_url(ctx, &get_edit_post_link(ctx, post.id, "url").unwrap_or_default(), &format!("lock-post_{}", post.id)));
            e(ctx, "\t<a class=\"button button-primary wp-tab-last\" href=\"");
            e(ctx, &esc_url(ctx, &url));
            e(ctx, "\">");
            e(ctx, &__(ctx, "Take over"));
            e(ctx, "</a>\n\t\t\t");
        }
        e(ctx, "\t\t</p>\n\t\t</div>\n\t\t");
    } else {
        e(ctx, "\t\t<div class=\"post-taken-over\">\n\t\t\t<div class=\"post-locked-avatar\"></div>\n\t\t\t<p class=\"wp-tab-first\" tabindex=\"0\">\n\t\t\t<span class=\"currently-editing\"></span><br />\n\t\t\t<span class=\"locked-saving hidden\"><img src=\"");
        e(ctx, &esc_url(ctx, &admin_url(ctx, "images/spinner-2x.gif")));
        e(ctx, "\" width=\"16\" height=\"16\" alt=\"\" /> ");
        e(ctx, &__(ctx, "Saving revision&hellip;"));
        e(ctx, "</span>\n\t\t\t<span class=\"locked-saved hidden\">");
        e(ctx, &__(ctx, "Your latest changes were saved as a revision."));
        e(ctx, "</span>\n\t\t\t</p>\n\t\t\t");
        do_action(ctx, "post_lock_lost_dialog", std::slice::from_ref(&pv));
        e(ctx, "\t\t\t<p><a class=\"button button-primary wp-tab-last\" href=\"");
        e(ctx, &esc_url(ctx, &sendback));
        e(ctx, "\">");
        e(ctx, &sendback_text);
        e(ctx, "</a></p>\n\t\t</div>\n\t\t");
    }
    e(ctx, "\t</div>\n\t</div>\n\t");
}

/// `edit_form_image_editor( $post )`.
pub fn edit_form_image_editor(ctx: &Ctx, post: &Post) -> RfResult<()> {
    let open = get_isset(ctx, "image-editor");
    let attachment_id = post.id;
    let thumb_url = if attachment_id != 0 {
        rf_models::attachments::wp_get_attachment_image_src_icon(ctx, attachment_id, &rf_models::attachments::ImageSize::Dims(900, 450), true)?
    } else {
        None
    };
    let alt_text = rf_models::meta::get_post_meta_str(ctx, post.id, "_wp_attachment_image_alt").unwrap_or_default();
    let att_url = rf_models::attachments::wp_get_attachment_url(ctx, post.id)?.unwrap_or_default();
    let thumb_src = |t: &Option<rf_models::attachments::ImageSrc>| rf_core::links::set_url_scheme(ctx, &t.as_ref().map(|t| t.0.clone()).unwrap_or_default(), None);
    e(ctx, "\t<div class=\"wp_attachment_holder wp-clearfix\">\n\t");
    if rf_models::attachments::wp_attachment_is_image(ctx, post.id)? {
        let mut button = String::new();
        let mut args = Map::new();
        args.insert("mime_type".into(), json!(post.post_mime_type));
        if rf_media::editor::wp_image_editor_supports(ctx, &args) {
            let nonce = wp_create_nonce(ctx, &format!("image_editor-{}", post.id));
            button = format!(
                "<input type='button' id='imgedit-open-btn-{id}' onclick='imageEdit.open( {id}, \"{nonce}\" )' class='button' value='{}' /> <span class='spinner'></span>",
                esc_attr__(ctx, "Edit Image"),
                id = post.id
            );
        }
        let (open_style, not_open_style) = if open { (" style=\"display:none\"", "") } else { ("", " style=\"display:none\"") };
        e(ctx, &format!("\t\t<div class=\"imgedit-response\" id=\"imgedit-response-{attachment_id}\"></div>\n\n\t\t<div{open_style} class=\"wp_attachment_image wp-clearfix\" id=\"media-head-{attachment_id}\">\n\t\t\t<p id=\"thumbnail-head-{attachment_id}\"><img class=\"thumbnail\" src=\""));
        e(ctx, &thumb_src(&thumb_url));
        e(ctx, "\" style=\"max-width:100%\" alt=\"\" /></p>\n\t\t\t<p>");
        e(ctx, &button);
        e(ctx, &format!("</p>\n\t\t</div>\n\t\t<div{not_open_style} class=\"image-editor\" id=\"image-editor-{attachment_id}\">\n\t\t"));
        // `if ( $open ) { wp_image_editor( $attachment_id ); }`: the inline image editor
        // (wp-admin/includes/image-edit.php) is not ported; `?image-editor` renders it empty.
        e(ctx, "\t\t</div>\n\t\t");
    } else if attachment_id != 0 && rf_models::attachments::wp_attachment_is(ctx, "audio", attachment_id)? {
        rf_media::admin_image::wp_maybe_generate_attachment_metadata(ctx, attachment_id)?;
        let mut a = rf_formatting::shortcodes::ShortcodeAttrs::new();
        a.insert("src", att_url.clone());
        e(ctx, &rf_media::shortcodes::wp_audio_shortcode(ctx, &a, "")?.unwrap_or_default());
    } else if attachment_id != 0 && rf_models::attachments::wp_attachment_is(ctx, "video", attachment_id)? {
        rf_media::admin_image::wp_maybe_generate_attachment_metadata(ctx, attachment_id)?;
        let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, attachment_id, false)?.unwrap_or_default();
        let mw = meta.get("width").map(value_intval).unwrap_or(0);
        let mh = meta.get("height").map(value_intval).unwrap_or(0);
        let w = if mw != 0 { mw.min(640) } else { 0 };
        let mut h = mh;
        if h != 0 && w < mw {
            h = ((mh * w) as f64 / mw as f64).round() as i64;
        }
        let mut a = rf_formatting::shortcodes::ShortcodeAttrs::new();
        a.insert("src", att_url.clone());
        if w != 0 && h != 0 {
            a.insert("width", w.to_string());
            a.insert("height", h.to_string());
        }
        if let Some(tid) = rf_models::attachments::get_post_thumbnail_id(ctx, attachment_id)?.filter(|t| *t != 0) {
            a.insert("poster", rf_models::attachments::wp_get_attachment_url(ctx, tid.max(0) as u64)?.unwrap_or_default());
        }
        e(ctx, &rf_media::shortcodes::wp_video_shortcode(ctx, &a, "")?.unwrap_or_default());
    } else if thumb_url.is_some() {
        e(ctx, &format!("\t\t<div class=\"wp_attachment_image wp-clearfix\" id=\"media-head-{attachment_id}\">\n\t\t\t<p id=\"thumbnail-head-{attachment_id}\">\n\t\t\t\t<img class=\"thumbnail\" src=\""));
        e(ctx, &thumb_src(&thumb_url));
        e(ctx, "\" style=\"max-width:100%\" alt=\"\" />\n\t\t\t</p>\n\t\t</div>\n\t\t");
    } else {
        do_action(ctx, "wp_edit_form_attachment_display", &[post.to_value()]);
    }
    e(ctx, "\t</div>\n\t<div class=\"wp_attachment_details edit-form-section\">\n\t");
    if post.post_mime_type.starts_with("image") {
        e(ctx, "\t\t<p class=\"attachment-alt-text\">\n\t\t\t<label for=\"attachment_alt\"><strong>");
        e(ctx, &__(ctx, "Alternative Text"));
        e(ctx, "</strong></label><br />\n\t\t\t<textarea class=\"widefat\" name=\"_wp_attachment_image_alt\" id=\"attachment_alt\" aria-describedby=\"alt-text-description\">");
        e(ctx, &esc_attr(ctx, &alt_text));
        e(ctx, "</textarea>\n\t\t</p>\n\t\t<p class=\"attachment-alt-text-description\" id=\"alt-text-description\">\n\t\t");
        e(ctx, &sprintf(
            &__(ctx, "<a href=\"%1$s\" %2$s>Learn how to describe the purpose of the image%3$s</a>. Leave empty if the image is purely decorative."),
            &[
                &esc_url(ctx, &__(ctx, "https://www.w3.org/WAI/tutorials/images/decision-tree/")),
                "target=\"_blank\"",
                &sprintf("<span class=\"screen-reader-text\"> %s</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span>", &[&__(ctx, "(opens in a new tab)")]),
            ],
        ));
        e(ctx, "\t\t</p>\n\t");
    }
    e(ctx, "\n\t\t<p>\n\t\t\t<label for=\"attachment_caption\"><strong>\n\t\t\t\t");
    if rf_models::attachments::wp_attachment_is(ctx, "image", post.id)? {
        e(ctx, &esc_html__(ctx, "Image Caption"));
    } else {
        e(ctx, &esc_html__(ctx, "Short Description"));
    }
    e(ctx, "\t\t\t</strong></label><br />\n\t\t\t<textarea class=\"widefat\" name=\"excerpt\" id=\"attachment_caption\">");
    e(ctx, &post.post_excerpt);
    e(ctx, "</textarea>\n\t\t</p>\n\n\t");
    let tinymce = apply_filters(ctx, "activate_tinymce_for_media_description", json!(false), &[]);
    e(ctx, "\n\t<label for=\"attachment_content\" class=\"attachment-content-description\"><strong>");
    e(ctx, &__(ctx, "Description"));
    e(ctx, "</strong>\n\t");
    if post.post_mime_type.starts_with("audio/") || post.post_mime_type.starts_with("video/") {
        e(ctx, &format!(": {}", __(ctx, "Displayed on attachment pages.")));
    }
    e(ctx, "\t</label>\n\t");
    rf_admin::editor::wp_editor(
        ctx,
        &rf_formatting::escape::format_to_edit(ctx, &post.post_content, false),
        "attachment_content",
        &json!({
            "textarea_name": "content",
            "textarea_rows": 5,
            "media_buttons": false,
            "tinymce": tinymce,
            "quicktags": {"buttons": "strong,em,link,block,del,ins,img,ul,ol,li,code,close"},
        }),
    );
    e(ctx, "\n\t</div>\n\t");
    let extras = rf_media::js::get_compat_media_markup(ctx, post.id, &json!({}))?;
    e(ctx, &vs(extras.get("item")));
    e(ctx, "<input type=\"hidden\" id=\"image-edit-context\" value=\"edit-attachment\" />\n");
    Ok(())
}

/// `attachment_submitbox_metadata()`.
pub fn attachment_submitbox_metadata(ctx: &Ctx) -> RfResult<()> {
    let Some(post) = rf_query::state::global_post(ctx) else { return Ok(()) };
    let attachment_id = post.id;
    let file = rf_models::attachments::get_attached_file(ctx, attachment_id, false)?.unwrap_or_default();
    let filename = esc_html(ctx, &rf_formatting::url::wp_basename(&file, ""));
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, attachment_id, false)?.unwrap_or_default();
    let mut media_dims = String::new();
    if let (Some(w), Some(h)) = (meta.get("width").filter(|v| !v.is_null()), meta.get("height").filter(|v| !v.is_null())) {
        media_dims.push_str(&format!("<span id='media-dims-{attachment_id}'>{}</span>", sprintf(&__(ctx, "%1$s by %2$s pixels"), &[&to_php_string(w), &to_php_string(h)])));
    }
    let media_dims = apply_filters_str(ctx, "media_meta", media_dims, &[post.to_value()]);
    let att_url = rf_models::attachments::wp_get_attachment_url(ctx, attachment_id)?.unwrap_or_default();
    let author = rf_models::users::get_userdata(ctx, post.post_author)?;
    let (uploaded_by_name, uploaded_by_link) = match &author {
        Some(a) => {
            let name = if a.display_name.is_empty() { to_php_string(&rf_models::users::get_user_meta_single(ctx, a.id, "nickname")) } else { a.display_name.clone() };
            (name, rf_rewrite::links::get_edit_user_link(ctx, a.id))
        }
        None => (__(ctx, "(no author)"), String::new()),
    };
    e(ctx, "\t<div class=\"misc-pub-section misc-pub-uploadedby word-wrap-break-word\">\n\t\t");
    if !uploaded_by_link.is_empty() {
        e(ctx, &format!("\t\t\t{} <a href=\"{uploaded_by_link}\"><strong>{uploaded_by_name}</strong></a>\n\t\t", __(ctx, "Uploaded by:")));
    } else {
        e(ctx, &format!("\t\t\t{} <strong>{uploaded_by_name}</strong>\n\t\t", __(ctx, "Uploaded by:")));
    }
    e(ctx, "\t</div>\n\n\t");
    if post.post_parent != 0
        && let Some(parent) = get_post(ctx, post.post_parent)
        && can_id(ctx, "read_post", parent.id)
    {
        let t = if parent.post_title.is_empty() { __(ctx, "(no title)") } else { parent.post_title.clone() };
        let link = get_edit_post_link(ctx, post.post_parent, "raw").unwrap_or_default();
        e(ctx, "\t\t\t<div class=\"misc-pub-section misc-pub-uploadedto\">\n\t\t\t\t");
        if !link.is_empty() {
            e(ctx, &format!("\t\t\t\t\t{} <a href=\"{link}\"><strong>{t}</strong></a>\n\t\t\t\t", __(ctx, "Uploaded to:")));
        } else {
            e(ctx, &format!("\t\t\t\t\t{} <strong>{t}</strong>\n\t\t\t\t", __(ctx, "Uploaded to:")));
        }
        e(ctx, "\t\t\t</div>\n\t\t\t");
    }
    e(ctx, "\n\t<div class=\"misc-pub-section misc-pub-attachment\">\n\t\t<label for=\"attachment_url\">");
    e(ctx, &__(ctx, "File URL:"));
    e(ctx, "</label>\n\t\t<input type=\"text\" class=\"widefat urlfield ltr\" readonly=\"readonly\" name=\"attachment_url\" id=\"attachment_url\" value=\"");
    e(ctx, &esc_attr(ctx, &att_url));
    e(ctx, "\" />\n\t\t<span class=\"copy-to-clipboard-container\">\n\t\t\t<button type=\"button\" class=\"button copy-attachment-url edit-media\" data-clipboard-target=\"#attachment_url\">");
    e(ctx, &__(ctx, "Copy URL to clipboard"));
    e(ctx, "</button>\n\t\t\t<span class=\"success hidden\" aria-hidden=\"true\">");
    e(ctx, &__(ctx, "Copied!"));
    e(ctx, "</span>\n\t\t</span>\n\t</div>\n\t<div class=\"misc-pub-section misc-pub-download\">\n\t\t<a href=\"");
    e(ctx, &esc_url(ctx, &att_url));
    e(ctx, "\" download>");
    e(ctx, &__(ctx, "Download file"));
    e(ctx, "</a>\n\t</div>\n\t<div class=\"misc-pub-section misc-pub-filename\">\n\t\t");
    e(ctx, &__(ctx, "File name:"));
    e(ctx, " <strong>");
    e(ctx, &filename);
    e(ctx, "</strong>\n\t</div>\n\t<div class=\"misc-pub-section misc-pub-filetype\">\n\t\t");
    e(ctx, &__(ctx, "File type:"));
    e(ctx, "\t\t<strong>\n\t\t");
    let ext = regex::Regex::new(r"^.*?\.(\w+)$").expect("regex").captures(&file).map(|c| c[1].to_string());
    match ext {
        Some(ext) => {
            e(ctx, &esc_html(ctx, &ext.to_uppercase()));
            let mime_type = post.post_mime_type.split('/').next().unwrap_or_default();
            let meta_mime = vs(meta.get("mime_type"));
            if mime_type != "image" && !meta_mime.is_empty() && meta_mime != "0" && format!("{mime_type}/{}", ext.to_lowercase()) != meta_mime {
                e(ctx, &format!(" ({meta_mime})"));
            }
        }
        None => e(ctx, &post.post_mime_type.replace("image/", "").to_uppercase()),
    }
    e(ctx, "\t\t</strong>\n\t</div>\n\n\t");
    let mut file_size = 0i64;
    if let Some(fs) = meta.get("filesize").filter(|v| rf_core::php::is_numeric(&to_php_string(v))) {
        file_size = value_intval(fs).max(0);
    }
    if file_size == 0 && !file.is_empty() && std::fs::metadata(&file).is_ok() {
        file_size = rf_media::upload::wp_filesize(ctx, &file);
    }
    if file_size != 0 {
        e(ctx, "\t\t<div class=\"misc-pub-section misc-pub-filesize\">\n\t\t\t");
        e(ctx, &__(ctx, "File size:"));
        e(ctx, " <strong>");
        e(ctx, &rf_l10n::size_format(ctx, file_size as f64, 0).unwrap_or_default());
        e(ctx, "</strong>\n\t\t</div>\n\t\t");
    }
    if post.post_mime_type.starts_with("audio/") || post.post_mime_type.starts_with("video/") {
        let fields = json!({"length_formatted": __(ctx, "Length:"), "bitrate": __(ctx, "Bitrate:")});
        let fields = apply_filters(ctx, "media_submitbox_misc_sections", fields, &[post.to_value()]);
        for (key, label) in fields.as_object().cloned().unwrap_or_default() {
            let Some(v) = meta.get(&key).filter(|v| truthy(v)) else { continue };
            e(ctx, &format!("\t\t\t<div class=\"misc-pub-section misc-pub-mime-meta misc-pub-{}\">\n\t\t\t\t", rf_formatting::sanitize::sanitize_html_class(ctx, &key, "")));
            e(ctx, &to_php_string(&label));
            e(ctx, "\t\t\t\t<strong>\n\t\t\t\t");
            match key.as_str() {
                "bitrate" => {
                    let b = rf_core::php::floatval(&to_php_string(v));
                    e(ctx, &format!("{}kb/s", rf_core::php::float_to_string((b / 1000.0).round())));
                    let mode = vs(meta.get("bitrate_mode"));
                    if !mode.is_empty() && mode != "0" {
                        e(ctx, &format!(" {}", esc_html(ctx, &mode).to_uppercase()));
                    }
                }
                "length_formatted" => e(ctx, &rf_l10n::human_readable_duration(ctx, &to_php_string(v)).unwrap_or_default()),
                _ => e(ctx, &esc_html(ctx, &to_php_string(v))),
            }
            e(ctx, "\t\t\t\t</strong>\n\t\t\t</div>\n\t\t\t");
        }
        let fields = json!({"dataformat": __(ctx, "Audio Format:"), "codec": __(ctx, "Audio Codec:")});
        let fields = apply_filters(ctx, "audio_submitbox_misc_sections", fields, &[post.to_value()]);
        for (key, label) in fields.as_object().cloned().unwrap_or_default() {
            let Some(v) = meta.get("audio").and_then(|a| a.get(&key)).filter(|v| truthy(v)) else { continue };
            e(ctx, &format!("\t\t\t<div class=\"misc-pub-section misc-pub-audio misc-pub-{}\">\n\t\t\t\t", rf_formatting::sanitize::sanitize_html_class(ctx, &key, "")));
            e(ctx, &to_php_string(&label));
            e(ctx, " <strong>");
            e(ctx, &esc_html(ctx, &to_php_string(v)));
            e(ctx, "</strong>\n\t\t\t</div>\n\t\t\t");
        }
    }
    if !media_dims.is_empty() {
        e(ctx, "\t\t<div class=\"misc-pub-section misc-pub-dimensions\">\n\t\t\t");
        e(ctx, &__(ctx, "Dimensions:"));
        e(ctx, " <strong>");
        e(ctx, &media_dims);
        e(ctx, "</strong>\n\t\t</div>\n\t\t");
    }
    if meta.get("original_image").is_some_and(truthy) {
        e(ctx, "\t\t<div class=\"misc-pub-section misc-pub-original-image word-wrap-break-word\">\n\t\t\t");
        e(ctx, &__(ctx, "Original image:"));
        e(ctx, "\t\t\t<a href=\"");
        e(ctx, &esc_url(ctx, &rf_media::admin_image::wp_get_original_image_url(ctx, attachment_id)?.unwrap_or_default()));
        e(ctx, "\">\n\t\t\t\t<strong>");
        e(ctx, &esc_html(ctx, &rf_formatting::url::wp_basename(&rf_media::admin_image::wp_get_original_image_path(ctx, attachment_id, false)?.unwrap_or_default(), "")));
        e(ctx, "</strong>\n\t\t\t</a>\n\t\t</div>\n\t\t");
    }
    Ok(())
}
