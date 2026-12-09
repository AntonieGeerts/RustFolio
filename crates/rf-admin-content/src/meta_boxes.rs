//! The core post meta boxes (`wp-admin/includes/meta-boxes.php`) and the template helpers
//! they use: `post_submit_meta_box()`, `attachment_submit_meta_box()`,
//! `post_format_meta_box()`, `post_tags_meta_box()`, `post_categories_meta_box()`
//! (+ `wp_popular_terms_checklist()`), `post_excerpt_meta_box()`,
//! `post_trackback_meta_box()`, `post_custom_meta_box()` (+ `list_meta()`,
//! `_list_meta_row()`, `meta_form()`), `post_comment_status_meta_box()`,
//! `post_comment_meta_box()` (the `WP_Post_Comments_List_Table` shell),
//! `post_slug_meta_box()`, `post_author_meta_box()`, `post_revisions_meta_box()`,
//! `page_attributes_meta_box()`, `post_thumbnail_meta_box()` and
//! `attachment_id3_data_meta_box()`.
//!
//! The callbacks receive the post the screen passed to `do_meta_boxes()` (the `edit`
//! filtered `$post` on the classic screen).

use crate::util::*;
use rf_admin::template::{MetaBox, MetaBoxCallback, NoticeArgs, get_submit_button_attrs, submit_button, wp_admin_notice};
use rf_core::hooks::{add_action, apply_filters, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Map, Value, json};
use rf_models::types::Post;
use std::sync::Arc;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// Per-request state of the classic screen used by the boxes: `$action` (for
/// `touch_time()`), and the `edit`-filtered post the screen renders.
#[derive(Default, Clone)]
pub struct ClassicState {
    /// `$action` of post.php (`edit`) / post-new.php (empty).
    pub action: String,
    /// The post passed to the meta boxes (sanitized for `edit`).
    pub post: Option<Post>,
}

/// The post a meta box was called with: the screen's (edit-filtered) post when it is the
/// same object, else the raw post.
fn post_of(ctx: &Ctx, v: &Value) -> Option<Post> {
    let id = value_intval(v.get("ID").unwrap_or(&Value::Null)).max(0) as u64;
    if let Some(p) = ctx.st::<ClassicState>().borrow().post.clone()
        && p.id == id
    {
        return Some(p);
    }
    if id == 0 {
        return serde_json::from_value::<Post>(v.clone()).ok();
    }
    get_post(ctx, id)
}

/// The callback of a core meta box id (`None` = unknown id).
pub fn meta_box_callback(id: &str) -> Option<MetaBoxCallback> {
    let cb: fn(&Ctx, &Post, &MetaBox) = match id {
        "submitdiv" => submit_meta_box,
        "formatdiv" => post_format_meta_box,
        "categorydiv" => post_categories_meta_box,
        "tagsdiv" => post_tags_meta_box,
        "pageparentdiv" => |ctx, p, _| page_attributes_meta_box(ctx, p),
        "postimagediv" => |ctx, p, _| post_thumbnail_meta_box(ctx, p),
        "postexcerpt" => |ctx, p, _| post_excerpt_meta_box(ctx, p),
        "trackbacksdiv" => |ctx, p, _| post_trackback_meta_box(ctx, p),
        "postcustom" => |ctx, p, _| post_custom_meta_box(ctx, p),
        "commentstatusdiv" => |ctx, p, _| post_comment_status_meta_box(ctx, p),
        "commentsdiv" => |ctx, p, _| post_comment_meta_box(ctx, p),
        "slugdiv" => |ctx, p, _| post_slug_meta_box(ctx, p),
        "authordiv" => |ctx, p, _| post_author_meta_box(ctx, p),
        "revisionsdiv" => |ctx, p, _| post_revisions_meta_box(ctx, p),
        "attachment-id3" => |ctx, p, _| attachment_id3_data_meta_box(ctx, p),
        _ => return None,
    };
    Some(Arc::new(move |ctx: &Ctx, v: &Value, b: &MetaBox| {
        if let Some(p) = post_of(ctx, v) {
            cb(ctx, &p, b);
        }
    }))
}

fn submit_meta_box(ctx: &Ctx, post: &Post, b: &MetaBox) {
    if post.post_type == "attachment" {
        attachment_submit_meta_box(ctx, post);
    } else {
        post_submit_meta_box(ctx, post, b);
    }
}

/// PHP `strtotime()` of a `Y-m-d H:i:s` string (UTC).
pub fn strtotime_mysql(s: &str) -> Option<i64> {
    let (d, t) = s.split_once(' ').unwrap_or((s, "00:00:00"));
    let mut dp = d.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (dp.next()??, dp.next()??, dp.next()??);
    let mut tp = t.split(':').map(|x| x.parse::<i64>().ok());
    let (hh, mm, ss) = (tp.next().flatten().unwrap_or(0), tp.next().flatten().unwrap_or(0), tp.next().flatten().unwrap_or(0));
    if y <= 0 {
        return None;
    }
    let (yy, mo) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mo + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

/// `sprintf( __( '%1$s at %2$s' ), date_i18n( 'M j, Y', strtotime( $d ) ), date_i18n( 'H:i', ... ) )`.
pub fn publish_box_date(ctx: &Ctx, date: &str) -> String {
    let ts = strtotime_mysql(date);
    sprintf(
        &__(ctx, "%1$s at %2$s"),
        &[
            &rf_l10n::date_i18n(ctx, &_x(ctx, "M j, Y", "publish box date format"), ts, false),
            &rf_l10n::date_i18n(ctx, &_x(ctx, "H:i", "publish box time format"), ts, false),
        ],
    )
}

fn empty_trash_days_on(ctx: &Ctx) -> bool {
    empty_trash_days(ctx) != 0
}

fn media_trash(ctx: &Ctx) -> bool {
    ctx.constant("MEDIA_TRASH").is_some_and(|v| truthy(&v))
}

/// `post_submit_meta_box( $post, $args )`.
pub fn post_submit_meta_box(ctx: &Ctx, post: &Post, b: &MetaBox) {
    let action = ctx.st::<ClassicState>().borrow().action.clone();
    let post_id = post.id;
    let post_type = post.post_type.clone();
    let pto = rf_models::post_types::get_post_type_object(ctx, &post_type).cloned();
    let pcap = |c: &str| pto.as_ref().and_then(|p| p.cap.get(c).cloned()).unwrap_or_else(|| c.to_string());
    let can_publish = can(ctx, &pcap("publish_posts"));
    let status = post.post_status.as_str();
    e(ctx, "<div class=\"submitbox\" id=\"submitpost\">\n\n<div id=\"minor-publishing\">\n\n\t");
    e(ctx, "\t<div style=\"display:none;\">\n\t\t");
    submit_button(ctx, &__(ctx, "Save"), "", "save", true, None);
    e(ctx, "\t</div>\n\n\t<div id=\"minor-publishing-actions\">\n\t\t<div id=\"save-action\">\n\t\t\t");
    if !["publish", "future", "pending"].contains(&status) {
        let private_style = if status == "private" { "style=\"display:none\"" } else { "" };
        e(ctx, "\t\t\t\t<input ");
        e(ctx, private_style);
        e(ctx, " type=\"submit\" name=\"save\" id=\"save-post\" value=\"");
        e(ctx, &esc_attr__(ctx, "Save Draft"));
        e(ctx, "\" class=\"button\" />\n\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t");
    } else if status == "pending" && can_publish {
        e(ctx, "\t\t\t\t<input type=\"submit\" name=\"save\" id=\"save-post\" value=\"");
        e(ctx, &esc_attr__(ctx, "Save as Pending"));
        e(ctx, "\" class=\"button\" />\n\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t");
    }
    e(ctx, "\t\t</div>\n\n\t\t");
    if pto.as_ref().is_some_and(|p| rf_models::post_types::is_post_type_object_viewable(ctx, p)) {
        e(ctx, "\t\t\t<div id=\"preview-action\">\n\t\t\t\t");
        let preview_link = esc_url(ctx, &rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Post(post), &[], "").unwrap_or_default());
        let text = if status == "publish" { __(ctx, "Preview Changes") } else { _x(ctx, "Preview", "verb") };
        let button = sprintf("%1$s<span class=\"screen-reader-text\"> %2$s</span>", &[&text, &__(ctx, "(opens in a new tab)")]);
        e(ctx, "\t\t\t\t<a class=\"preview button\" href=\"");
        e(ctx, &preview_link);
        e(ctx, "\" target=\"wp-preview-");
        e(ctx, &post_id.to_string());
        e(ctx, "\" id=\"post-preview\">");
        e(ctx, &button);
        e(ctx, "</a>\n\t\t\t\t<input type=\"hidden\" name=\"wp-preview\" id=\"wp-preview\" value=\"\" />\n\t\t\t</div>\n\t\t\t");
    }
    do_action(ctx, "post_submitbox_minor_actions", &[post.to_value()]);
    e(ctx, "\t\t<div class=\"clear\"></div>\n\t</div>\n\n\t<div id=\"misc-publishing-actions\">\n\t\t<div class=\"misc-pub-section misc-pub-post-status\">\n\t\t\t");
    e(ctx, &__(ctx, "Status:"));
    e(ctx, "\t\t\t<span id=\"post-status-display\">\n\t\t\t\t");
    match status {
        "private" => e(ctx, &__(ctx, "Privately Published")),
        "publish" => e(ctx, &__(ctx, "Published")),
        "future" => e(ctx, &__(ctx, "Scheduled")),
        "pending" => e(ctx, &__(ctx, "Pending Review")),
        "draft" | "auto-draft" => e(ctx, &__(ctx, "Draft")),
        _ => {}
    }
    e(ctx, "\t\t\t</span>\n\n\t\t\t");
    if status == "publish" || status == "private" || can_publish {
        let private_style = if status == "private" { "style=\"display:none\"" } else { "" };
        e(ctx, "\t\t\t\t<a href=\"#post_status\" ");
        e(ctx, private_style);
        e(ctx, " class=\"edit-post-status hide-if-no-js\" role=\"button\"><span aria-hidden=\"true\">");
        e(ctx, &__(ctx, "Edit"));
        e(ctx, "</span> <span class=\"screen-reader-text\">\n\t\t\t\t\t");
        e(ctx, &__(ctx, "Edit status"));
        e(ctx, "\t\t\t\t</span></a>\n\n\t\t\t\t<div id=\"post-status-select\" class=\"hide-if-js\">\n\t\t\t\t\t<input type=\"hidden\" name=\"hidden_post_status\" id=\"hidden_post_status\" value=\"");
        e(ctx, &esc_attr(ctx, if status == "auto-draft" { "draft" } else { status }));
        e(ctx, "\" />\n\t\t\t\t\t<label for=\"post_status\" class=\"screen-reader-text\">\n\t\t\t\t\t\t");
        e(ctx, &__(ctx, "Set status"));
        e(ctx, "\t\t\t\t\t</label>\n\t\t\t\t\t<select name=\"post_status\" id=\"post_status\">\n\t\t\t\t\t\t");
        let opt = |sel: &str, value: &str, label: &str| {
            e(ctx, "\t\t\t\t\t\t\t<option");
            e(ctx, &selected(status, sel));
            e(ctx, &format!(" value='{value}'>"));
            e(ctx, &__(ctx, label));
            e(ctx, "</option>\n\t\t\t\t\t\t");
        };
        match status {
            "publish" => opt("publish", "publish", "Published"),
            "private" => opt("private", "publish", "Privately Published"),
            "future" => opt("future", "future", "Scheduled"),
            _ => {}
        }
        opt("pending", "pending", "Pending Review");
        if status == "auto-draft" {
            opt("auto-draft", "draft", "Draft");
        } else {
            opt("draft", "draft", "Draft");
        }
        e(ctx, "\t\t\t\t\t</select>\n\t\t\t\t\t<a href=\"#post_status\" class=\"save-post-status hide-if-no-js button\">");
        e(ctx, &__(ctx, "OK"));
        e(ctx, "</a>\n\t\t\t\t\t<a href=\"#post_status\" class=\"cancel-post-status hide-if-no-js button-cancel\">");
        e(ctx, &__(ctx, "Cancel"));
        e(ctx, "</a>\n\t\t\t\t</div>\n\t\t\t\t");
    }
    e(ctx, "\t\t</div>\n\n\t\t<div class=\"misc-pub-section misc-pub-visibility\" id=\"visibility\">\n\t\t\t");
    e(ctx, &__(ctx, "Visibility:"));
    e(ctx, "\t\t\t<span id=\"post-visibility-display\">\n\t\t\t\t");
    let mut password = post.post_password.clone();
    let sticky = post_type == "post" && rf_models::posts::is_sticky(ctx, post_id);
    let (visibility, visibility_trans) = if status == "private" {
        password.clear();
        ("private", __(ctx, "Private"))
    } else if !password.is_empty() {
        ("password", __(ctx, "Password protected"))
    } else if sticky {
        ("public", __(ctx, "Public, Sticky"))
    } else {
        ("public", __(ctx, "Public"))
    };
    e(ctx, &esc_html(ctx, &visibility_trans));
    e(ctx, "\t\t\t</span>\n\n\t\t\t");
    if can_publish {
        let is_sticky = rf_models::posts::is_sticky(ctx, post_id);
        e(ctx, "\t\t\t\t<a href=\"#visibility\" class=\"edit-visibility hide-if-no-js\" role=\"button\"><span aria-hidden=\"true\">");
        e(ctx, &__(ctx, "Edit"));
        e(ctx, "</span> <span class=\"screen-reader-text\">\n\t\t\t\t\t");
        e(ctx, &__(ctx, "Edit visibility"));
        e(ctx, "\t\t\t\t</span></a>\n\n\t\t\t\t<div id=\"post-visibility-select\" class=\"hide-if-js\">\n\t\t\t\t\t<input type=\"hidden\" name=\"hidden_post_password\" id=\"hidden-post-password\" value=\"");
        e(ctx, &esc_attr(ctx, &password));
        e(ctx, "\" />\n\t\t\t\t\t");
        if post_type == "post" {
            e(ctx, "\t\t\t\t\t\t<input type=\"checkbox\" style=\"display:none\" name=\"hidden_post_sticky\" id=\"hidden-post-sticky\" value=\"sticky\" ");
            e(ctx, &checked_bool(is_sticky));
            e(ctx, " />\n\t\t\t\t\t");
        }
        e(ctx, "\n\t\t\t\t\t<input type=\"hidden\" name=\"hidden_post_visibility\" id=\"hidden-post-visibility\" value=\"");
        e(ctx, &esc_attr(ctx, visibility));
        e(ctx, "\" />\n\t\t\t\t\t<input type=\"radio\" name=\"visibility\" id=\"visibility-radio-public\" value=\"public\" ");
        e(ctx, &checked(visibility, "public"));
        e(ctx, " /> <label for=\"visibility-radio-public\" class=\"selectit\">");
        e(ctx, &__(ctx, "Public"));
        e(ctx, "</label><br />\n\n\t\t\t\t\t");
        if post_type == "post" && can(ctx, "edit_others_posts") {
            e(ctx, "\t\t\t\t\t\t<span id=\"sticky-span\"><input id=\"sticky\" name=\"sticky\" type=\"checkbox\" value=\"sticky\" ");
            e(ctx, &checked_bool(is_sticky));
            e(ctx, " /> <label for=\"sticky\" class=\"selectit\">");
            e(ctx, &__(ctx, "Stick this post to the front page"));
            e(ctx, "</label><br /></span>\n\t\t\t\t\t");
        }
        e(ctx, "\n\t\t\t\t\t<input type=\"radio\" name=\"visibility\" id=\"visibility-radio-password\" value=\"password\" ");
        e(ctx, &checked(visibility, "password"));
        e(ctx, " /> <label for=\"visibility-radio-password\" class=\"selectit\">");
        e(ctx, &__(ctx, "Password protected"));
        e(ctx, "</label><br />\n\t\t\t\t\t<span id=\"password-span\"><label for=\"post_password\">");
        e(ctx, &__(ctx, "Password:"));
        e(ctx, "</label> <input type=\"text\" name=\"post_password\" id=\"post_password\" class=\"ltr\" value=\"");
        e(ctx, &esc_attr(ctx, &password));
        e(ctx, "\"  maxlength=\"255\" /><br /></span>\n\n\t\t\t\t\t<input type=\"radio\" name=\"visibility\" id=\"visibility-radio-private\" value=\"private\" ");
        e(ctx, &checked(visibility, "private"));
        e(ctx, " /> <label for=\"visibility-radio-private\" class=\"selectit\">");
        e(ctx, &__(ctx, "Private"));
        e(ctx, "</label><br />\n\n\t\t\t\t\t<p>\n\t\t\t\t\t\t<a href=\"#visibility\" class=\"save-post-visibility hide-if-no-js button\">");
        e(ctx, &__(ctx, "OK"));
        e(ctx, "</a>\n\t\t\t\t\t\t<a href=\"#visibility\" class=\"cancel-post-visibility hide-if-no-js button-cancel\">");
        e(ctx, &__(ctx, "Cancel"));
        e(ctx, "</a>\n\t\t\t\t\t</p>\n\t\t\t\t</div>\n\t\t\t");
    }
    e(ctx, "\t\t</div>\n\n\t\t");
    let now = ctx.time();
    let gmt_ts = strtotime_mysql(&post.post_date_gmt);
    let (stamp, date) = if post_id != 0 {
        let stamp = if status == "future" {
            __(ctx, "Scheduled for: %s")
        } else if status == "publish" || status == "private" {
            __(ctx, "Published on: %s")
        } else if post.post_date_gmt == "0000-00-00 00:00:00" {
            __(ctx, "Publish <b>immediately</b>")
        } else if gmt_ts.is_some_and(|t| now < t) {
            __(ctx, "Schedule for: %s")
        } else {
            __(ctx, "Publish on: %s")
        };
        (stamp, publish_box_date(ctx, &post.post_date))
    } else {
        (__(ctx, "Publish <b>immediately</b>"), publish_box_date(ctx, &rf_l10n::current_time(ctx, "mysql", false)))
    };
    let rc = b.args.get("revisions_count").cloned().unwrap_or(Value::Null);
    if truthy(&rc) {
        e(ctx, "\t\t\t<div class=\"misc-pub-section misc-pub-revisions\">\n\t\t\t\t");
        e(ctx, &sprintf(&__(ctx, "Revisions: %s"), &[&format!("<b>{}</b>", number_format_i18n(ctx, value_intval(&rc)))]));
        e(ctx, "\t\t\t\t<a class=\"hide-if-no-js\" href=\"");
        let rid = value_intval(b.args.get("revision_id").unwrap_or(&Value::Null)).max(0) as u64;
        e(ctx, &esc_url(ctx, &get_edit_post_link(ctx, rid, "display").unwrap_or_default()));
        e(ctx, "\"><span aria-hidden=\"true\">");
        e(ctx, &_x(ctx, "Browse", "revisions"));
        e(ctx, "</span> <span class=\"screen-reader-text\">\n\t\t\t\t\t");
        e(ctx, &__(ctx, "Browse revisions"));
        e(ctx, "\t\t\t\t</span></a>\n\t\t\t</div>\n\t\t\t");
    }
    if can_publish {
        e(ctx, "\t\t\t<div class=\"misc-pub-section curtime misc-pub-curtime\">\n\t\t\t\t<span id=\"timestamp\">\n\t\t\t\t\t");
        e(ctx, &sprintf(&stamp, &[&format!("<b>{date}</b>")]));
        e(ctx, "\t\t\t\t</span>\n\t\t\t\t<a href=\"#edit_timestamp\" class=\"edit-timestamp hide-if-no-js\" role=\"button\">\n\t\t\t\t\t<span aria-hidden=\"true\">");
        e(ctx, &__(ctx, "Edit"));
        e(ctx, "</span>\n\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t");
        e(ctx, &__(ctx, "Edit date and time"));
        e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t</a>\n\t\t\t\t<fieldset id=\"timestampdiv\" class=\"hide-if-js\">\n\t\t\t\t\t<legend class=\"screen-reader-text\">\n\t\t\t\t\t\t");
        e(ctx, &__(ctx, "Date and time"));
        e(ctx, "\t\t\t\t\t</legend>\n\t\t\t\t\t");
        crate::comment_edit::touch_time(ctx, action == "edit", crate::comment_edit::TouchTarget::Post(post), 0, false);
        e(ctx, "\t\t\t\t</fieldset>\n\t\t\t</div>\n\t\t\t");
    }
    if status == "draft" {
        let uuid = rf_models::meta::get_post_meta_str(ctx, post_id, "_customize_changeset_uuid").unwrap_or_default();
        if !uuid.is_empty() && uuid != "0" {
            let url = add_query_arg(&[("changeset_uuid", Some(&rf_core::util::rawurlencode(&uuid)))], &admin_url(ctx, "customize.php"));
            let message = sprintf(
                &__(ctx, "This draft comes from your <a href=\"%s\">unpublished customization changes</a>. You can edit, but there is no need to publish now. It will be published automatically with those changes."),
                &[&esc_url(ctx, &url)],
            );
            wp_admin_notice(ctx, &message, &NoticeArgs { kind: "info".into(), additional_classes: vec!["notice-alt".into(), "inline".into()], ..Default::default() });
        }
    }
    do_action(ctx, "post_submitbox_misc_actions", &[post.to_value()]);
    e(ctx, "\t</div>\n\t<div class=\"clear\"></div>\n</div>\n\n<div id=\"major-publishing-actions\">\n\t");
    do_action(ctx, "post_submitbox_start", &[post.to_value()]);
    e(ctx, "\t<div id=\"delete-action\">\n\t\t");
    if can_id(ctx, "delete_post", post_id) {
        let text = if !empty_trash_days_on(ctx) { __(ctx, "Delete permanently") } else { __(ctx, "Move to Trash") };
        e(ctx, "\t\t\t<a class=\"submitdelete deletion\" href=\"");
        e(ctx, &rf_rewrite::links::get_delete_post_link(ctx, rf_rewrite::links::PostArg::Id(post_id), false).unwrap_or_default());
        e(ctx, "\">");
        e(ctx, &text);
        e(ctx, "</a>\n\t\t\t");
    }
    e(ctx, "\t</div>\n\n\t<div id=\"publishing-action\">\n\t\t<span class=\"spinner\"></span>\n\t\t");
    if !["publish", "future", "private"].contains(&status) || post_id == 0 {
        if can_publish {
            if !post.post_date_gmt.is_empty() && gmt_ts.is_some_and(|t| now < t) {
                e(ctx, "\t\t\t\t\t<input name=\"original_publish\" type=\"hidden\" id=\"original_publish\" value=\"");
                e(ctx, &esc_attr_x(ctx, "Schedule", "post action/button label"));
                e(ctx, "\" />\n\t\t\t\t\t");
                submit_button(ctx, &_x(ctx, "Schedule", "post action/button label"), "primary large", "publish", false, None);
                e(ctx, "\t\t\t\t\t");
            } else {
                e(ctx, "\t\t\t\t\t<input name=\"original_publish\" type=\"hidden\" id=\"original_publish\" value=\"");
                e(ctx, &esc_attr__(ctx, "Publish"));
                e(ctx, "\" />\n\t\t\t\t\t");
                submit_button(ctx, &__(ctx, "Publish"), "primary large", "publish", false, None);
                e(ctx, "\t\t\t\t\t");
            }
        } else {
            e(ctx, "\t\t\t\t<input name=\"original_publish\" type=\"hidden\" id=\"original_publish\" value=\"");
            e(ctx, &esc_attr__(ctx, "Submit for Review"));
            e(ctx, "\" />\n\t\t\t\t");
            submit_button(ctx, &__(ctx, "Submit for Review"), "primary large", "publish", false, None);
            e(ctx, "\t\t\t\t");
        }
    } else {
        e(ctx, "\t\t\t<input name=\"original_publish\" type=\"hidden\" id=\"original_publish\" value=\"");
        e(ctx, &esc_attr__(ctx, "Update"));
        e(ctx, "\" />\n\t\t\t");
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Update"), "primary large", "save", false, &[("id", "publish")]));
        e(ctx, "\t\t\t");
    }
    e(ctx, "\t</div>\n\t<div class=\"clear\"></div>\n</div>\n\n</div>\n\t");
}

/// `attachment_submit_meta_box( $post )`.
pub fn attachment_submit_meta_box(ctx: &Ctx, post: &Post) {
    e(ctx, "<div class=\"submitbox\" id=\"submitpost\">\n\n<div id=\"minor-publishing\">\n\n\t");
    e(ctx, "<div style=\"display:none;\">\n\t");
    submit_button(ctx, &__(ctx, "Save"), "", "save", true, None);
    e(ctx, "</div>\n\n\n<div id=\"misc-publishing-actions\">\n\t<div class=\"misc-pub-section curtime misc-pub-curtime\">\n\t\t<span id=\"timestamp\">\n\t\t\t");
    e(ctx, &sprintf(&__(ctx, "Uploaded on: %s"), &[&format!("<b>{}</b>", publish_box_date(ctx, &post.post_date))]));
    e(ctx, "\t\t</span>\n\t</div><!-- .misc-pub-section -->\n\n\t");
    do_action(ctx, "attachment_submitbox_misc_actions", &[post.to_value()]);
    e(ctx, "</div><!-- #misc-publishing-actions -->\n<div class=\"clear\"></div>\n</div><!-- #minor-publishing -->\n\n<div id=\"major-publishing-actions\">\n\t<div id=\"delete-action\">\n\t");
    if can_id(ctx, "delete_post", post.id) {
        if empty_trash_days_on(ctx) && media_trash(ctx) {
            let link = rf_rewrite::links::get_delete_post_link(ctx, rf_rewrite::links::PostArg::Id(post.id), false).unwrap_or_default();
            e(ctx, &format!("<a class=\"submitdelete deletion\" href=\"{link}\">{}</a>", __(ctx, "Move to Trash")));
        } else {
            let confirm = if media_trash(ctx) { "" } else { " onclick='return showNotice.warn();'" };
            let link = rf_rewrite::links::get_delete_post_link(ctx, rf_rewrite::links::PostArg::Id(post.id), true).unwrap_or_default();
            e(ctx, &format!("<a class=\"submitdelete deletion\"{confirm} href=\"{link}\">{}</a>", __(ctx, "Delete permanently")));
        }
    }
    e(ctx, "\t</div>\n\n\t<div id=\"publishing-action\">\n\t\t<span class=\"spinner\"></span>\n\t\t<input name=\"original_publish\" type=\"hidden\" id=\"original_publish\" value=\"");
    e(ctx, &esc_attr__(ctx, "Update"));
    e(ctx, "\" />\n\t\t<input name=\"save\" type=\"submit\" class=\"button button-primary button-large\" id=\"publish\" value=\"");
    e(ctx, &esc_attr__(ctx, "Update"));
    e(ctx, "\" />\n\t</div>\n\t<div class=\"clear\"></div>\n</div><!-- #major-publishing-actions -->\n\n</div>\n\n\t");
}

/// `post_format_meta_box( $post, $box )`.
pub fn post_format_meta_box(ctx: &Ctx, post: &Post, _b: &MetaBox) {
    if !(rf_theme::supports::current_theme_supports(ctx, "post-formats", &[]) && rf_models::post_types::post_type_supports(ctx, &post.post_type, "post-formats")) {
        return;
    }
    let support = rf_theme::supports::get_theme_support(ctx, "post-formats");
    let Some(Value::Array(first)) = support.get(0).cloned() else { return };
    let mut formats: Vec<String> = first.iter().map(to_php_string).collect();
    let post_format = rf_models::posts::formats::get_post_format(ctx, post.id).ok().flatten().filter(|f| !f.is_empty()).unwrap_or_else(|| "0".to_string());
    if post_format != "0" && !formats.contains(&post_format) {
        formats.push(post_format.clone());
    }
    e(ctx, "\t\t<div id=\"post-formats-select\">\n\t\t<fieldset>\n\t\t\t<legend class=\"screen-reader-text\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Post Formats"));
    e(ctx, "\t\t\t</legend>\n\t\t\t<input type=\"radio\" name=\"post_format\" class=\"post-format\" id=\"post-format-0\" value=\"0\" ");
    e(ctx, &checked(&post_format, "0"));
    e(ctx, " /> <label for=\"post-format-0\" class=\"post-format-icon post-format-standard\">");
    e(ctx, &rf_models::posts::formats::get_post_format_string_i18n(ctx, "standard"));
    e(ctx, "</label>\n\t\t\t");
    for f in &formats {
        let a = esc_attr(ctx, f);
        e(ctx, "\t\t\t<br /><input type=\"radio\" name=\"post_format\" class=\"post-format\" id=\"post-format-");
        e(ctx, &a);
        e(ctx, "\" value=\"");
        e(ctx, &a);
        e(ctx, "\" ");
        e(ctx, &checked(&post_format, f));
        e(ctx, " /> <label for=\"post-format-");
        e(ctx, &a);
        e(ctx, "\" class=\"post-format-icon post-format-");
        e(ctx, &a);
        e(ctx, "\">");
        e(ctx, &esc_html(ctx, &rf_models::posts::formats::get_post_format_string_i18n(ctx, f)));
        e(ctx, "</label>\n\t\t\t");
    }
    e(ctx, "\t\t</fieldset>\n\t</div>\n\t\t\t");
}

fn box_taxonomy(b: &MetaBox, default: &str) -> String {
    match b.args.get("taxonomy") {
        Some(v) if b.args.is_object() => to_php_string(v),
        _ => default.to_string(),
    }
}

fn tax_label(t: &rf_models::types::Taxonomy, k: &str) -> String {
    t.labels.get(k).cloned().unwrap_or_default()
}

/// `post_tags_meta_box( $post, $box )`.
pub fn post_tags_meta_box(ctx: &Ctx, post: &Post, b: &MetaBox) {
    let tax_raw = box_taxonomy(b, "post_tag");
    let tax_name = esc_attr(ctx, &tax_raw);
    let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_raw) else { return };
    let user_can_assign = can(ctx, &taxonomy.cap.get("assign_terms").cloned().unwrap_or_default());
    let comma = _x(ctx, ",", "tag delimiter");
    let terms_to_edit = crate::post_helpers::get_terms_to_edit(ctx, post.id, &tax_name).unwrap_or_default();
    let t = &tax_name;
    e(ctx, &format!("<div class=\"tagsdiv\" id=\"{t}\">\n\t<div class=\"jaxtag\">\n\t<div class=\"nojs-tags hide-if-js\">\n\t\t<label for=\"tax-input-{t}\">"));
    e(ctx, &tax_label(&taxonomy, "add_or_remove_items"));
    e(ctx, &format!("</label>\n\t\t<p><textarea name=\"tax_input[{t}]\" rows=\"3\" cols=\"20\" class=\"the-tags\" id=\"tax-input-{t}\" "));
    e(ctx, &disabled_bool(!user_can_assign));
    e(ctx, &format!(" aria-describedby=\"new-tag-{t}-desc\">"));
    e(ctx, &terms_to_edit.replace(',', &format!("{comma} ")));
    e(ctx, "</textarea></p>\n\t</div>\n\t");
    if user_can_assign {
        e(ctx, &format!("\t<div class=\"ajaxtag hide-if-no-js\">\n\t\t<label class=\"screen-reader-text\" for=\"new-tag-{t}\">"));
        e(ctx, &tax_label(&taxonomy, "add_new_item"));
        e(ctx, &format!(
            "</label>\n\t\t<input data-wp-taxonomy=\"{t}\" type=\"text\" id=\"new-tag-{t}\" name=\"newtag[{t}]\" class=\"newtag form-input-tip\" size=\"16\" autocomplete=\"off\" aria-describedby=\"new-tag-{t}-desc\" value=\"\" />\n\t\t<input type=\"button\" class=\"button tagadd\" value=\""
        ));
        e(ctx, &esc_attr__(ctx, "Add"));
        e(ctx, &format!("\" />\n\t</div>\n\t<p class=\"howto\" id=\"new-tag-{t}-desc\">"));
        e(ctx, &tax_label(&taxonomy, "separate_items_with_commas"));
        e(ctx, "</p>\n\t");
    } else if terms_to_edit.is_empty() || terms_to_edit == "0" {
        e(ctx, "\t\t<p>");
        e(ctx, &tax_label(&taxonomy, "no_terms"));
        e(ctx, "</p>\n\t");
    }
    e(ctx, "\t</div>\n\t<ul class=\"tagchecklist\" role=\"list\"></ul>\n</div>\n\t");
    if user_can_assign {
        e(ctx, &format!("<p class=\"hide-if-no-js\"><button type=\"button\" class=\"button-link tagcloud-link\" id=\"link-{t}\" aria-expanded=\"false\">"));
        e(ctx, &tax_label(&taxonomy, "choose_from_most_used"));
        e(ctx, "</button></p>\n");
    }
    e(ctx, "\t");
}

/// `wp_popular_terms_checklist( $taxonomy, 0, 10, true )` (echoes; returns the ids).
pub fn wp_popular_terms_checklist(ctx: &Ctx, taxonomy: &str) -> Vec<i64> {
    let global = rf_query::state::global_post(ctx);
    let checked_terms: Vec<u64> = match global.as_ref().filter(|p| p.id != 0) {
        Some(p) => match rf_models::terms::wp_get_object_terms(ctx, &[p.id], &[taxonomy], &json!({"fields": "ids"})) {
            Ok(Ok(rf_models::terms::query::TermsResult::Ids(i))) => i,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    let terms = match rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": taxonomy, "orderby": "count", "order": "DESC", "number": 10, "hierarchical": false})) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    };
    let assign = rf_models::taxonomies::get_taxonomy(ctx, taxonomy).and_then(|t| t.cap.get("assign_terms").cloned()).unwrap_or_default();
    let mut ids = Vec::new();
    for term in terms {
        ids.push(term.term_id as i64);
        let id = format!("popular-{taxonomy}-{}", term.term_id);
        let chk = if checked_terms.contains(&term.term_id) { "checked=\"checked\"" } else { "" };
        e(ctx, &format!("\n\t\t<li id=\"{id}\" class=\"popular-category\">\n\t\t\t<label class=\"selectit\">\n\t\t\t\t<input id=\"in-{id}\" type=\"checkbox\" {chk} value=\"{}\" ", term.term_id));
        e(ctx, &disabled_bool(!can(ctx, &assign)));
        e(ctx, " />\n\t\t\t\t");
        e(ctx, &esc_html(ctx, &apply_filters_str(ctx, "the_category", term.name.clone(), &[json!(""), json!("")])));
        e(ctx, "\t\t\t</label>\n\t\t</li>\n\n\t\t");
    }
    ids
}

/// `post_categories_meta_box( $post, $box )`.
pub fn post_categories_meta_box(ctx: &Ctx, post: &Post, b: &MetaBox) {
    let tax_raw = box_taxonomy(b, "category");
    let tax_name = esc_attr(ctx, &tax_raw);
    let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_raw) else { return };
    let t = &tax_name;
    e(ctx, &format!(
        "\t<div id=\"taxonomy-{t}\" class=\"categorydiv\">\n\t\t<ul id=\"{t}-tabs\" class=\"category-tabs\" role=\"tablist\">\n\t\t\t<li class=\"tabs\"><a href=\"#{t}-all\" role=\"tab\" aria-selected=\"true\" aria-controls=\"{t}-all\">"
    ));
    e(ctx, &tax_label(&taxonomy, "all_items"));
    e(ctx, &format!("</a></li>\n\t\t\t<li class=\"hide-if-no-js\"><a href=\"#{t}-pop\" role=\"tab\" aria-controls=\"{t}-pop\">"));
    e(ctx, &esc_html(ctx, &tax_label(&taxonomy, "most_used")));
    e(ctx, &format!(
        "</a></li>\n\t\t</ul>\n\n\t\t<div id=\"{t}-pop\" class=\"tabs-panel\" style=\"display: none;\" role=\"tabpanel\">\n\t\t\t<ul id=\"{t}checklist-pop\" class=\"categorychecklist form-no-clear\" >\n\t\t\t\t"
    ));
    let popular = wp_popular_terms_checklist(ctx, &tax_name);
    e(ctx, &format!("\t\t\t</ul>\n\t\t</div>\n\n\t\t<div id=\"{t}-all\" class=\"tabs-panel\" role=\"tabpanel\">\n\t\t\t"));
    let name = if tax_name == "category" { "post_category".to_string() } else { format!("tax_input[{tax_name}]") };
    e(ctx, &format!("<input type='hidden' name='{name}[]' value='0' />"));
    e(ctx, &format!("\t\t\t<ul id=\"{t}checklist\" data-wp-lists=\"list:{t}\" class=\"categorychecklist form-no-clear\">\n\t\t\t\t"));
    e(ctx, &crate::post_helpers::wp_terms_checklist(ctx, post.id, &json!({"taxonomy": tax_name, "popular_cats": popular})));
    e(ctx, "\t\t\t</ul>\n\t\t</div>\n\t");
    if can(ctx, &taxonomy.cap.get("edit_terms").cloned().unwrap_or_default()) {
        e(ctx, &format!("\t\t\t<div id=\"{t}-adder\" class=\"wp-hidden-children\">\n\t\t\t\t<a id=\"{t}-add-toggle\" href=\"#{t}-add\" class=\"hide-if-no-js taxonomy-add-new\">\n\t\t\t\t\t"));
        e(ctx, &sprintf(&__(ctx, "+ %s"), &[&tax_label(&taxonomy, "add_new_item")]));
        e(ctx, &format!("\t\t\t\t</a>\n\t\t\t\t<p id=\"{t}-add\" class=\"category-add wp-hidden-child\">\n\t\t\t\t\t<label class=\"screen-reader-text\" for=\"new{t}\">"));
        e(ctx, &tax_label(&taxonomy, "add_new_item"));
        e(ctx, &format!("</label>\n\t\t\t\t\t<input type=\"text\" name=\"new{t}\" id=\"new{t}\" class=\"form-required form-input-tip\" value=\""));
        e(ctx, &esc_attr(ctx, &tax_label(&taxonomy, "new_item_name")));
        e(ctx, &format!("\" aria-required=\"true\" />\n\t\t\t\t\t<label class=\"screen-reader-text\" for=\"new{t}_parent\">\n\t\t\t\t\t\t"));
        e(ctx, &tax_label(&taxonomy, "parent_item_colon"));
        e(ctx, "\t\t\t\t\t</label>\n\t\t\t\t\t");
        let args = json!({
            "taxonomy": tax_name,
            "hide_empty": 0,
            "name": format!("new{tax_name}_parent"),
            "orderby": "name",
            "hierarchical": 1,
            "show_option_none": format!("&mdash; {} &mdash;", tax_label(&taxonomy, "parent_item")),
        });
        let args = apply_filters(ctx, "post_edit_category_parent_dropdown_args", args, &[]);
        rf_admin::dropdowns::wp_dropdown_categories(ctx, &args);
        e(ctx, &format!("\t\t\t\t\t<input type=\"button\" id=\"{t}-add-submit\" data-wp-lists=\"add:{t}checklist:{t}-add\" class=\"button category-add-submit\" value=\""));
        e(ctx, &esc_attr(ctx, &tax_label(&taxonomy, "add_new_item")));
        e(ctx, "\" />\n\t\t\t\t\t");
        e(ctx, &wp_nonce_field(ctx, &format!("add-{tax_name}"), &format!("_ajax_nonce-add-{tax_name}"), false));
        e(ctx, &format!("\t\t\t\t\t<span id=\"{t}-ajax-response\"></span>\n\t\t\t\t</p>\n\t\t\t</div>\n\t\t"));
    }
    e(ctx, "\t</div>\n\t");
}

/// `post_excerpt_meta_box( $post )`.
pub fn post_excerpt_meta_box(ctx: &Ctx, post: &Post) {
    e(ctx, "<label class=\"screen-reader-text\" for=\"excerpt\">\n\t");
    e(ctx, &__(ctx, "Excerpt"));
    e(ctx, "</label><textarea rows=\"1\" cols=\"40\" name=\"excerpt\" id=\"excerpt\">");
    e(ctx, &post.post_excerpt);
    e(ctx, "</textarea>\n<p>\n\t");
    e(ctx, &sprintf(
        &__(ctx, "Excerpts are optional hand-crafted summaries of your content that can be used in your theme. <a href=\"%s\">Learn more about manual excerpts</a>."),
        &[&__(ctx, "https://wordpress.org/documentation/article/what-is-an-excerpt-classic-editor/")],
    ));
    e(ctx, "</p>\n\t");
}

/// `post_trackback_meta_box( $post )`.
pub fn post_trackback_meta_box(ctx: &Ctx, post: &Post) {
    let form = format!(
        "<input type=\"text\" name=\"trackback_url\" id=\"trackback_url\" class=\"code\" value=\"{}\" aria-describedby=\"trackback-url-desc\" />",
        esc_attr(ctx, &post.to_ping.replace('\n', " "))
    );
    let mut pings = String::new();
    if !post.pinged.is_empty() {
        pings = format!("<p>{}</p><ul>", __(ctx, "Already pinged:"));
        for url in post.pinged.trim().split('\n') {
            pings.push_str(&format!("\n\t<li>{}</li>", esc_html(ctx, url)));
        }
        pings.push_str("</ul>");
    }
    e(ctx, "<p>\n\t<label for=\"trackback_url\">");
    e(ctx, &__(ctx, "Send trackbacks to:"));
    e(ctx, "</label>\n\t");
    e(ctx, &form);
    e(ctx, "</p>\n<p id=\"trackback-url-desc\" class=\"howto\">");
    e(ctx, &__(ctx, "Separate multiple URLs with spaces"));
    e(ctx, "</p>\n<p>\n\t");
    e(ctx, &sprintf(
        &__(ctx, "Trackbacks are a way to notify legacy blog systems that you&#8217;ve linked to them. If you link other WordPress sites, they&#8217;ll be notified automatically using <a href=\"%s\">pingbacks</a>, no other action necessary."),
        &[&__(ctx, "https://wordpress.org/documentation/article/introduction-to-blogging/#comments")],
    ));
    e(ctx, "</p>\n\t");
    e(ctx, &pings);
}

/// One `has_meta()` row.
struct MetaEntry {
    meta_key: String,
    meta_value: String,
    meta_id: u64,
}

/// `has_meta( $post_id )`.
fn has_meta(ctx: &Ctx, post_id: u64) -> Vec<MetaEntry> {
    let sql = format!("SELECT meta_key, meta_value, meta_id, post_id FROM {}postmeta WHERE post_id = ? ORDER BY meta_key,meta_id", ctx.db().prefix);
    ctx.db()
        .get_results(&sql, (post_id,))
        .unwrap_or_default()
        .iter()
        .map(|r| MetaEntry { meta_key: r.s("meta_key").to_string(), meta_value: r.s("meta_value").to_string(), meta_id: r.u64("meta_id") })
        .collect()
}

fn list_meta(ctx: &Ctx, meta: &[MetaEntry]) {
    if meta.is_empty() {
        e(ctx, &format!(
            "\n<table id=\"list-table\" style=\"display: none;\">\n\t<thead>\n\t<tr>\n\t\t<th class=\"left\">{}</th>\n\t\t<th>{}</th>\n\t</tr>\n\t</thead>\n\t<tbody id=\"the-list\" data-wp-lists=\"list:meta\">\n\t<tr><td></td></tr>\n\t</tbody>\n</table>",
            _x(ctx, "Name", "meta name"),
            __(ctx, "Value")
        ));
        return;
    }
    e(ctx, "<table id=\"list-table\">\n\t<thead>\n\t<tr>\n\t\t<th class=\"left\">");
    e(ctx, &_x(ctx, "Name", "meta name"));
    e(ctx, "</th>\n\t\t<th>");
    e(ctx, &__(ctx, "Value"));
    e(ctx, "</th>\n\t</tr>\n\t</thead>\n\t<tbody id='the-list' data-wp-lists='list:meta'>\n\t");
    let mut update_nonce = String::new();
    for entry in meta {
        e(ctx, &list_meta_row(ctx, entry, &mut update_nonce));
    }
    e(ctx, "\t</tbody>\n</table>\n\t");
}

/// `is_serialized_string( $data )`.
fn is_serialized_string(data: &str) -> bool {
    let d = data.trim().as_bytes();
    d.len() >= 4 && d[1] == b':' && d.ends_with(b";") && d[0] == b's' && d[d.len() - 2] == b'"'
}

/// `_list_meta_row( $entry, $count )`.
fn list_meta_row(ctx: &Ctx, entry: &MetaEntry, update_nonce: &mut String) -> String {
    if rf_models::meta::is_protected_meta(ctx, &entry.meta_key, "post") {
        return String::new();
    }
    if update_nonce.is_empty() {
        *update_nonce = wp_create_nonce(ctx, "add-meta");
    }
    let mut value = entry.meta_value.clone();
    if rf_core::php::is_serialized(&value) {
        if is_serialized_string(&value) {
            value = to_php_string(&rf_core::php::maybe_unserialize(&value));
        } else {
            return String::new();
        }
    }
    let key = esc_attr(ctx, &entry.meta_key);
    let value = esc_textarea(ctx, &value);
    let id = entry.meta_id;
    let delete_nonce = wp_create_nonce(ctx, &format!("delete-meta_{id}"));
    let mut r = format!("\n\t<tr id='meta-{id}'>");
    r.push_str(&format!(
        "\n\t\t<td class='left'><label class='screen-reader-text' for='meta-{id}-key'>{}</label><input name='meta[{id}][key]' id='meta-{id}-key' type='text' size='20' value='{key}' />",
        __(ctx, "Key")
    ));
    r.push_str("\n\t\t<div class='submit'>");
    r.push_str(&get_submit_button_attrs(
        ctx,
        &__(ctx, "Delete"),
        "deletemeta small",
        &format!("deletemeta[{id}]"),
        false,
        &[("data-wp-lists", &format!("delete:the-list:meta-{id}::_ajax_nonce={delete_nonce}"))],
    ));
    r.push_str("\n\t\t");
    r.push_str(&get_submit_button_attrs(
        ctx,
        &__(ctx, "Update"),
        "updatemeta small",
        &format!("meta-{id}-submit"),
        false,
        &[("data-wp-lists", &format!("add:the-list:meta-{id}::_ajax_nonce-add-meta={update_nonce}"))],
    ));
    r.push_str("</div>");
    r.push_str(&wp_nonce_field(ctx, "change-meta", "_ajax_nonce", false));
    r.push_str("</td>");
    r.push_str(&format!(
        "\n\t\t<td><label class='screen-reader-text' for='meta-{id}-value'>{}</label><textarea name='meta[{id}][value]' id='meta-{id}-value' rows='2' cols='30'>{value}</textarea></td>\n\t</tr>",
        __(ctx, "Value")
    ));
    r
}

/// `meta_form( $post )`.
fn meta_form(ctx: &Ctx, post: &Post) {
    let mut keys = apply_filters(ctx, "postmeta_form_keys", Value::Null, &[post.to_value()]);
    if keys.is_null() {
        let limit = value_intval(&apply_filters(ctx, "postmeta_form_limit", json!(30), &[]));
        let sql = format!(
            "SELECT DISTINCT meta_key FROM {}postmeta WHERE meta_key NOT BETWEEN '_' AND '_z' HAVING meta_key NOT LIKE '\\\\_%' ORDER BY meta_key LIMIT {limit}",
            ctx.db().prefix
        );
        keys = json!(ctx.db().get_col(&sql, ()).unwrap_or_default());
    }
    let mut keys: Vec<String> = match &keys {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    };
    keys.sort_by(|a, b| strnatcasecmp(a, b));
    e(ctx, "<p><strong>");
    e(ctx, &__(ctx, "Add Custom Field:"));
    e(ctx, "</strong></p>\n<table id=\"newmeta\">\n<thead>\n<tr>\n<th class=\"left\"><label for=\"metakeyselect\">");
    e(ctx, &_x(ctx, "Name", "meta name"));
    e(ctx, "</label></th>\n<th><label for=\"metavalue\">");
    e(ctx, &__(ctx, "Value"));
    e(ctx, "</label></th>\n</tr>\n</thead>\n\n<tbody>\n<tr>\n<td id=\"newmetaleft\" class=\"left\">\n\t");
    if !keys.is_empty() {
        e(ctx, "<select id=\"metakeyselect\" name=\"metakeyselect\">\n<option value=\"#NONE#\">");
        e(ctx, &__(ctx, "&mdash; Select &mdash;"));
        e(ctx, "</option>\n\t\t");
        for key in &keys {
            if rf_models::meta::is_protected_meta(ctx, key, "post") || !rf_models::capabilities::current_user_can(ctx, "add_post_meta", &[json!(post.id), json!(key)]) {
                continue;
            }
            e(ctx, &format!("\n<option value='{}'>{}</option>", esc_attr(ctx, key), esc_html(ctx, key)));
        }
        e(ctx, "</select>\n<input class=\"hidden\" type=\"text\" id=\"metakeyinput\" name=\"metakeyinput\" value=\"\" aria-label=\"");
        e(ctx, &__(ctx, "New custom field name"));
        e(ctx, "\" />\n<button type=\"button\" id=\"newmeta-button\" class=\"button button-small hide-if-no-js\" onclick=\"jQuery('#metakeyinput, #metakeyselect, #enternew, #cancelnew').toggleClass('hidden');jQuery('#metakeyinput, #metakeyselect').filter(':visible').trigger('focus');\">\n<span id=\"enternew\">");
        e(ctx, &__(ctx, "Enter new"));
        e(ctx, "</span>\n<span id=\"cancelnew\" class=\"hidden\">");
        e(ctx, &__(ctx, "Cancel"));
        e(ctx, "</span></button>\n");
    } else {
        e(ctx, "<input type=\"text\" id=\"metakeyinput\" name=\"metakeyinput\" value=\"\" />\n");
    }
    e(ctx, "</td>\n<td><textarea id=\"metavalue\" name=\"metavalue\" rows=\"2\" cols=\"25\"></textarea>\n\t");
    e(ctx, &wp_nonce_field(ctx, "add-meta", "_ajax_nonce-add-meta", false));
    e(ctx, "</td>\n</tr>\n</tbody>\n</table>\n<div class=\"submit add-custom-field\">\n\t");
    e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Add Custom Field"), "", "addmeta", false, &[("id", "newmeta-submit"), ("data-wp-lists", "add:the-list:newmeta")]));
    e(ctx, "</div>\n\t");
}

/// `post_custom_meta_box( $post )`.
pub fn post_custom_meta_box(ctx: &Ctx, post: &Post) {
    e(ctx, "<div id=\"postcustomstuff\">\n<div id=\"ajax-response\"></div>\n\t");
    let metadata: Vec<MetaEntry> = has_meta(ctx, post.id)
        .into_iter()
        .filter(|m| {
            !rf_models::meta::is_protected_meta(ctx, &m.meta_key, "post")
                && rf_models::capabilities::current_user_can(ctx, "edit_post_meta", &[json!(post.id), json!(m.meta_key)])
        })
        .collect();
    list_meta(ctx, &metadata);
    meta_form(ctx, post);
    e(ctx, "</div>\n<p>\n\t");
    e(ctx, &sprintf(
        &__(ctx, "Custom fields can be used to add extra metadata to a post that you can <a href=\"%s\">use in your theme</a>."),
        &[&__(ctx, "https://wordpress.org/documentation/article/assign-custom-fields/")],
    ));
    e(ctx, "</p>\n\t");
}

/// `post_comment_status_meta_box( $post )`.
pub fn post_comment_status_meta_box(ctx: &Ctx, post: &Post) {
    e(ctx, "<input name=\"advanced_view\" type=\"hidden\" value=\"1\" />\n<p class=\"meta-options\">\n\t<label for=\"comment_status\" class=\"selectit\"><input name=\"comment_status\" type=\"checkbox\" id=\"comment_status\" value=\"open\" ");
    e(ctx, &checked(&post.comment_status, "open"));
    e(ctx, " /> ");
    e(ctx, &__(ctx, "Allow comments"));
    e(ctx, "</label><br />\n\t<label for=\"ping_status\" class=\"selectit\"><input name=\"ping_status\" type=\"checkbox\" id=\"ping_status\" value=\"open\" ");
    e(ctx, &checked(&post.ping_status, "open"));
    e(ctx, " />\n\t\t");
    e(ctx, &sprintf(
        &__(ctx, "Allow <a href=\"%s\">trackbacks and pingbacks</a>"),
        &[&__(ctx, "https://wordpress.org/documentation/article/introduction-to-blogging/#managing-comments")],
    ));
    e(ctx, "\t</label>\n\t");
    do_action(ctx, "post_comment_status_meta_box-options", &[post.to_value()]);
    e(ctx, "</p>\n\t");
}

/// `new WP_Post_Comments_List_Table()` side effects: the `_js_vars` footer script.
pub fn post_comments_list_table_js_vars(ctx: &Ctx) {
    let screen = rf_admin::screen::get_current_screen(ctx);
    let (id, base) = screen.map(|s| (s.borrow().id.clone(), s.borrow().base.clone())).unwrap_or_default();
    let n = ctx.st::<ClassicListTables>().borrow().0;
    ctx.st::<ClassicListTables>().borrow_mut().0 += 1;
    add_action(ctx, "admin_footer", &format!("WP_Post_Comments_List_Table::_js_vars#{n}"), 10, move |ctx, _| {
        let args = json!({"class": "WP_Post_Comments_List_Table", "screen": {"id": id, "base": base}});
        ctx.echo(&format!("<script>list_args = {};</script>\n", rf_core::util::wp_json_encode(&args)));
    });
}

/// Counter of the `WP_Post_Comments_List_Table` objects created in this request.
#[derive(Default)]
struct ClassicListTables(usize);

/// `post_comment_meta_box( $post )`.
pub fn post_comment_meta_box(ctx: &Ctx, post: &Post) {
    e(ctx, &wp_nonce_field(ctx, "get-comments", "add_comment_nonce", false));
    e(ctx, "\t<p class=\"hide-if-no-js\" id=\"add-new-comment\"><button type=\"button\" class=\"button\" onclick=\"window.commentReply && commentReply.addcomment(");
    e(ctx, &post.id.to_string());
    e(ctx, ");\">");
    e(ctx, &__(ctx, "Add Comment"));
    e(ctx, "</button></p>\n\t");
    let total = match rf_models::comments::query::get_comments(ctx, &json!({"post_id": post.id, "count": true, "orderby": "none"})) {
        Ok(rf_models::comments::query::CommentsResult::Count(n)) => n,
        _ => 0,
    };
    post_comments_list_table_js_vars(ctx);
    // WP_Post_Comments_List_Table::display( true ).
    e(ctx, &wp_nonce_field(ctx, "fetch-list-WP_Post_Comments_List_Table", "_ajax_fetch_list_nonce", true));
    e(ctx, "<table class=\"widefat fixed striped table-view-list comments wp-list-table comments-box\" style=\"display:none;\">\n\t<tbody id=\"the-comment-list\"\n\t\t data-wp-lists='list:comment'\t\t>\n\t\t\t</tbody>\n</table>\n\t\t");
    if total < 1 {
        e(ctx, &format!("<p id=\"no-comments\">{}</p>", __(ctx, "No comments yet.")));
    } else {
        let hidden = rf_admin::screen::get_current_screen(ctx).map(|s| rf_admin::screen::get_hidden_meta_boxes(ctx, &s)).unwrap_or_default();
        if !hidden.iter().any(|h| h == "commentsdiv") {
            e(ctx, &format!("\t\t\t<script>jQuery(function(){{commentsBox.get({total}, 10);}});</script>\n\t\t\t"));
        }
        e(ctx, &format!("\t\t<p class=\"hide-if-no-js\" id=\"show-comments\"><a href=\"#commentstatusdiv\" onclick=\"commentsBox.load({total});return false;\">"));
        e(ctx, &__(ctx, "Show comments"));
        e(ctx, "</a> <span class=\"spinner\"></span></p>\n\t\t");
    }
    rf_admin::comments_screen::wp_comment_trashnotice(ctx);
}

/// `post_slug_meta_box( $post )`.
pub fn post_slug_meta_box(ctx: &Ctx, post: &Post) {
    let slug = apply_filters_str(ctx, "editable_slug", post.post_name.clone(), &[post.to_value()]);
    e(ctx, "<label class=\"screen-reader-text\" for=\"post_name\">\n\t");
    e(ctx, &__(ctx, "Slug"));
    e(ctx, "</label><input name=\"post_name\" type=\"text\" class=\"large-text\" id=\"post_name\" value=\"");
    e(ctx, &esc_attr(ctx, &slug));
    e(ctx, "\" />\n\t");
}

/// `post_author_meta_box( $post )`.
pub fn post_author_meta_box(ctx: &Ctx, post: &Post) {
    let edit_posts = rf_models::post_types::get_post_type_object(ctx, &post.post_type).and_then(|p| p.cap.get("edit_posts").cloned()).unwrap_or_else(|| "edit_posts".into());
    let selected = if post.id == 0 { current_user_id(ctx) } else { post.post_author };
    e(ctx, "<label class=\"screen-reader-text\" for=\"post_author_override\">\n\t");
    e(ctx, &__(ctx, "Author"));
    e(ctx, "</label>\n\t");
    rf_admin::dropdowns::wp_dropdown_users(
        ctx,
        &json!({"capability": [edit_posts], "name": "post_author_override", "selected": selected, "include_selected": true, "show": "display_name_with_login"}),
    );
}

/// `post_revisions_meta_box( $post )`.
pub fn post_revisions_meta_box(ctx: &Ctx, post: &Post) {
    rf_query::post_template::wp_list_post_revisions(ctx, Some(post), "all");
}

/// `page_attributes_meta_box( $post )`.
pub fn page_attributes_meta_box(ctx: &Ctx, post: &Post) {
    if rf_models::post_types::is_post_type_hierarchical(ctx, &post.post_type) {
        let args = json!({
            "post_type": post.post_type,
            "exclude_tree": post.id,
            "selected": post.post_parent,
            "name": "parent_id",
            "show_option_none": __(ctx, "(no parent)"),
            "sort_column": "menu_order, post_title",
            "echo": 0,
        });
        let args = apply_filters(ctx, "page_attributes_dropdown_pages_args", args, &[post.to_value()]);
        let pages = rf_admin::dropdowns::wp_dropdown_pages(ctx, &args);
        if !pages.is_empty() {
            e(ctx, "<p class=\"post-attributes-label-wrapper parent-id-label-wrapper\"><label class=\"post-attributes-label\" for=\"parent_id\">");
            e(ctx, &__(ctx, "Parent"));
            e(ctx, "</label></p>\n\t\t\t");
            e(ctx, &pages);
            e(ctx, "\t\t\t");
        }
    }
    let page_for_posts = value_intval(&rf_core::options::get_option(ctx, "page_for_posts"));
    if !crate::post_helpers::get_page_templates(ctx, Some(post), &post.post_type).is_empty() && page_for_posts != post.id as i64 {
        let tpl = rf_models::meta::get_post_meta_str(ctx, post.id, "_wp_page_template").unwrap_or_default();
        let template = if tpl.is_empty() || tpl == "0" { json!(false) } else { json!(tpl) };
        e(ctx, "<p class=\"post-attributes-label-wrapper page-template-label-wrapper\"><label class=\"post-attributes-label\" for=\"page_template\">");
        e(ctx, &__(ctx, "Template"));
        e(ctx, "</label>\n\t\t");
        do_action(ctx, "page_attributes_meta_box_template", &[template.clone(), post.to_value()]);
        e(ctx, "</p>\n<select name=\"page_template\" id=\"page_template\">\n\t\t");
        let default_title = apply_filters_str(ctx, "default_page_template_title", __(ctx, "Default template"), &[json!("meta-box")]);
        e(ctx, "<option value=\"default\">");
        e(ctx, &esc_html(ctx, &default_title));
        e(ctx, "</option>\n\t\t");
        e(ctx, &crate::post_helpers::page_template_dropdown(ctx, &if template == json!(false) { String::new() } else { to_php_string(&template) }, &post.post_type));
        e(ctx, "</select>\n");
    }
    e(ctx, "\t");
    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "page-attributes") {
        e(ctx, "<p class=\"post-attributes-label-wrapper menu-order-label-wrapper\"><label class=\"post-attributes-label\" for=\"menu_order\">");
        e(ctx, &__(ctx, "Order"));
        e(ctx, "</label></p>\n<input name=\"menu_order\" type=\"text\" size=\"4\" id=\"menu_order\" value=\"");
        e(ctx, &esc_attr(ctx, &post.menu_order.to_string()));
        e(ctx, "\" />\n\t\t");
        do_action(ctx, "page_attributes_misc_attributes", &[post.to_value()]);
        e(ctx, "\t\t");
        let has_help = rf_admin::screen::get_current_screen(ctx).is_some_and(|s| !s.borrow().get_help_tabs().is_empty());
        if post.post_type == "page" && has_help {
            e(ctx, "<p class=\"post-attributes-help-text\">");
            e(ctx, &__(ctx, "Need help? Use the Help tab above the screen title."));
            e(ctx, "</p>\n\t\t\t");
        }
    }
}

/// `post_thumbnail_meta_box( $post )`.
pub fn post_thumbnail_meta_box(ctx: &Ctx, post: &Post) {
    let tid = rf_models::meta::get_post_meta_str(ctx, post.id, "_thumbnail_id").unwrap_or_default();
    let tid = rf_core::php::intval(&tid);
    let html = crate::ajax_misc::_wp_post_thumbnail_html(ctx, if tid > 0 { Some(tid as u64) } else { None }, post.id).unwrap_or_default();
    e(ctx, &html);
}

/// `attachment_id3_data_meta_box( $post )`.
pub fn attachment_id3_data_meta_box(ctx: &Ctx, post: &Post) {
    let meta = if post.id != 0 { rf_models::attachments::wp_get_attachment_metadata(ctx, post.id, false).ok().flatten().unwrap_or_default() } else { Map::new() };
    for (key, label) in rf_media::shortcodes::wp_get_attachment_id3_keys(ctx, &post.to_value(), "edit") {
        let value = meta.get(&key).filter(|v| truthy(v)).map(to_php_string).unwrap_or_default();
        e(ctx, "\t<p>\n\t\t<label for=\"title\">");
        e(ctx, &to_php_string(&label));
        e(ctx, "</label><br />\n\t\t<input type=\"text\" name=\"id3_");
        e(ctx, &esc_attr(ctx, &key));
        e(ctx, "\" id=\"id3_");
        e(ctx, &esc_attr(ctx, &key));
        e(ctx, "\" class=\"large-text\" value=\"");
        e(ctx, &esc_attr(ctx, &value));
        e(ctx, "\" />\n\t</p>\n\t\t");
    }
}
