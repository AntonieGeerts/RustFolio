//! Comment notification e-mails: `wp_notify_postauthor()`, `wp_notify_moderator()`,
//! `wp_new_comment_notify_moderator()` and `wp_new_comment_notify_postauthor()`
//! (hooked to `comment_post`).

use crate::comments_post::get_comment_link;
use crate::mail::wp_mail;
use crate::user::{blogname_decoded, restore_locale, switch_locale_for_email};
use crate::util::{__, specialchars_decode, sprintf};
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str};
use rf_core::links::admin_url;
use rf_core::options::{get_option, get_option_or, get_option_str};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, RfResult, Value, json};
use rf_models::capabilities::user_can;
use rf_models::comments::get_comment;

/// `WP_Http::is_ip_address( $maybe_ip )`: 4 or 6, or `None`.
pub fn is_ip_address(maybe_ip: &str) -> Option<u8> {
    let re4 = regex::Regex::new(r"^(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)$").ok()?;
    if re4.is_match(maybe_ip) {
        return Some(4);
    }
    let ip = maybe_ip.trim_matches(|c| c == '[' || c == ']');
    if ip.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some(6);
    }
    None
}

/// PHP `gethostbyaddr( $ip )`. The system resolver is not available without libc
/// bindings, so this consults the `rf_gethostbyaddr` filter (for an integrator-provided
/// resolver) and `/etc/hosts`; like PHP it returns the IP itself when nothing resolves.
pub fn gethostbyaddr(ctx: &Ctx, ip: &str) -> String {
    let filtered = apply_filters(ctx, "rf_gethostbyaddr", Value::Null, &[json!(ip)]);
    if !filtered.is_null() {
        return to_php_string(&filtered);
    }
    let want: Option<std::net::IpAddr> = ip.parse().ok();
    if let (Some(want), Ok(hosts)) = (want, std::fs::read_to_string("/etc/hosts")) {
        for line in hosts.lines() {
            let line = line.split('#').next().unwrap_or("");
            let mut parts = line.split_whitespace();
            let Some(addr) = parts.next() else { continue };
            if addr.parse::<std::net::IpAddr>().ok() == Some(want)
                && let Some(name) = parts.next() {
                    return name.to_string();
                }
        }
    }
    ip.to_string()
}

fn empty_trash_days(ctx: &Ctx) -> i64 {
    ctx.cfg().constant("EMPTY_TRASH_DAYS").map(rf_core::php::intval).unwrap_or(30)
}

/// `get_edit_post_link( $post_id, 'url' )` for the note notification: the post editor URL
/// when the current user can edit the post (filter `get_edit_post_link`), else `""`.
fn get_edit_post_link_url(ctx: &Ctx, post_id: u64) -> String {
    if !rf_models::capabilities::current_user_can(ctx, "edit_post", &[json!(post_id)]) {
        return String::new();
    }
    let link = admin_url(ctx, &format!("post.php?post={post_id}&action=edit"));
    apply_filters_str(ctx, "get_edit_post_link", link, &[json!(post_id), json!("url")])
}

fn email_list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        Value::Null | Value::Bool(false) => vec![],
        other => vec![to_php_string(other)],
    }
}

/// `wp_notify_postauthor( $comment_id )` (pluggable). Hooks: `comment_notification_recipients`,
/// `comment_notification_notify_author`, `comment_notification_headers`,
/// `comment_notification_text`, `comment_notification_subject`.
pub fn wp_notify_postauthor(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    if comment.comment_post_id == 0 {
        return Ok(false);
    }
    let Some(post) = rf_models::posts::get_post(ctx, comment.comment_post_id)? else { return Ok(false) };
    let author = crate::user::auth_user(ctx, post.post_author)?;

    let mut emails: Vec<Value> = vec![];
    if let Some(a) = &author {
        emails.push(json!(a.user_email));
    }
    let emails = apply_filters(ctx, "comment_notification_recipients", Value::Array(emails), &[json!(comment.comment_id.to_string())]);
    // array_filter + array_flip (dedupe, keep first-seen order of the last occurrence keys).
    let mut list: Vec<String> = vec![];
    for e in email_list(&emails) {
        if e.is_empty() || e == "0" {
            continue;
        }
        if !list.contains(&e) {
            list.push(e);
        }
    }
    if list.is_empty() {
        return Ok(false);
    }
    let notify_author = apply_filters_bool(ctx, "comment_notification_notify_author", false, &[json!(comment.comment_id.to_string())]);
    if let Some(a) = &author {
        let remove = !notify_author
            && (comment.user_id == post.post_author
                || ctx.current_user_id() == post.post_author
                || !user_can(ctx, post.post_author, "read_post", &[json!(post.id)]));
        if remove {
            list.retain(|e| *e != a.user_email);
        }
    }
    if list.is_empty() {
        return Ok(false);
    }

    let comment_author_domain =
        if is_ip_address(&comment.comment_author_ip).is_some() { gethostbyaddr(ctx, &comment.comment_author_ip) } else { String::new() };
    let blogname = blogname_decoded(ctx);
    let comment_content = specialchars_decode(&comment.comment_content);
    let host = rf_formatting::url::wp_parse_url(&crate::util::network_home_url(ctx, ""))
        .and_then(|p| p.host)
        .unwrap_or_default();
    let wp_email = format!("wordpress@{}", host.strip_prefix("www.").unwrap_or(&host));
    let (from, reply_to) = if comment.comment_author.is_empty() {
        (
            format!("From: \"{blogname}\" <{wp_email}>"),
            (!comment.comment_author_email.is_empty()).then(|| format!("Reply-To: {}", comment.comment_author_email)),
        )
    } else {
        (
            format!("From: \"{}\" <{wp_email}>", comment.comment_author),
            (!comment.comment_author_email.is_empty())
                .then(|| format!("Reply-To: \"{0}\" <{0}>", comment.comment_author_email)),
        )
    };
    let mut message_headers = format!("{from}\nContent-Type: text/plain; charset=\"{}\"\n", get_option_str(ctx, "blog_charset"));
    if let Some(r) = reply_to {
        message_headers += &r;
        message_headers += "\n";
    }
    let message_headers = apply_filters(ctx, "comment_notification_headers", json!(message_headers), &[json!(comment.comment_id.to_string())]);

    let cid = comment.comment_id;
    for email in list {
        let switched = switch_locale_for_email(ctx, &email)?;
        let ip = comment.comment_author_ip.as_str();
        let (mut notify_message, subject) = match comment.comment_type.as_str() {
            t @ ("trackback" | "pingback") => {
                let (new_on, see_all, subj) = if t == "trackback" {
                    ("New trackback on your post \"%s\"", "You can see all trackbacks on this post here:", "[%1$s] Trackback: \"%2$s\"")
                } else {
                    ("New pingback on your post \"%s\"", "You can see all pingbacks on this post here:", "[%1$s] Pingback: \"%2$s\"")
                };
                let mut m = sprintf(&__(ctx, new_on), &[&post.post_title]) + "\r\n";
                m += &(sprintf(&__(ctx, "Website: %1$s (IP address: %2$s, %3$s)"), &[&comment.comment_author, ip, &comment_author_domain]) + "\r\n");
                m += &(sprintf(&__(ctx, "URL: %s"), &[&comment.comment_author_url]) + "\r\n");
                m += &(sprintf(&__(ctx, "Comment: %s"), &[&format!("\r\n{comment_content}")]) + "\r\n\r\n");
                m += &(__(ctx, see_all) + "\r\n");
                (m, sprintf(&__(ctx, subj), &[&blogname, &post.post_title]))
            }
            "note" => {
                let mut m = sprintf(&__(ctx, "New note on your post \"%s\""), &[&post.post_title]) + "\r\n";
                m += &(sprintf(&__(ctx, "Author: %1$s (IP address: %2$s, %3$s)"), &[&comment.comment_author, ip, &comment_author_domain]) + "\r\n");
                m += &(sprintf(&__(ctx, "Email: %s"), &[&comment.comment_author_email]) + "\r\n");
                let text = if comment_content.is_empty() || comment_content == "0" { __(ctx, "resolved/reopened") } else { comment_content.clone() };
                m += &(sprintf(&__(ctx, "Note: %s"), &[&format!("\r\n{text}")]) + "\r\n\r\n");
                m += &(__(ctx, "You can see all notes on this post here:") + "\r\n");
                (m, sprintf(&__(ctx, "[%1$s] Note: \"%2$s\""), &[&blogname, &post.post_title]))
            }
            _ => {
                let mut m = sprintf(&__(ctx, "New comment on your post \"%s\""), &[&post.post_title]) + "\r\n";
                m += &(sprintf(&__(ctx, "Author: %1$s (IP address: %2$s, %3$s)"), &[&comment.comment_author, ip, &comment_author_domain]) + "\r\n");
                m += &(sprintf(&__(ctx, "Email: %s"), &[&comment.comment_author_email]) + "\r\n");
                m += &(sprintf(&__(ctx, "URL: %s"), &[&comment.comment_author_url]) + "\r\n");
                if comment.comment_parent != 0 && user_can(ctx, post.post_author, "edit_comment", &[json!(comment.comment_parent)]) {
                    let url = admin_url(ctx, &format!("comment.php?action=editcomment&c={}#wpbody-content", comment.comment_parent));
                    m += &(sprintf(&__(ctx, "In reply to: %s"), &[&url]) + "\r\n");
                }
                m += &(sprintf(&__(ctx, "Comment: %s"), &[&format!("\r\n{comment_content}")]) + "\r\n\r\n");
                m += &(__(ctx, "You can see all comments on this post here:") + "\r\n");
                (m, sprintf(&__(ctx, "[%1$s] Comment: \"%2$s\""), &[&blogname, &post.post_title]))
            }
        };
        if comment.comment_type == "note" {
            notify_message += &(get_edit_post_link_url(ctx, comment.comment_post_id) + "\r\n");
        } else {
            notify_message += &(rf_models::posts::insert::get_permalink(ctx, &post)? + "#comments\r\n\r\n");
            let link = get_comment_link(ctx, cid, &json!({}))?;
            notify_message += &(sprintf(&__(ctx, "Permalink: %s"), &[&link]) + "\r\n");
        }
        if comment.comment_type != "note" && user_can(ctx, post.post_author, "edit_comment", &[json!(cid)]) {
            if empty_trash_days(ctx) != 0 {
                let url = admin_url(ctx, &format!("comment.php?action=trash&c={cid}#wpbody-content"));
                notify_message += &(sprintf(&__(ctx, "Trash it: %s"), &[&url]) + "\r\n");
            } else {
                let url = admin_url(ctx, &format!("comment.php?action=delete&c={cid}#wpbody-content"));
                notify_message += &(sprintf(&__(ctx, "Delete it: %s"), &[&url]) + "\r\n");
            }
            let url = admin_url(ctx, &format!("comment.php?action=spam&c={cid}#wpbody-content"));
            notify_message += &(sprintf(&__(ctx, "Spam it: %s"), &[&url]) + "\r\n");
        }
        let notify_message = apply_filters_str(ctx, "comment_notification_text", &notify_message, &[json!(cid.to_string())]);
        let subject = apply_filters_str(ctx, "comment_notification_subject", &subject, &[json!(cid.to_string())]);
        wp_mail(ctx, &json!(email), &specialchars_decode(&subject), &notify_message, &message_headers, &json!([]));
        restore_locale(ctx, switched);
    }
    Ok(true)
}

/// `wp_notify_moderator( $comment_id )` (pluggable). Hooks: `notify_moderator`,
/// `comment_moderation_recipients`, `comment_moderation_headers`, `comment_moderation_text`,
/// `comment_moderation_subject`.
pub fn wp_notify_moderator(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let maybe_notify = get_option(ctx, "moderation_notify");
    let maybe_notify = apply_filters(ctx, "notify_moderator", maybe_notify, &[json!(comment_id)]);
    if !truthy(&maybe_notify) {
        return Ok(true);
    }
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(true) };
    let Some(post) = rf_models::posts::get_post(ctx, comment.comment_post_id)? else { return Ok(true) };
    let user = crate::user::auth_user(ctx, post.post_author)?;
    let admin_email = get_option_str(ctx, "admin_email");
    let mut emails = vec![json!(admin_email)];
    if let Some(u) = &user
        && user_can(ctx, u.id, "edit_comment", &[json!(comment_id)])
            && !u.user_email.is_empty()
            && u.user_email.to_lowercase() != admin_email.to_lowercase()
        {
            emails.push(json!(u.user_email));
        }
    let comment_author_domain =
        if is_ip_address(&comment.comment_author_ip).is_some() { gethostbyaddr(ctx, &comment.comment_author_ip) } else { String::new() };
    let db = ctx.db();
    let comments_waiting: i64 = db
        .get_var(&format!("SELECT COUNT(*) FROM {} WHERE comment_approved = '0'", db.comments()), ())?
        .map(|s| rf_core::php::intval(&s))
        .unwrap_or(0);
    let blogname = blogname_decoded(ctx);
    let comment_content = specialchars_decode(&comment.comment_content);
    let emails = apply_filters(ctx, "comment_moderation_recipients", Value::Array(emails), &[json!(comment_id)]);
    let message_headers = apply_filters(ctx, "comment_moderation_headers", json!(""), &[json!(comment_id)]);
    let permalink = rf_models::posts::insert::get_permalink(ctx, &post)?;
    for email in email_list(&emails) {
        let switched = switch_locale_for_email(ctx, &email)?;
        let ip = comment.comment_author_ip.as_str();
        let mut m = match comment.comment_type.as_str() {
            t @ ("trackback" | "pingback") => {
                let (waiting, excerpt) = if t == "trackback" {
                    ("A new trackback on the post \"%s\" is waiting for your approval", "Trackback excerpt: %s")
                } else {
                    ("A new pingback on the post \"%s\" is waiting for your approval", "Pingback excerpt: %s")
                };
                let mut m = sprintf(&__(ctx, waiting), &[&post.post_title]) + "\r\n";
                m += &(permalink.clone() + "\r\n\r\n");
                m += &(sprintf(&__(ctx, "Website: %1$s (IP address: %2$s, %3$s)"), &[&comment.comment_author, ip, &comment_author_domain]) + "\r\n");
                m += &(sprintf(&__(ctx, "URL: %s"), &[&comment.comment_author_url]) + "\r\n");
                m += &(sprintf(&__(ctx, excerpt), &[&format!("\r\n{comment_content}")]) + "\r\n\r\n");
                m
            }
            _ => {
                let mut m = sprintf(&__(ctx, "A new comment on the post \"%s\" is waiting for your approval"), &[&post.post_title]) + "\r\n";
                m += &(permalink.clone() + "\r\n\r\n");
                m += &(sprintf(&__(ctx, "Author: %1$s (IP address: %2$s, %3$s)"), &[&comment.comment_author, ip, &comment_author_domain]) + "\r\n");
                m += &(sprintf(&__(ctx, "Email: %s"), &[&comment.comment_author_email]) + "\r\n");
                m += &(sprintf(&__(ctx, "URL: %s"), &[&comment.comment_author_url]) + "\r\n");
                if comment.comment_parent != 0 {
                    let url = admin_url(ctx, &format!("comment.php?action=editcomment&c={}#wpbody-content", comment.comment_parent));
                    m += &(sprintf(&__(ctx, "In reply to: %s"), &[&url]) + "\r\n");
                }
                m += &(sprintf(&__(ctx, "Comment: %s"), &[&format!("\r\n{comment_content}")]) + "\r\n\r\n");
                m
            }
        };
        let url = admin_url(ctx, &format!("comment.php?action=approve&c={comment_id}#wpbody-content"));
        m += &(sprintf(&__(ctx, "Approve it: %s"), &[&url]) + "\r\n");
        if empty_trash_days(ctx) != 0 {
            let url = admin_url(ctx, &format!("comment.php?action=trash&c={comment_id}#wpbody-content"));
            m += &(sprintf(&__(ctx, "Trash it: %s"), &[&url]) + "\r\n");
        } else {
            let url = admin_url(ctx, &format!("comment.php?action=delete&c={comment_id}#wpbody-content"));
            m += &(sprintf(&__(ctx, "Delete it: %s"), &[&url]) + "\r\n");
        }
        let url = admin_url(ctx, &format!("comment.php?action=spam&c={comment_id}#wpbody-content"));
        m += &(sprintf(&__(ctx, "Spam it: %s"), &[&url]) + "\r\n");
        let waiting = rf_l10n::_n(
            ctx,
            "Currently %s comment is waiting for approval. Please visit the moderation panel:",
            "Currently %s comments are waiting for approval. Please visit the moderation panel:",
            comments_waiting,
            "default",
        );
        m += &(sprintf(&waiting, &[&rf_l10n::number_format_i18n(ctx, comments_waiting as f64, 0)]) + "\r\n");
        m += &(admin_url(ctx, "edit-comments.php?comment_status=moderated#wpbody-content") + "\r\n");
        let subject = sprintf(&__(ctx, "[%1$s] Please moderate: \"%2$s\""), &[&blogname, &post.post_title]);
        let m = apply_filters_str(ctx, "comment_moderation_text", &m, &[json!(comment_id)]);
        let subject = apply_filters_str(ctx, "comment_moderation_subject", &subject, &[json!(comment_id)]);
        wp_mail(ctx, &json!(email), &specialchars_decode(&subject), &m, &message_headers, &json!([]));
        restore_locale(ctx, switched);
    }
    Ok(true)
}

/// `wp_new_comment_notify_moderator( $comment_id )` (hooked to `comment_post`).
pub fn wp_new_comment_notify_moderator(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    let maybe_notify = comment.comment_approved == "0";
    let maybe_notify = apply_filters(ctx, "notify_moderator", json!(maybe_notify), &[json!(comment_id)]);
    if !truthy(&maybe_notify) {
        return Ok(false);
    }
    wp_notify_moderator(ctx, comment_id)
}

/// `wp_new_comment_notify_postauthor( $comment_id )` (hooked to `comment_post`).
pub fn wp_new_comment_notify_postauthor(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let Some(comment) = get_comment(ctx, comment_id)? else { return Ok(false) };
    let maybe_notify = if comment.comment_type == "note" {
        truthy(&get_option_or(ctx, "wp_notes_notify", json!(1)))
    } else if comment.comment_approved != "1" {
        false
    } else {
        truthy(&get_option(ctx, "comments_notify"))
    };
    let maybe_notify = apply_filters(ctx, "notify_post_author", json!(maybe_notify), &[json!(comment.comment_id)]);
    if !truthy(&maybe_notify) {
        return Ok(false);
    }
    wp_notify_postauthor(ctx, comment.comment_id)
}

/// `wp_new_comment_via_rest_notify_postauthor( $comment )` (hooked to `rest_insert_comment`):
/// notes created through the REST API notify the post author. `comment` is the `WP_Comment`
/// value the REST controller passes (only `comment_ID` / `comment_type` are read).
pub fn wp_new_comment_via_rest_notify_postauthor(ctx: &Ctx, comment: &Value) -> RfResult<()> {
    let ty = comment.get("comment_type").map(to_php_string).unwrap_or_default();
    if ty != "note" {
        return Ok(());
    }
    let id = comment.get("comment_ID").map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
    if id > 0 {
        wp_new_comment_notify_postauthor(ctx, id)?;
    }
    Ok(())
}
