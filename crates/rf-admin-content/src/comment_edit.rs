//! `wp-admin/comment.php?action=editcomment` (`edit-form-comment.php`) and
//! `action=editedcomment` (`edit_comment()`), plus `get_comment_to_edit()` and
//! `touch_time()` (wp-admin/includes/comment.php, template.php).
//!
//! rf-admin owns `comment.php` and calls [`comment_edit_screen`] through
//! `rf_admin::slots::AdminSlots::comment_edit_screen` after its own bootstrap and the
//! trashed-post check.

use crate::util::*;
use rf_admin::bootstrap::{check_admin_referer, die, finish, redirect_exit};
use rf_admin::header::{admin_footer, admin_header};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, WpError, json};
use rf_models::comments::comment_to_value;
use rf_models::types::Comment;

/// `get_comment_to_edit( $id )`.
pub fn get_comment_to_edit(ctx: &Ctx, id: u64) -> RfResult<Option<Comment>> {
    let Some(mut c) = rf_models::comments::get_comment(ctx, id)? else { return Ok(None) };
    c.comment_content = rf_formatting::escape::format_to_edit(ctx, &c.comment_content, false);
    c.comment_content = apply_filters_str(ctx, "comment_edit_pre", c.comment_content.clone(), &[]);
    c.comment_author = rf_formatting::escape::format_to_edit(ctx, &c.comment_author, false);
    c.comment_author_email = rf_formatting::escape::format_to_edit(ctx, &c.comment_author_email, false);
    c.comment_author_url = rf_formatting::escape::format_to_edit(ctx, &c.comment_author_url, false);
    c.comment_author_url = esc_url(ctx, &c.comment_author_url);
    Ok(Some(c))
}

/// What `touch_time()` edits: a post (`$for_post`) or a comment date.
pub enum TouchTarget<'a> {
    /// `touch_time( $edit, 1, ... )` on the global post.
    Post(&'a rf_models::types::Post),
    /// `touch_time( $edit, 0, ... )` on the global comment (its `comment_date`).
    Comment(&'a str),
}

/// `touch_time( $edit, $for_post, $tab_index, $multi )` (echoes).
pub fn touch_time(ctx: &Ctx, edit: bool, target: TouchTarget<'_>, tab_index: i64, multi: bool) {
    let mut edit = edit;
    let post_date = match &target {
        TouchTarget::Post(p) => {
            edit = !(matches!(p.post_status.as_str(), "draft" | "pending")
                && (p.post_date_gmt.is_empty() || p.post_date_gmt == "0000-00-00 00:00:00"));
            p.post_date.clone()
        }
        TouchTarget::Comment(d) => d.to_string(),
    };
    let tab_index_attribute = if tab_index > 0 { format!(" tabindex=\"{tab_index}\"") } else { String::new() };
    let ct = |f: &str| rf_l10n::current_time(ctx, f, false);
    let md = |f: &str| rf_l10n::mysql2date(ctx, f, &post_date, false).unwrap_or_default();
    let pick = |f: &str| if edit { md(f) } else { ct(f) };
    let (jj, mm, aa, hh, mn, ss) = (pick("d"), pick("m"), pick("Y"), pick("H"), pick("i"), pick("s"));
    let (cur_jj, cur_mm, cur_aa, cur_hh, cur_mn) = (ct("d"), ct("m"), ct("Y"), ct("H"), ct("i"));
    let locale = rf_l10n::wp_locale(ctx);
    let id = |name: &str| if multi { String::new() } else { format!("id=\"{name}\" ") };
    let mut month = format!(
        "<label><span class=\"screen-reader-text\">{}</span><select class=\"form-required\" {}name=\"mm\"{tab_index_attribute}>\n",
        __(ctx, "Month"),
        id("mm")
    );
    for i in 1..13 {
        let monthnum = rf_l10n::zeroise(i, 2);
        let monthtext = locale.get_month_abbrev(locale.get_month(i)).to_string();
        month.push_str(&format!(
            "\t\t\t<option value=\"{monthnum}\" data-text=\"{monthtext}\" {}>",
            rf_admin::util::checked_selected_helper(&monthnum, &mm, "selected")
        ));
        month.push_str(&sprintf(&__(ctx, "%1$s-%2$s"), &[&monthnum, &monthtext]));
        month.push_str("</option>\n");
    }
    month.push_str("</select></label>");
    let field = |label: &str, name: &str, value: &str, size: u8| {
        format!(
            "<label><span class=\"screen-reader-text\">{}</span><input type=\"text\" {}name=\"{name}\" value=\"{value}\" size=\"{size}\" maxlength=\"{size}\"{tab_index_attribute} autocomplete=\"off\" class=\"form-required\" inputmode=\"numeric\" /></label>",
            __(ctx, label),
            id(name)
        )
    };
    let day = field("Day", "jj", &jj, 2);
    let year = field("Year", "aa", &aa, 4);
    let hour = field("Hour", "hh", &hh, 2);
    let minute = field("Minute", "mn", &mn, 2);
    ctx.echo("<div class=\"timestamp-wrap\">");
    ctx.echo(&sprintf(&__(ctx, "%1$s %2$s, %3$s at %4$s:%5$s"), &[&month, &day, &year, &hour, &minute]));
    ctx.echo(&format!("</div><input type=\"hidden\" id=\"ss\" name=\"ss\" value=\"{ss}\" />"));
    if multi {
        return;
    }
    ctx.echo("\n\n");
    for (unit, value, curr) in [("mm", &mm, &cur_mm), ("jj", &jj, &cur_jj), ("aa", &aa, &cur_aa), ("hh", &hh, &cur_hh), ("mn", &mn, &cur_mn)] {
        ctx.echo(&format!("<input type=\"hidden\" id=\"hidden_{unit}\" name=\"hidden_{unit}\" value=\"{value}\" />\n"));
        ctx.echo(&format!("<input type=\"hidden\" id=\"cur_{unit}\" name=\"cur_{unit}\" value=\"{curr}\" />\n"));
    }
    ctx.echo(&format!(
        "\n<p>\n<a href=\"#edit_timestamp\" class=\"save-timestamp hide-if-no-js button\">{}</a>\n<a href=\"#edit_timestamp\" class=\"cancel-timestamp hide-if-no-js button-cancel\">{}</a>\n</p>\n\t",
        __(ctx, "OK"),
        __(ctx, "Cancel")
    ));
}

/// `comment_footer_die( $msg )`.
fn comment_footer_die(ctx: &Ctx, msg: &str) -> RfResult<Response> {
    ctx.echo(&format!("<div class='wrap'><p>{msg}</p></div>"));
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// The [`rf_admin::slots::AdminSlots::comment_edit_screen`] implementation:
/// `editcomment` (the form) and `editedcomment` (the save).
pub fn comment_edit_screen(ctx: &Ctx, action: &str) -> RfResult<Response> {
    if action == "editedcomment" {
        return editedcomment(ctx);
    }
    rf_admin::state::set_title(ctx, &__(ctx, "Edit Comment"));
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(
            ctx,
            HelpTab::new(
                "overview",
                &__(ctx, "Overview"),
                &format!(
                    "<p>{}</p><p>{}</p>",
                    __(ctx, "You can edit the information left in a comment if needed. This is often useful when you notice that a commenter has made a typographical error."),
                    __(ctx, "You can also moderate the comment from this screen using the Status box, where you can also change the timestamp of the comment.")
                ),
            ),
        );
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/comments-screen/\">Documentation on Comments</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "comment");
    admin_header(ctx)?;
    let comment_id = if req_isset(ctx, "c") { rf_core::php::absint(&json!(req(ctx, "c").unwrap_or_default())) } else { 0 };
    let comment = if comment_id > 0 || req_isset(ctx, "c") { rf_models::comments::get_comment(ctx, comment_id)? } else { None };
    let Some(comment) = comment else {
        return comment_footer_die(
            ctx,
            &(__(ctx, "Invalid comment ID.") + &sprintf(&format!(" <a href=\"%s\">{}</a>.", __(ctx, "Go back")), &["javascript:history.go(-1)"])),
        );
    };
    if !can_id(ctx, "edit_comment", comment_id) {
        return comment_footer_die(ctx, &__(ctx, "Sorry, you are not allowed to edit this comment."));
    }
    if comment.comment_approved == "trash" {
        return comment_footer_die(ctx, &__(ctx, "This comment is in the Trash. Please move it out of the Trash if you want to edit it."));
    }
    let Some(comment) = get_comment_to_edit(ctx, comment_id)? else {
        return comment_footer_die(ctx, &__(ctx, "Invalid comment ID."));
    };
    edit_form_comment(ctx, &comment)?;
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/edit-form-comment.php`.
fn edit_form_comment(ctx: &Ctx, comment: &Comment) -> RfResult<()> {
    let cid = comment.comment_id;
    let e = |s: &str| ctx.echo(s);
    e("<form name=\"post\" action=\"comment.php\" method=\"post\" id=\"post\">\n");
    e(&wp_nonce_field(ctx, &format!("update-comment_{cid}"), "_wpnonce", true));
    e(&format!("<div class=\"wrap\">\n<h1>{}</h1>\n\n<div id=\"poststuff\">\n", __(ctx, "Edit Comment")));
    e("<input type=\"hidden\" name=\"action\" value=\"editedcomment\" />\n");
    e(&format!("<input type=\"hidden\" name=\"comment_ID\" value=\"{}\" />\n", esc_attr(ctx, &cid.to_string())));
    e(&format!("<input type=\"hidden\" name=\"comment_post_ID\" value=\"{}\" />\n", esc_attr(ctx, &comment.comment_post_id.to_string())));
    e("\n<div id=\"post-body\" class=\"metabox-holder columns-2\">\n<div id=\"post-body-content\" class=\"edit-form-section edit-comment-section\">\n");
    let status = rf_models::comments::wp_get_comment_status(ctx, cid)?;
    if status == Some("approved") && comment.comment_post_id > 0 {
        let link = rf_models::comments::template::get_comment_link(ctx, comment, &json!({}))?;
        e(&format!(
            "<div class=\"inside\">\n\t<div id=\"comment-link-box\">\n\t\t<strong>{}</strong>\n\t\t<span id=\"sample-permalink\">\n\t\t\t<a href=\"{}\">\n\t\t\t\t{}\t\t\t</a>\n\t\t</span>\n\t</div>\n</div>\n",
            _x(ctx, "Permalink:", "comment"),
            esc_url(ctx, &link),
            esc_html(ctx, &link)
        ));
    }
    e(&format!(
        "<div id=\"namediv\" class=\"stuffbox\">\n<div class=\"inside\">\n<h2 class=\"edit-comment-author\">{}</h2>\n<fieldset>\n<legend class=\"screen-reader-text\">\n\t{}</legend>\n<table class=\"form-table editcomment\" role=\"presentation\">\n<tbody>\n<tr>\n\t<td class=\"first\"><label for=\"name\">{}</label></td>\n\t<td><input type=\"text\" name=\"newcomment_author\" size=\"30\" value=\"{}\" id=\"name\" /></td>\n</tr>\n<tr>\n\t<td class=\"first\"><label for=\"email\">{}</label></td>\n\t<td>\n\t\t<input type=\"text\" name=\"newcomment_author_email\" size=\"30\" class=\"code\" value=\"{}\" id=\"email\" />\n\t</td>\n</tr>\n<tr>\n\t<td class=\"first\"><label for=\"newcomment_author_url\">{}</label></td>\n\t<td>\n\t\t<input type=\"text\" id=\"newcomment_author_url\" name=\"newcomment_author_url\" size=\"30\" class=\"code\" value=\"{}\" />\n\t</td>\n</tr>\n</tbody>\n</table>\n</fieldset>\n</div>\n</div>\n\n",
        __(ctx, "Author"),
        __(ctx, "Comment Author"),
        __(ctx, "Name"),
        esc_attr(ctx, &comment.comment_author),
        __(ctx, "Email"),
        esc_attr(ctx, &comment.comment_author_email),
        __(ctx, "URL"),
        esc_url(ctx, &comment.comment_author_url)
    ));
    e(&format!("<div id=\"postdiv\" class=\"postarea\">\n<label for=\"content\" class=\"screen-reader-text\">\n\t{}</label>\n", __(ctx, "Comment")));
    rf_admin::editor::wp_editor(
        ctx,
        &comment.comment_content,
        "content",
        &json!({"media_buttons": false, "tinymce": false, "quicktags": {"buttons": "strong,em,link,block,del,ins,img,ul,ol,li,code,close"}}),
    );
    e(&wp_nonce_field(ctx, "closedpostboxes", "closedpostboxesnonce", false));
    e("</div>\n</div><!-- /post-body-content -->\n\n");
    e(&format!(
        "<div id=\"postbox-container-1\" class=\"postbox-container\">\n<div id=\"submitdiv\" class=\"stuffbox\" >\n<h2>{}</h2>\n<div class=\"inside\">\n<div class=\"submitbox\" id=\"submitcomment\">\n<div id=\"minor-publishing\">\n\n<div id=\"misc-publishing-actions\">\n\n<div class=\"misc-pub-section misc-pub-comment-status\" id=\"comment-status\">\n{} <span id=\"comment-status-display\">\n",
        __(ctx, "Save"),
        __(ctx, "Status:")
    ));
    match comment.comment_approved.as_str() {
        "1" => e(&__(ctx, "Approved")),
        "0" => e(&__(ctx, "Pending")),
        "spam" => e(&__(ctx, "Spam")),
        _ => {}
    }
    let ap = comment.comment_approved.as_str();
    e(&format!(
        "</span>\n\n<fieldset id=\"comment-status-radio\">\n<legend class=\"screen-reader-text\">\n\t{}</legend>\n<label><input type=\"radio\"{} name=\"comment_status\" value=\"1\" />{}</label><br />\n<label><input type=\"radio\"{} name=\"comment_status\" value=\"0\" />{}</label><br />\n<label><input type=\"radio\"{} name=\"comment_status\" value=\"spam\" />{}</label>\n</fieldset>\n</div><!-- .misc-pub-section -->\n\n<div class=\"misc-pub-section curtime misc-pub-curtime\">\n",
        __(ctx, "Comment status"),
        checked(ap, "1"),
        _x(ctx, "Approved", "comment status"),
        checked(ap, "0"),
        _x(ctx, "Pending", "comment status"),
        checked(ap, "spam"),
        _x(ctx, "Spam", "comment status")
    ));
    let ts = rf_l10n::strtotime(&comment.comment_date, ctx.time());
    let submitted = sprintf(
        &__(ctx, "%1$s at %2$s"),
        &[
            &rf_l10n::date_i18n(ctx, &_x(ctx, "M j, Y", "publish box date format"), Some(ts.unwrap_or(0)), false),
            &rf_l10n::date_i18n(ctx, &_x(ctx, "H:i", "publish box time format"), Some(ts.unwrap_or(0)), false),
        ],
    );
    e("<span id=\"timestamp\">\n");
    e(&sprintf(&__(ctx, "Submitted on: %s"), &[&format!("<b>{submitted}</b>")]));
    e(&format!(
        "</span>\n<a href=\"#edit_timestamp\" class=\"edit-timestamp hide-if-no-js\"><span aria-hidden=\"true\">{}</span> <span class=\"screen-reader-text\">\n\t{}</span></a>\n<fieldset id='timestampdiv' class='hide-if-js'>\n<legend class=\"screen-reader-text\">\n\t{}</legend>\n",
        __(ctx, "Edit"),
        __(ctx, "Edit date and time"),
        __(ctx, "Date and time")
    ));
    touch_time(ctx, true, TouchTarget::Comment(&comment.comment_date), 0, false);
    e("</fieldset>\n</div>\n\n");
    let post_id = comment.comment_post_id;
    let post_link = if can_id(ctx, "edit_post", post_id) {
        format!(
            "<a href='{}'>{}</a>",
            esc_url(ctx, &get_edit_post_link(ctx, post_id, "display").unwrap_or_default()),
            esc_html(ctx, &get_the_title(ctx, post_id))
        )
    } else {
        esc_html(ctx, &get_the_title(ctx, post_id))
    };
    e("\n<div class=\"misc-pub-section misc-pub-response-to\">\n\t");
    e(&sprintf(&__(ctx, "In response to: %s"), &[&format!("<b>{post_link}</b>")]));
    e("</div>\n\n");

    let mut parent_display = __(ctx, "None");
    let mut parent: Option<Comment> = None;
    if comment.comment_parent > 0 {
        parent = rf_models::comments::get_comment(ctx, comment.comment_parent)?;
        if let Some(p) = &parent {
            parent_display = format!(
                "<a href=\"{}\">{}</a>",
                esc_url(ctx, &rf_models::comments::template::get_comment_link(ctx, p, &json!({}))?),
                esc_html(ctx, &rf_models::comments::template::get_comment_author(ctx, p))
            );
        }
    }
    let threading = truthy(&opt_value(ctx, "thread_comments"));
    let mut post_comments: Vec<Comment> = Vec::new();
    let mut descendants: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut subtree_height = 1i64;
    let mut depths: std::collections::HashMap<u64, i64> = std::collections::HashMap::new();
    let mut max_thread_depth = 0i64;
    if threading {
        max_thread_depth = value_intval(&opt_value(ctx, "thread_comments_depth"));
        let statuses = if comment.comment_approved == "1" { json!("approve") } else { json!(["approve", "hold"]) };
        let res = rf_models::comments::query::get_comments(
            ctx,
            &json!({"post_id": comment.comment_post_id, "type": "comment", "status": statuses, "orderby": "comment_date_gmt", "order": "DESC", "number": 100}),
        )?;
        post_comments = res.comments().into_iter().rev().collect();
        let by_id: std::collections::HashMap<u64, &Comment> = post_comments.iter().map(|c| (c.comment_id, c)).collect();
        let mut by_parent: indexmap::IndexMap<u64, Vec<u64>> = indexmap::IndexMap::new();
        for c in &post_comments {
            by_parent.entry(c.comment_parent).or_default().push(c.comment_id);
        }
        let mut level = vec![cid];
        while !level.is_empty() {
            let mut next = Vec::new();
            for l in &level {
                if let Some(children) = by_parent.get(l) {
                    for d in children {
                        descendants.insert(*d);
                        next.push(*d);
                    }
                }
            }
            if !next.is_empty() {
                subtree_height += 1;
            }
            level = next;
        }
        for c in &post_comments {
            let mut depth = 1;
            let mut anc = c.comment_parent;
            let mut guard = 0;
            while anc > 0 && by_id.contains_key(&anc) && guard < 10_000 {
                depth += 1;
                anc = by_id[&anc].comment_parent;
                guard += 1;
            }
            depths.insert(c.comment_id, depth);
        }
    }
    e("<div class=\"misc-pub-section misc-pub-reply-to\">\n<span id=\"comment-parent-display\">\n");
    e(&sprintf(&__(ctx, "In reply to: %s"), &[&format!("<b>{parent_display}</b>")]));
    e("</span>\n");
    if threading {
        e(&format!(
            "<a href=\"#edit_comment_parent\" class=\"edit-comment-parent hide-if-no-js\"><span aria-hidden=\"true\">{}</span> <span class=\"screen-reader-text\">\n\t{}</span></a>\n<fieldset id=\"comment-parent-div\" class=\"hide-if-js\">\n<legend class=\"screen-reader-text\">\n\t{}</legend>\n<label for=\"comment_parent\">{}</label>\n<select name=\"comment_parent\" id=\"comment_parent\">\n\t<option value=\"0\"{}>\n\t\t{}\t</option>\n\t",
            __(ctx, "Edit"),
            __(ctx, "Edit parent comment"),
            __(ctx, "Parent comment"),
            __(ctx, "Parent comment"),
            selected("0", &comment.comment_parent.to_string()),
            __(ctx, "None (top-level comment)")
        ));
        let mut current_parent_listed = false;
        for pc in &post_comments {
            let pid = pc.comment_id;
            if pid == cid || descendants.contains(&pid) {
                continue;
            }
            if max_thread_depth > 0 && depths.get(&pid).copied().unwrap_or(1) + subtree_height > max_thread_depth {
                continue;
            }
            if pid == comment.comment_parent {
                current_parent_listed = true;
            }
            let author = rf_models::comments::template::get_comment_author(ctx, pc);
            let label = sprintf(
                &__(ctx, "%1$s: %2$s"),
                &[&author, &rf_formatting::text::wp_html_excerpt(&rf_models::comments::template::get_comment_excerpt(ctx, pc)?, 50, Some("…"))],
            );
            e(&format!(
                "\t<option value='{pid}' data-author='{}'{}>{}</option>\n",
                esc_attr(ctx, &author),
                selected(&pid.to_string(), &comment.comment_parent.to_string()),
                esc_html(ctx, &label)
            ));
        }
        if comment.comment_parent > 0
            && !current_parent_listed
            && let Some(p) = &parent
        {
            let author = rf_models::comments::template::get_comment_author(ctx, p);
            let label = sprintf(
                &__(ctx, "%1$s: %2$s"),
                &[&author, &rf_formatting::text::wp_html_excerpt(&rf_models::comments::template::get_comment_excerpt(ctx, p)?, 50, Some("…"))],
            );
            e(&format!(
                "\t<option value='{}' data-author='{}' selected>{}</option>\n",
                comment.comment_parent,
                esc_attr(ctx, &author),
                esc_html(ctx, &label)
            ));
        }
        e(&format!(
            "</select>\n<input type=\"hidden\" id=\"hidden_comment_parent\" value=\"{}\" />\n<p>\n<a href=\"#edit_comment_parent\" class=\"save-comment-parent hide-if-no-js button\">{}</a>\n<a href=\"#edit_comment_parent\" class=\"cancel-comment-parent hide-if-no-js button-cancel\">{}</a>\n</p>\n</fieldset>\n",
            esc_attr(ctx, &comment.comment_parent.to_string()),
            __(ctx, "OK"),
            __(ctx, "Cancel")
        ));
    }
    e("</div>\n\n");
    e(&to_php_string(&apply_filters(ctx, "edit_comment_misc_actions", json!(""), &[comment_to_value(comment)])));
    e("\n</div> <!-- misc actions -->\n<div class=\"clear\"></div>\n</div>\n\n<div id=\"major-publishing-actions\">\n<div id=\"delete-action\">\n");
    let trash = empty_trash_days(ctx) != 0;
    let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
    let url = format!(
        "comment.php?action={}&amp;c={cid}&amp;_wp_original_http_referer={}",
        if trash { "trashcomment" } else { "deletecomment" },
        rf_core::util::urlencode(&referer)
    );
    e(&format!(
        "<a class='submitdelete deletion' href='{}'>{}</a>\n",
        wp_nonce_url(ctx, &url, &format!("delete-comment_{cid}")),
        if trash { __(ctx, "Move to Trash") } else { __(ctx, "Delete Permanently") }
    ));
    e("</div>\n<div id=\"publishing-action\">\n");
    rf_admin::template::submit_button(ctx, &__(ctx, "Update"), "primary large", "save", false, None);
    e("</div>\n<div class=\"clear\"></div>\n</div>\n</div>\n</div>\n</div><!-- /submitdiv -->\n</div>\n\n<div id=\"postbox-container-2\" class=\"postbox-container\">\n");
    let cv = comment_to_value(comment);
    do_action(ctx, "add_meta_boxes", &[json!("comment"), cv.clone()]);
    do_action(ctx, "add_meta_boxes_comment", std::slice::from_ref(&cv));
    rf_admin::template::do_meta_boxes(ctx, None, "normal", &cv);
    let referer = rf_auth::nonces::wp_get_referer(ctx);
    e(&format!(
        "</div>\n\n<input type=\"hidden\" name=\"c\" value=\"{}\" />\n<input type=\"hidden\" name=\"p\" value=\"{}\" />\n<input name=\"referredby\" type=\"hidden\" id=\"referredby\" value=\"{}\" />\n",
        esc_attr(ctx, &cid.to_string()),
        esc_attr(ctx, &comment.comment_post_id.to_string()),
        referer.map(|r| esc_url(ctx, &r)).unwrap_or_default()
    ));
    e(&rf_auth::nonces::wp_original_referer_field(ctx, "previous"));
    e("<input type=\"hidden\" name=\"noredir\" value=\"1\" />\n\n</div><!-- /post-body -->\n</div>\n</div>\n</form>\n\n");
    if !wp_is_mobile(ctx) {
        e("<script>\ntry{document.post.name.focus();}catch(e){}\n</script>\n\t");
    }
    Ok(())
}

/// `case 'editedcomment':` of comment.php.
fn editedcomment(ctx: &Ctx) -> RfResult<Response> {
    let comment_id = rf_core::php::absint(&json!(post(ctx, "comment_ID").unwrap_or_default()));
    let comment_post_id = rf_core::php::absint(&json!(post(ctx, "comment_post_ID").unwrap_or_default()));
    check_admin_referer(ctx, &format!("update-comment_{comment_id}"), "_wpnonce")?;
    if let Err(e) = edit_comment(ctx)? {
        return Err(die(ctx, e.get_error_message()));
    }
    let referredby = post(ctx, "referredby").unwrap_or_default();
    let base = if referredby.is_empty() || referredby == "0" { format!("edit-comments.php?p={comment_post_id}") } else { referredby };
    let location = format!("{base}#comment-{comment_id}");
    let location = apply_filters_str(ctx, "comment_edit_redirect", location, &[json!(comment_id)]);
    Err(redirect_exit(ctx, &location))
}

/// `_wp_check_comment_target_post( $comment, $post_id )`.
#[allow(clippy::result_large_err)]
pub fn _wp_check_comment_target_post(ctx: &Ctx, comment: &Comment, post_id: u64) -> Result<(), WpError> {
    let Some(p) = get_post(ctx, post_id) else {
        return Err(WpError::new("comment_post_invalid", __(ctx, "Invalid post ID.")));
    };
    let is_note = comment.comment_type.to_lowercase() == "note";
    let can_target = if is_note { can_id(ctx, "edit_post", p.id) } else { can(ctx, "moderate_comments") || can_id(ctx, "edit_post", p.id) };
    if !can_target {
        return Err(WpError::new("comment_post_invalid", __(ctx, "Sorry, you are not allowed to move this comment to that post.")));
    }
    if !is_note {
        return Ok(());
    }
    let supports = rf_models::post_types::get_all_post_type_supports(ctx, &p.post_type);
    let supports_notes = match supports.get("editor") {
        Some(Value::Array(items)) => items.iter().any(|i| i.is_object() && i.get("notes").is_some_and(truthy)),
        Some(Value::Object(items)) => items.values().any(|i| i.is_object() && i.get("notes").is_some_and(truthy)),
        _ => false,
    };
    if !supports_notes {
        return Err(WpError::new("comment_post_invalid", __(ctx, "Sorry, this post type does not support notes.")));
    }
    if p.post_status == "trash" || !can_id(ctx, "read_post", p.id) {
        return Err(WpError::new("comment_post_invalid", __(ctx, "Sorry, you are not allowed to move this comment to that post.")));
    }
    Ok(())
}

/// `edit_comment()`: reads `$_POST`. `Ok(Err(e))` is the `WP_Error` PHP returns.
pub fn edit_comment(ctx: &Ctx) -> RfResult<Result<u64, WpError>> {
    let pv = |k: &str| ctx.req.post.get(k).cloned();
    let comment_id = value_intval(&pv("comment_ID").unwrap_or(Value::Null));
    if !can_id(ctx, "edit_comment", comment_id.max(0) as u64) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit comments on this post.")));
    }
    let mut data = match ctx.req.post.clone() {
        Value::Object(m) => m,
        _ => rf_core::Map::new(),
    };
    for (from, to) in [
        ("newcomment_author", "comment_author"),
        ("newcomment_author_email", "comment_author_email"),
        ("newcomment_author_url", "comment_author_url"),
        ("comment_status", "comment_approved"),
        ("content", "comment_content"),
    ] {
        if let Some(v) = pv(from) {
            data.insert(to.into(), v);
        }
    }
    if data.contains_key("comment_ID") {
        data.insert("comment_ID".into(), json!(comment_id));
    }
    let comment = rf_models::comments::get_comment(ctx, comment_id.max(0) as u64)?;
    if let Some(c) = &comment
        && let Some(t) = pv("comment_type")
        && to_php_string(&t) != c.comment_type
    {
        return Ok(Err(WpError::new("comment_type_invalid", __(ctx, "The comment type cannot be changed."))));
    }
    let mut comment_post_id = comment.as_ref().map(|c| c.comment_post_id as i64).unwrap_or(0);
    if let Some(c) = &comment
        && let Some(t) = pv("comment_post_ID")
    {
        let target = value_intval(&t);
        data.insert("comment_post_ID".into(), json!(target));
        if target != comment_post_id {
            if let Err(e) = _wp_check_comment_target_post(ctx, c, target.max(0) as u64) {
                return Ok(Err(e));
            }
            comment_post_id = target;
        }
    }
    if let Some(p) = pv("comment_parent") {
        let comment_parent = value_intval(&p);
        data.insert("comment_parent".into(), json!(comment_parent));
        if let Some(c) = &comment
            && comment_parent != 0
            && comment_parent != c.comment_parent as i64
        {
            if !truthy(&opt_value(ctx, "thread_comments")) {
                return Ok(Err(WpError::new(
                    "comment_parent_invalid",
                    __(ctx, "The comment parent cannot be changed because threaded comments are disabled."),
                )));
            }
            if comment_parent == comment_id {
                return Ok(Err(WpError::new("comment_parent_invalid", __(ctx, "A comment cannot be a reply to itself."))));
            }
            let parent = if comment_parent > 0 { rf_models::comments::get_comment(ctx, comment_parent as u64)? } else { None };
            let parent_status = match &parent {
                Some(p) => rf_models::comments::wp_get_comment_status(ctx, p.comment_id)?,
                None => None,
            };
            let status = data.get("comment_approved").map(to_php_string).unwrap_or_else(|| c.comment_approved.clone());
            let approved = status == "1" || status == "approve";
            let invalid = match &parent {
                None => true,
                Some(p) => {
                    p.comment_post_id as i64 != comment_post_id
                        || p.comment_type != c.comment_type
                        || matches!(parent_status, Some("spam") | Some("trash"))
                        || (approved && parent_status != Some("approved"))
                }
            };
            if invalid {
                return Ok(Err(WpError::new("comment_parent_invalid", __(ctx, "Invalid parent comment."))));
            }
            let mut ancestors = std::collections::HashSet::new();
            let mut ancestor = parent.clone();
            let mut parent_depth = 1i64;
            while let Some(a) = ancestor.clone() {
                if a.comment_parent == 0 || ancestors.contains(&a.comment_id) {
                    break;
                }
                if a.comment_parent as i64 == comment_id {
                    return Ok(Err(WpError::new("comment_parent_invalid", __(ctx, "A comment cannot be a reply to one of its own replies."))));
                }
                ancestors.insert(a.comment_id);
                parent_depth += 1;
                ancestor = rf_models::comments::get_comment(ctx, a.comment_parent)?;
            }
            let max_depth = value_intval(&opt_value(ctx, "thread_comments_depth"));
            if max_depth > 0 {
                let mut subtree_height = 1i64;
                let mut level_ids: Vec<u64> = vec![comment_id.max(0) as u64];
                while !level_ids.is_empty() && parent_depth + subtree_height <= max_depth {
                    let res = rf_models::comments::query::get_comments(
                        ctx,
                        &json!({"parent__in": level_ids, "fields": "ids", "status": "any", "orderby": "none"}),
                    )?;
                    level_ids = res.ids();
                    if !level_ids.is_empty() {
                        subtree_height += 1;
                    }
                }
                if parent_depth + subtree_height > max_depth {
                    return Ok(Err(WpError::new(
                        "comment_parent_invalid",
                        __(ctx, "The comment cannot be moved there because it or its replies would exceed the maximum threading depth."),
                    )));
                }
            }
        }
    }
    for unit in ["aa", "mm", "jj", "hh", "mn"] {
        let hidden = data.get(&format!("hidden_{unit}")).map(to_php_string).unwrap_or_default();
        if !hidden.is_empty() && hidden != "0" && Some(hidden.clone()) != data.get(unit).map(to_php_string) {
            data.insert("edit_date".into(), json!("1"));
            break;
        }
    }
    if data.get("edit_date").is_some_and(truthy) {
        let g = |k: &str| data.get(k).map(to_php_string).unwrap_or_default();
        let (aa, mm, mut jj, mut hh, mut mn, mut ss) = (g("aa"), g("mm"), g("jj"), g("hh"), g("mn"), g("ss"));
        let num = |s: &str| rf_core::php::intval(s);
        if num(&jj) > 31 {
            jj = "31".into();
        }
        if num(&hh) > 23 {
            hh = (num(&hh) - 24).to_string();
        }
        if num(&mn) > 59 {
            mn = (num(&mn) - 60).to_string();
        }
        if num(&ss) > 59 {
            ss = (num(&ss) - 60).to_string();
        }
        data.insert("comment_date".into(), json!(format!("{aa}-{mm}-{jj} {hh}:{mn}:{ss}")));
    }
    rf_models::comments::wp_update_comment(ctx, &Value::Object(data), true)
}
