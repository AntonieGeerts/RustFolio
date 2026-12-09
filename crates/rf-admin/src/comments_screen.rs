//! `wp-admin/edit-comments.php`, `wp-admin/comment.php` (moderation screens and actions),
//! `WP_Comments_List_Table` (wp-admin/includes/class-wp-comments-list-table.php), the
//! comment template helpers they use (wp-includes/comment-template.php) and
//! `wp_comment_reply()` / `wp_comment_trashnotice()` (wp-admin/includes/template.php).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::list_table::{Cell, ListTable, ListTableBase, get_views_links};
use crate::screen::{HelpTab, add_screen_option, get_current_screen};
use crate::template::{NoticeArgs, submit_button, wp_admin_notice};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{add_action, add_filter, apply_filters, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg};
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_models::comments::comment_to_value;
use rf_models::types::Comment;
use std::collections::HashMap;

// ---------------------------------------------------------------------------------------
// comment-template.php helpers
// ---------------------------------------------------------------------------------------

/// `get_comment_author( $comment )`.
pub fn get_comment_author(ctx: &Ctx, c: &Comment) -> String {
    let author = if c.comment_author.is_empty() || c.comment_author == "0" {
        match (c.user_id > 0).then(|| rf_models::users::get_userdata(ctx, c.user_id).ok().flatten()).flatten() {
            Some(u) => u.display_name,
            None => __(ctx, "Anonymous"),
        }
    } else {
        c.comment_author.clone()
    };
    to_php_string(&apply_filters(ctx, "get_comment_author", json!(author), &[json!(c.comment_id.to_string()), comment_to_value(c)]))
}

/// `comment_author( $comment )` (returns what PHP echoes).
pub fn comment_author(ctx: &Ctx, c: &Comment) -> String {
    let a = get_comment_author(ctx, c);
    to_php_string(&apply_filters(ctx, "comment_author", json!(a), &[json!(c.comment_id)]))
}

/// `get_comment_author_email( $comment )`.
pub fn get_comment_author_email(ctx: &Ctx, c: &Comment) -> String {
    to_php_string(&apply_filters(ctx, "get_comment_author_email", json!(c.comment_author_email), &[json!(c.comment_id), comment_to_value(c)]))
}

/// `comment_author_email( $comment )` (returns what PHP echoes).
pub fn comment_author_email(ctx: &Ctx, c: &Comment) -> String {
    let e = get_comment_author_email(ctx, c);
    to_php_string(&apply_filters(ctx, "author_email", json!(e), &[json!(c.comment_id)]))
}

/// `get_comment_author_url( $comment )`.
pub fn get_comment_author_url(ctx: &Ctx, c: &Comment) -> String {
    let url = if c.comment_author_url == "http://" { "" } else { c.comment_author_url.as_str() };
    let url = rf_formatting::escape::esc_url_protocols(ctx, url, &["http", "https"]);
    to_php_string(&apply_filters(ctx, "get_comment_author_url", json!(url), &[json!(c.comment_id), comment_to_value(c)]))
}

/// `comment_author_url( $comment )` (returns what PHP echoes).
pub fn comment_author_url(ctx: &Ctx, c: &Comment) -> String {
    let u = get_comment_author_url(ctx, c);
    to_php_string(&apply_filters(ctx, "comment_url", json!(u), &[json!(c.comment_id)]))
}

/// `get_comment_author_IP( $comment )`.
pub fn get_comment_author_ip(ctx: &Ctx, c: &Comment) -> String {
    to_php_string(&apply_filters(ctx, "get_comment_author_IP", json!(c.comment_author_ip), &[json!(c.comment_id), comment_to_value(c)]))
}

/// `get_comment_date( $format, $comment )`.
pub fn get_comment_date(ctx: &Ctx, format: &str, c: &Comment) -> String {
    let f = if format.is_empty() { opt(ctx, "date_format") } else { format.to_string() };
    let d = rf_l10n::date::mysql2date(ctx, &f, &c.comment_date, true).unwrap_or_default();
    to_php_string(&apply_filters(ctx, "get_comment_date", json!(d), &[json!(format), comment_to_value(c)]))
}

/// `comment_text( $comment )` (returns what PHP echoes; not a comment feed).
pub fn comment_text(ctx: &Ctx, c: &Comment) -> String {
    let cv = comment_to_value(c);
    let t = apply_filters(ctx, "get_comment_text", json!(c.comment_content), &[cv.clone(), json!([])]);
    to_php_string(&apply_filters(ctx, "comment_text", t, &[cv, json!([])]))
}

/// `$comment_alt`, `$comment_depth`, `$comment_thread_alt`.
#[derive(Default)]
struct CommentClassGlobals {
    alt: i64,
    depth: i64,
    thread_alt: i64,
}

/// `get_comment_class( $css_class, $comment, $post )`.
pub fn get_comment_class(ctx: &Ctx, css_class: &str, c: &Comment, post_id: u64) -> Vec<String> {
    let mut classes = vec![if c.comment_type.is_empty() { "comment".to_string() } else { c.comment_type.clone() }];
    if c.user_id > 0
        && let Ok(Some(user)) = rf_models::users::get_userdata(ctx, c.user_id)
    {
        classes.push("byuser".into());
        classes.push(format!("comment-author-{}", sanitize_html_class(ctx, &user.user_nicename, &c.user_id.to_string())));
        if let Ok(Some(p)) = rf_models::posts::get_post(ctx, post_id)
            && c.user_id == p.post_author
        {
            classes.push("bypostauthor".into());
        }
    }
    {
        let st = ctx.st::<CommentClassGlobals>();
        let mut g = st.borrow_mut();
        if g.depth == 0 {
            g.depth = 1;
        }
        if g.alt % 2 != 0 {
            classes.push("odd".into());
            classes.push("alt".into());
        } else {
            classes.push("even".into());
        }
        g.alt += 1;
        if g.depth == 1 {
            if g.thread_alt % 2 != 0 {
                classes.push("thread-odd".into());
                classes.push("thread-alt".into());
            } else {
                classes.push("thread-even".into());
            }
            g.thread_alt += 1;
        }
        classes.push(format!("depth-{}", g.depth));
    }
    if !css_class.is_empty() {
        classes.extend(regex::Regex::new(r"\s+").unwrap().split(css_class).map(str::to_string));
    }
    let classes: Vec<Value> = classes.iter().map(|c| json!(esc_attr(ctx, c))).collect();
    let v = apply_filters(ctx, "comment_class", Value::Array(classes), &[json!(css_class), json!(c.comment_id), comment_to_value(c), json!(post_id)]);
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `get_pending_comments_num( $post_ids )`.
pub fn get_pending_comments_num(ctx: &Ctx, post_ids: &[u64]) -> RfResult<HashMap<u64, i64>> {
    let mut out: HashMap<u64, i64> = post_ids.iter().map(|id| (*id, 0)).collect();
    if post_ids.is_empty() {
        return Ok(out);
    }
    let ids: Vec<String> = post_ids.iter().map(|i| i.to_string()).collect();
    let sql = format!(
        "SELECT comment_post_ID, COUNT(comment_ID) as num_comments FROM {}comments WHERE comment_post_ID IN ( '{}' ) AND comment_approved = '0' AND comment_type != 'note' GROUP BY comment_post_ID",
        ctx.db().prefix,
        ids.join("', '")
    );
    for r in ctx.db().get_results(&sql, ())? {
        out.insert(r.u64("comment_post_ID"), r.u64("num_comments") as i64);
    }
    Ok(out)
}

/// `_draft_or_post_title( $post )`.
pub fn draft_or_post_title(ctx: &Ctx, post_id: u64) -> String {
    let mut t = crate::links::get_the_title(ctx, post_id);
    if t.is_empty() {
        t = __(ctx, "(no title)");
    }
    esc_html(ctx, &t)
}

/// `WP_List_Table::comments_bubble( $post_id, $pending_comments )` (returns the markup).
pub fn comments_bubble(ctx: &Ctx, post_id: u64, pending: i64) -> String {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let edit_cap = if post.is_some() { "edit_post" } else { "edit_posts" };
    let pw = rf_models::posts::password::post_password_required(ctx, post_id).unwrap_or(false);
    if !can_id(ctx, edit_cap, post_id) && (pw || !can_id(ctx, "read_post", post_id)) {
        return String::new();
    }
    let approved = value_intval(&apply_filters(ctx, "get_comments_number", json!(post.as_ref().map(|p| p.comment_count).unwrap_or(0)), &[json!(post_id)]));
    let approved_n = number_format_i18n(ctx, approved);
    let pending_n = number_format_i18n(ctx, pending);
    let approved_only = sprintf(&_n(ctx, "%s comment", "%s comments", approved), &[&approved_n]);
    let approved_phrase = sprintf(&_n(ctx, "%s approved comment", "%s approved comments", approved), &[&approved_n]);
    let pending_phrase = sprintf(&_n(ctx, "%s pending comment", "%s pending comments", pending), &[&pending_n]);
    let mut out = String::new();
    let status = rf_models::posts::get_post_status(ctx, post_id).ok().flatten().unwrap_or_default();
    if approved == 0 && pending == 0 {
        out.push_str(&format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{}</span>", __(ctx, "No comments")));
    } else if approved != 0 && status == "trash" {
        out.push_str(&format!(
            "<span class=\"post-com-count post-com-count-approved\"><span class=\"comment-count-approved\" aria-hidden=\"true\">{approved_n}</span><span class=\"screen-reader-text\">{}</span></span>",
            if pending != 0 { &approved_phrase } else { &approved_only }
        ));
    } else if approved != 0 {
        let url = add_query_arg(&[("p", Some(&post_id.to_string())), ("comment_status", Some("approved"))], &admin_url(ctx, "edit-comments.php"));
        out.push_str(&format!(
            "<a href=\"{}\" class=\"post-com-count post-com-count-approved\"><span class=\"comment-count-approved\" aria-hidden=\"true\">{approved_n}</span><span class=\"screen-reader-text\">{}</span></a>",
            esc_url(ctx, &url),
            if pending != 0 { &approved_phrase } else { &approved_only }
        ));
    } else {
        out.push_str(&format!(
            "<span class=\"post-com-count post-com-count-no-comments\"><span class=\"comment-count comment-count-no-comments\" aria-hidden=\"true\">{approved_n}</span><span class=\"screen-reader-text\">{}</span></span>",
            if pending != 0 { __(ctx, "No approved comments") } else { __(ctx, "No comments") }
        ));
    }
    if pending != 0 {
        let url = add_query_arg(&[("p", Some(&post_id.to_string())), ("comment_status", Some("moderated"))], &admin_url(ctx, "edit-comments.php"));
        out.push_str(&format!(
            "<a href=\"{}\" class=\"post-com-count post-com-count-pending\"><span class=\"comment-count-pending\" aria-hidden=\"true\">{pending_n}</span><span class=\"screen-reader-text\">{pending_phrase}</span></a>",
            esc_url(ctx, &url)
        ));
    } else {
        out.push_str(&format!(
            "<span class=\"post-com-count post-com-count-pending post-com-count-no-pending\"><span class=\"comment-count comment-count-no-pending\" aria-hidden=\"true\">{pending_n}</span><span class=\"screen-reader-text\">{}</span></span>",
            if approved != 0 { __(ctx, "No pending comments") } else { __(ctx, "No comments") }
        ));
    }
    out
}

// ---------------------------------------------------------------------------------------
// WP_Comments_List_Table
// ---------------------------------------------------------------------------------------

/// The globals of edit-comments.php: `$post_id`, `$comment_status`, `$comment_type`,
/// `$search`, `$mode`.
#[derive(Default, Clone)]
pub struct CommentsGlobals {
    pub post_id: u64,
    pub comment_status: String,
    pub comment_type: String,
    pub search: String,
    pub mode: String,
}

fn globals(ctx: &Ctx) -> CommentsGlobals {
    ctx.st::<CommentsGlobals>().borrow().clone()
}

/// `WP_Comments_List_Table`.
pub struct WpCommentsListTable {
    base: ListTableBase,
    /// `$this->items`.
    pub items: Vec<Comment>,
    /// `$this->extra_items`.
    pub extra_items: Vec<Comment>,
    /// `$this->pending_count`.
    pub pending_count: HashMap<u64, i64>,
    /// `$this->checkbox`.
    pub checkbox: bool,
    user_can: bool,
    display_has_items: Option<bool>,
    nav_has_items: Option<bool>,
}

fn comments_columns(ctx: &Ctx, checkbox: bool, post_id: u64) -> IndexMap<String, String> {
    let mut c = IndexMap::new();
    if checkbox {
        c.insert("cb".into(), "<input type=\"checkbox\" />".into());
    }
    c.insert("author".into(), __(ctx, "Author"));
    c.insert("comment".into(), _x(ctx, "Comment", "column name"));
    if post_id == 0 {
        c.insert("response".into(), __(ctx, "In response to"));
    }
    c.insert("date".into(), _x(ctx, "Submitted on", "column name"));
    c
}

impl WpCommentsListTable {
    /// `WP_Comments_List_Table::__construct()` (sets the `$post_id` global, hooks
    /// `floated_admin_avatar` and `_js_vars`).
    pub fn new(ctx: &Ctx, screen: Option<&str>) -> Self {
        let post_id = req(ctx, "p").map(|p| rf_core::php::absint(&json!(p))).unwrap_or(0);
        ctx.st::<CommentsGlobals>().borrow_mut().post_id = post_id;
        ctx.st::<crate::admin_bar::EditMenuGlobals>().borrow_mut().post_id = post_id;
        if truthy(&opt_value(ctx, "show_avatars")) {
            add_filter(ctx, "comment_author", "WP_Comments_List_Table::floated_admin_avatar", 10, |ctx, name, args| {
                let id = args.first().map(value_intval).unwrap_or(0).max(0) as u64;
                let avatar = rf_models::comments::get_comment(ctx, id)
                    .ok()
                    .flatten()
                    .and_then(|c| crate::avatar::get_avatar(ctx, &crate::avatar::AvatarFor::Comment(Box::new(c)), 32, "mystery", "", &json!({})))
                    .unwrap_or_default();
                json!(format!("{avatar} {}", to_php_string(&name)))
            });
        }
        let base = ListTableBase::new(ctx, "comments", "comment", true, screen, comments_columns(ctx, true, post_id));
        let (id, sbase) = {
            let s = base.screen.borrow();
            (s.id.clone(), s.base.clone())
        };
        add_action(ctx, "admin_footer", "WP_Comments_List_Table::_js_vars", 10, move |ctx, _| {
            let args = json!({"class": "WP_Comments_List_Table", "screen": {"id": id, "base": sbase}});
            ctx.echo(&format!("<script>list_args = {};</script>\n", wp_json_encode(&args)));
        });
        WpCommentsListTable {
            base,
            items: Vec::new(),
            extra_items: Vec::new(),
            pending_count: HashMap::new(),
            checkbox: true,
            user_can: false,
            display_has_items: None,
            nav_has_items: None,
        }
    }

    /// `get_per_page( $comment_status )`.
    pub fn get_per_page(&self, ctx: &Ctx, comment_status: &str) -> i64 {
        let n = self.get_items_per_page(ctx, "edit_comments_per_page", 20);
        value_intval(&apply_filters(ctx, "comments_per_page", json!(n), &[json!(comment_status)]))
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let mode = match req(ctx, "mode").filter(|m| !m.is_empty() && m != "0") {
            Some(m) => {
                let m = if m == "excerpt" { "excerpt" } else { "list" };
                crate::usersettings::set_user_setting(ctx, "posts_list_mode", m);
                m.to_string()
            }
            None => crate::usersettings::get_user_setting(ctx, "posts_list_mode", "list"),
        };
        let mut comment_status = req(ctx, "comment_status").unwrap_or_else(|| "all".into());
        if !["all", "mine", "moderated", "approved", "spam", "trash"].contains(&comment_status.as_str()) {
            comment_status = "all".into();
        }
        let comment_type = req(ctx, "comment_type").filter(|t| !t.is_empty() && t != "0" && t != "note").unwrap_or_default();
        let search = req(ctx, "s").unwrap_or_default();
        {
            let st = ctx.st::<CommentsGlobals>();
            let mut g = st.borrow_mut();
            g.mode = mode;
            g.comment_status = comment_status.clone();
            g.comment_type = comment_type.clone();
            g.search = search.clone();
        }
        let post_id = globals(ctx).post_id;
        let post_type = req(ctx, "post_type").map(|p| sanitize_key(ctx, &p)).unwrap_or_default();
        let user_id = req(ctx, "user_id").unwrap_or_default();
        let orderby = req(ctx, "orderby").unwrap_or_default();
        let order = req(ctx, "order").unwrap_or_default();
        let per_page = self.get_per_page(ctx, &comment_status);
        let number = if req_isset(ctx, "number") { req_int(ctx, "number") } else { per_page + per_page.min(8) };
        let page = self.get_pagenum(ctx);
        let mut start = if req_isset(ctx, "start") { req_int(ctx, "start") } else { (page - 1) * per_page };
        if rf_auth::request::wp_doing_ajax(ctx) && req_isset(ctx, "offset") {
            start += req_int(ctx, "offset");
        }
        let status = match comment_status.as_str() {
            "mine" | "all" => "",
            "moderated" => "hold",
            "approved" => "approve",
            s => s,
        };
        let args = json!({
            "status": status,
            "search": search,
            "user_id": user_id,
            "offset": start,
            "number": number,
            "post_id": post_id,
            "type": comment_type,
            "type__not_in": ["note"],
            "orderby": orderby,
            "order": order,
            "post_type": post_type,
            "update_comment_post_cache": true,
        });
        let args = apply_filters(ctx, "comments_list_table_query_args", args, &[]);
        let comments = rf_models::comments::query::get_comments(ctx, &args)?.comments();
        let n = per_page.max(0) as usize;
        self.items = comments.iter().take(n).cloned().collect();
        self.extra_items = comments.iter().skip(n).cloned().collect();
        let mut ids: Vec<u64> = Vec::new();
        for c in &comments {
            if !ids.contains(&c.comment_post_id) {
                ids.push(c.comment_post_id);
            }
        }
        self.pending_count = get_pending_comments_num(ctx, &ids)?;
        let mut count_args = args.clone();
        if let Value::Object(m) = &mut count_args {
            m.insert("count".into(), json!(true));
            m.insert("offset".into(), json!(0));
            m.insert("number".into(), json!(0));
            m.insert("orderby".into(), json!("none"));
        }
        let total = rf_models::comments::query::get_comments(ctx, &count_args)?.count() as i64;
        self.set_pagination_args(ctx, total, per_page, None)
    }

    /// `comment_type_dropdown( $comment_type )` (returns the markup).
    fn comment_type_dropdown(&self, ctx: &Ctx, comment_type: &str) -> RfResult<String> {
        let types = apply_filters(ctx, "admin_comment_types_dropdown", json!({"comment": __(ctx, "Comments"), "pings": __(ctx, "Pings")}), &[]);
        let Value::Object(types) = types else { return Ok(String::new()) };
        if types.is_empty() {
            return Ok(String::new());
        }
        let mut out = format!("<label class=\"screen-reader-text\" for=\"filter-by-comment-type\">{}</label>", __(ctx, "Filter by comment type"));
        out.push_str("<select id=\"filter-by-comment-type\" name=\"comment_type\">");
        out.push_str(&format!("\t<option value=''>{}</option>", __(ctx, "All comment types")));
        for (t, label) in &types {
            let n = rf_models::comments::query::get_comments(ctx, &json!({"count": true, "orderby": "none", "type": t}))?.count();
            if n > 0 {
                out.push_str(&format!("\t<option value='{}'{}>{}</option>\n", esc_attr(ctx, t), selected(comment_type, t), esc_html(ctx, &to_php_string(label))));
            }
        }
        out.push_str("</select>");
        Ok(out)
    }

    /// `single_row( $item )`.
    pub fn single_row(&mut self, ctx: &Ctx, c: &Comment) {
        let post = (c.comment_post_id > 0).then(|| rf_models::posts::get_post(ctx, c.comment_post_id).ok().flatten()).flatten();
        let edit_cap = if post.is_some() { "edit_post" } else { "edit_posts" };
        let pw = rf_models::posts::password::post_password_required(ctx, c.comment_post_id).unwrap_or(false);
        if !can_id(ctx, edit_cap, c.comment_post_id) && (pw || !can_id(ctx, "read_post", c.comment_post_id)) {
            return;
        }
        let status = rf_models::comments::wp_get_comment_status(ctx, c.comment_id).ok().flatten().unwrap_or("");
        let class = get_comment_class(ctx, status, c, c.comment_post_id).join(" ");
        self.user_can = can_id(ctx, "edit_comment", c.comment_id);
        ctx.echo(&format!("<tr id='comment-{}' class='{class}'>", c.comment_id));
        let mut cells: IndexMap<String, String> = IndexMap::new();
        let names: Vec<String> = self.get_column_info(ctx).columns.keys().cloned().collect();
        for name in &names {
            let s = match name.as_str() {
                "cb" => self.column_cb(ctx, c),
                "comment" => self.column_comment(ctx, c),
                "author" => self.column_author(ctx, c),
                "date" => self.column_date(ctx, c),
                "response" => self.column_response(ctx, c, post.as_ref().map(|p| p.id)),
                other => ctx.capture(|| do_action(ctx, "manage_comments_custom_column", &[json!(other), json!(c.comment_id)])),
            };
            cells.insert(name.clone(), s);
        }
        let actions = self.handle_row_actions(ctx, c);
        self.single_row_columns(
            ctx,
            "",
            &mut |name, _, _, _| {
                let s = cells.get(name).cloned().unwrap_or_default();
                if name == "cb" { Cell::Cb(s) } else { Cell::Content(s) }
            },
            &mut |name, primary| if name == primary { actions.clone() } else { String::new() },
        );
        ctx.echo("</tr>\n");
    }

    /// `handle_row_actions( $item, $column_name, $primary )` for the primary column.
    fn handle_row_actions(&self, ctx: &Ctx, c: &Comment) -> String {
        if !self.user_can {
            return String::new();
        }
        let comment_status = globals(ctx).comment_status;
        let the_status = rf_models::comments::wp_get_comment_status(ctx, c.comment_id).ok().flatten().unwrap_or("");
        let id = c.comment_id;
        let approve_nonce = esc_html(ctx, &format!("_wpnonce={}", rf_auth::nonces::wp_create_nonce(ctx, &format!("approve-comment_{id}"))));
        let del_nonce = esc_html(ctx, &format!("_wpnonce={}", rf_auth::nonces::wp_create_nonce(ctx, &format!("delete-comment_{id}"))));
        let url = |action: &str, nonce: &str| format!("comment.php?action={action}&c={id}&{nonce}");
        let mut actions: IndexMap<&str, String> =
            ["approve", "unapprove", "reply", "quickedit", "edit", "spam", "unspam", "trash", "untrash", "delete"].iter().map(|k| (*k, String::new())).collect();
        let link = |href: String, lists: String, class: &str, label: String, text: String| {
            format!("<a href=\"{}\" data-wp-lists=\"{lists}\" class=\"{class}\" aria-label=\"{label}\">{text}</a>", esc_url(ctx, &href))
        };
        if !comment_status.is_empty() && comment_status != "all" {
            if the_status == "approved" {
                actions.insert("unapprove", link(url("unapprovecomment", &approve_nonce), format!("delete:the-comment-list:comment-{id}:e7e7d3:action=dim-comment&amp;new=unapproved"), "vim-u vim-destructive aria-button-if-js", esc_attr__(ctx, "Unapprove this comment"), __(ctx, "Unapprove")));
            } else if the_status == "unapproved" {
                actions.insert("approve", link(url("approvecomment", &approve_nonce), format!("delete:the-comment-list:comment-{id}:e7e7d3:action=dim-comment&amp;new=approved"), "vim-a vim-destructive aria-button-if-js", esc_attr__(ctx, "Approve this comment"), __(ctx, "Approve")));
            }
        } else {
            actions.insert("approve", link(url("approvecomment", &approve_nonce), format!("dim:the-comment-list:comment-{id}:unapproved:e7e7d3:e7e7d3:new=approved"), "vim-a aria-button-if-js", esc_attr__(ctx, "Approve this comment"), __(ctx, "Approve")));
            actions.insert("unapprove", link(url("unapprovecomment", &approve_nonce), format!("dim:the-comment-list:comment-{id}:unapproved:e7e7d3:e7e7d3:new=unapproved"), "vim-u aria-button-if-js", esc_attr__(ctx, "Unapprove this comment"), __(ctx, "Unapprove")));
        }
        if the_status != "spam" {
            actions.insert("spam", link(url("spamcomment", &del_nonce), format!("delete:the-comment-list:comment-{id}::spam=1"), "vim-s vim-destructive aria-button-if-js", esc_attr__(ctx, "Mark this comment as spam"), _x(ctx, "Spam", "verb")));
        } else {
            actions.insert("unspam", link(url("unspamcomment", &del_nonce), format!("delete:the-comment-list:comment-{id}:66cc66:unspam=1"), "vim-z vim-destructive aria-button-if-js", esc_attr__(ctx, "Restore this comment from the spam"), _x(ctx, "Not Spam", "comment")));
        }
        if the_status == "trash" {
            actions.insert("untrash", link(url("untrashcomment", &del_nonce), format!("delete:the-comment-list:comment-{id}:66cc66:untrash=1"), "vim-z vim-destructive aria-button-if-js", esc_attr__(ctx, "Restore this comment from the Trash"), __(ctx, "Restore")));
        }
        if the_status == "spam" || the_status == "trash" || rf_models::comments::empty_trash_days(ctx) == 0 {
            actions.insert("delete", link(url("deletecomment", &del_nonce), format!("delete:the-comment-list:comment-{id}::delete=1"), "delete vim-d vim-destructive aria-button-if-js", esc_attr__(ctx, "Delete this comment permanently"), __(ctx, "Delete Permanently")));
        } else {
            actions.insert("trash", link(url("trashcomment", &del_nonce), format!("delete:the-comment-list:comment-{id}::trash=1"), "delete vim-d vim-destructive aria-button-if-js", esc_attr__(ctx, "Move this comment to the Trash"), _x(ctx, "Trash", "verb")));
        }
        if the_status != "spam" && the_status != "trash" {
            actions.insert("edit", format!("<a href=\"comment.php?action=editcomment&amp;c={id}\" aria-label=\"{}\">{}</a>", esc_attr__(ctx, "Edit this comment"), __(ctx, "Edit")));
            let btn = |action: &str, class: &str, label: String, text: String| {
                format!("<button type=\"button\" data-comment-id=\"{id}\" data-post-id=\"{}\" data-action=\"{action}\" class=\"{class} button-link\" aria-expanded=\"false\" aria-label=\"{label}\">{text}</button>", c.comment_post_id)
            };
            actions.insert("quickedit", btn("edit", "vim-q comment-inline", esc_attr__(ctx, "Quick edit this comment inline"), __(ctx, "Quick&nbsp;Edit")));
            actions.insert("reply", btn("replyto", "vim-r comment-inline", esc_attr__(ctx, "Reply to this comment"), _x(ctx, "Reply", "verb")));
        }
        let filtered: rf_core::Map<String, Value> = actions.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), json!(v))).collect();
        let actions = apply_filters(ctx, "comment_row_actions", Value::Object(filtered), &[comment_to_value(c)]);
        let always_visible = crate::usersettings::get_user_setting(ctx, "posts_list_mode", "list") == "excerpt";
        let mut out = format!("<div class=\"{}\">", if always_visible { "row-actions visible" } else { "row-actions" });
        let doing_ajax = rf_auth::request::wp_doing_ajax(ctx);
        if let Value::Object(m) = actions {
            for (i, (action, link)) in m.iter().enumerate() {
                let i = i + 1;
                let sep = if ((action == "approve" || action == "unapprove") && i == 2) || i == 1 { "" } else { " | " };
                let mut action = action.clone();
                if (action == "reply" || action == "quickedit") && !doing_ajax {
                    action.push_str(" hide-if-no-js");
                } else if (action == "untrash" && the_status == "trash") || (action == "unspam" && the_status == "spam") {
                    let meta = rf_models::comments::get_comment_meta(ctx, id, "_wp_trash_meta_status", true).map(|v| to_php_string(&v)).unwrap_or_default();
                    action.push_str(if meta == "1" { " approve" } else { " unapprove" });
                }
                out.push_str(&format!("<span class='{action}'>{sep}{}</span>", to_php_string(link)));
            }
        }
        out.push_str("</div>");
        out.push_str(&format!("<button type=\"button\" class=\"toggle-row\"><span class=\"screen-reader-text\">{}</span></button>", __(ctx, "Show more details")));
        out
    }

    /// `column_cb( $item )`.
    fn column_cb(&self, ctx: &Ctx, c: &Comment) -> String {
        if !self.user_can {
            return String::new();
        }
        let id = c.comment_id;
        format!(
            "\t\t<input id=\"cb-select-{id}\" type=\"checkbox\" name=\"delete_comments[]\" value=\"{id}\" />\n\t\t<label for=\"cb-select-{id}\">\n\t\t\t<span class=\"screen-reader-text\">\n\t\t\t{}\t\t\t</span>\n\t\t</label>\n\t\t\t",
            __(ctx, "Select comment")
        )
    }

    /// `column_comment( $comment )`.
    fn column_comment(&self, ctx: &Ctx, c: &Comment) -> String {
        let mut out = format!("<div class=\"comment-author\">{}</div>", self.column_author(ctx, c));
        if c.comment_parent > 0
            && let Ok(Some(parent)) = rf_models::comments::get_comment(ctx, c.comment_parent)
        {
            let link = esc_url(ctx, &crate::ajax::get_comment_link(ctx, parent.comment_id));
            let name = get_comment_author(ctx, &parent);
            out.push_str(&sprintf(&__(ctx, "In reply to %s."), &[&format!("<a href=\"{link}\">{name}</a>")]));
        }
        out.push_str(&comment_text(ctx, c));
        if self.user_can {
            let content = to_php_string(&apply_filters(ctx, "comment_edit_pre", json!(c.comment_content), &[]));
            out.push_str(&format!(
                "\t\t<div id=\"inline-{}\" class=\"hidden\">\n\t\t\t<textarea class=\"comment\" rows=\"1\" cols=\"1\">{}</textarea>\n\t\t\t<div class=\"author-email\">{}</div>\n\t\t\t<div class=\"author\">{}</div>\n\t\t\t<div class=\"author-url\">{}</div>\n\t\t\t<div class=\"comment_status\">{}</div>\n\t\t</div>\n\t\t\t",
                c.comment_id,
                esc_textarea(ctx, &content),
                esc_html(ctx, &c.comment_author_email),
                esc_html(ctx, &c.comment_author),
                esc_url(ctx, &c.comment_author_url),
                c.comment_approved
            ));
        }
        out
    }

    /// `column_author( $comment )`.
    fn column_author(&self, ctx: &Ctx, c: &Comment) -> String {
        let comment_status = globals(ctx).comment_status;
        let author_url = get_comment_author_url(ctx, c);
        let stripped = regex::Regex::new(r"(?i)^http(s)?://(www\.)?").unwrap().replace(&author_url, "").into_owned();
        let mut display = rf_core::util::untrailingslashit(&stripped);
        if display.len() > 50 {
            display = rf_formatting::text::wp_html_excerpt(&display, 49, Some("&hellip;"));
        }
        let mut out = format!("<strong>{}</strong><br />", comment_author(ctx, c));
        if !display.is_empty() && display != "0" {
            out.push_str(&format!("<a href=\"{}\" rel=\"noopener noreferrer\">{}</a><br />", esc_url(ctx, &author_url), esc_html(ctx, &display)));
        }
        if self.user_can {
            if !c.comment_author_email.is_empty() && c.comment_author_email != "0" {
                let email = to_php_string(&apply_filters(ctx, "comment_email", json!(c.comment_author_email), &[comment_to_value(c)]));
                if !email.is_empty() && email != "0" && email != "@" {
                    out.push_str(&format!("<a href=\"{}\">{}</a><br />", esc_url(ctx, &format!("mailto:{email}")), esc_html(ctx, &email)));
                }
            }
            let ip = get_comment_author_ip(ctx, c);
            if !ip.is_empty() && ip != "0" {
                let mut ip_url = add_query_arg(&[("s", Some(&ip)), ("mode", Some("detail"))], &admin_url(ctx, "edit-comments.php"));
                if comment_status == "spam" {
                    ip_url = add_query_arg(&[("comment_status", Some("spam"))], &ip_url);
                }
                out.push_str(&format!("<a href=\"{}\">{}</a>", esc_url(ctx, &ip_url), esc_html(ctx, &ip)));
            }
        }
        out
    }

    /// `column_date( $comment )`.
    fn column_date(&self, ctx: &Ctx, c: &Comment) -> String {
        let submitted = sprintf(&__(ctx, "%1$s at %2$s"), &[&get_comment_date(ctx, &__(ctx, "Y/m/d"), c), &get_comment_date(ctx, &__(ctx, "g:i a"), c)]);
        let approved = rf_models::comments::wp_get_comment_status(ctx, c.comment_id).ok().flatten() == Some("approved");
        let inner = if approved && c.comment_post_id > 0 {
            format!("<a href=\"{}\">{submitted}</a>", esc_url(ctx, &crate::ajax::get_comment_link(ctx, c.comment_id)))
        } else {
            submitted
        };
        format!("<div class=\"submitted-on\">{inner}</div>")
    }

    /// `column_response( $comment )` (`$post` is the row's global post).
    fn column_response(&mut self, ctx: &Ctx, _c: &Comment, post_id: Option<u64>) -> String {
        let Some(post_id) = post_id else { return String::new() };
        let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id) else { return String::new() };
        let pending = match self.pending_count.get(&post_id) {
            Some(n) => *n,
            None => {
                let n = get_pending_comments_num(ctx, &[post_id]).ok().and_then(|m| m.get(&post_id).copied()).unwrap_or(0);
                self.pending_count.insert(post_id, n);
                n
            }
        };
        let title = esc_html(ctx, &crate::links::get_the_title(ctx, post_id));
        let post_link = if can_id(ctx, "edit_post", post_id) {
            format!("<a href='{}' class='comments-edit-item-link'>{title}</a>", crate::links::get_edit_post_link(ctx, post_id, "display").unwrap_or_default())
        } else {
            title
        };
        let mut out = String::from("<div class=\"response-links\">");
        // `wp_get_attachment_image()` thumbnails for attachments are rf-media's (not rendered).
        out.push_str(&post_link);
        let view_item = rf_models::post_types::get_post_type_object(ctx, &post.post_type).and_then(|pt| pt.label_of("view_item").map(str::to_string)).unwrap_or_default();
        out.push_str(&format!("<a href='{}' class='comments-view-item-link'>{view_item}</a>", crate::links::get_permalink(ctx, post_id)));
        out.push_str(&format!("<span class=\"post-com-count-wrapper post-com-count-{post_id}\">"));
        out.push_str(&comments_bubble(ctx, post_id, pending));
        out.push_str("</span> ");
        out.push_str("</div>");
        out
    }

    /// `display()`.
    pub fn display_table(&mut self, ctx: &Ctx) {
        ctx.echo(&wp_nonce_field(ctx, "fetch-list-WP_Comments_List_Table", "_ajax_fetch_list_nonce", true));
        if self.display_has_items.is_none() {
            let h = self.has_items();
            self.display_has_items = Some(h);
            if h {
                self.display_tablenav(ctx, "top");
            }
        }
        crate::screen::render_screen_reader_content(ctx, &self.base.screen, "heading_list", "h2");
        ctx.echo(&format!("<table class=\"wp-list-table {}\">\n\t\t", self.get_table_classes(ctx).join(" ")));
        if !get_isset(ctx, "orderby") {
            ctx.echo(&format!("<caption class=\"screen-reader-text\">{}</caption>", __(ctx, "Ordered by Comment Date, descending.")));
        } else {
            self.print_table_description(ctx);
        }
        ctx.echo("\t<thead>\n\t<tr>\n\t\t");
        self.print_column_headers(ctx, true);
        ctx.echo("\t</tr>\n\t</thead>\n\n\t<tbody id=\"the-comment-list\" data-wp-lists=\"list:comment\">\n\t\t");
        self.display_rows_or_placeholder(ctx);
        ctx.echo("\t</tbody>\n\n\t<tbody id=\"the-extra-comment-list\" data-wp-lists=\"list:comment\" style=\"display: none;\">\n\t\t");
        let items = std::mem::take(&mut self.items);
        self.items = self.extra_items.clone();
        self.display_rows_or_placeholder(ctx);
        self.items = items;
        ctx.echo("\t</tbody>\n\n\t<tfoot>\n\t<tr>\n\t\t");
        self.print_column_headers(ctx, false);
        ctx.echo("\t</tr>\n\t</tfoot>\n\n</table>\n\t\t");
        self.display_tablenav(ctx, "bottom");
    }
}

impl ListTable for WpCommentsListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        comments_columns(ctx, self.checkbox, globals(ctx).post_id)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        for c in self.items.clone() {
            self.single_row(ctx, &c);
        }
    }
    fn no_items(&self, ctx: &Ctx) {
        let s = globals(ctx).comment_status;
        ctx.echo(&match s.as_str() {
            "moderated" => __(ctx, "No comments awaiting moderation."),
            "trash" => __(ctx, "No comments found in Trash."),
            _ => __(ctx, "No comments found."),
        });
    }
    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        json!({
            "author": ["comment_author", false, __(ctx, "Author"), __(ctx, "Table ordered by Comment Author.")],
            "response": ["comment_post_ID", false, _x(ctx, "In Response To", "column name"), __(ctx, "Table ordered by Post Replied To.")],
            "date": "comment_date",
        })
    }
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "comment".into()
    }
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if req_isset(ctx, "delete_all") || req_isset(ctx, "delete_all2") {
            return Some("delete_all".into());
        }
        crate::list_table::base_current_action(ctx)
    }
    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let g = globals(ctx);
        let mut num = rf_models::comments::wp_count_comments(ctx, g.post_id).unwrap_or(json!({}));
        let statuses: Vec<(&str, &str)> = vec![
            ("all", "All <span class=\"count\">(%s)</span>"),
            ("mine", "Mine <span class=\"count\">(%s)</span>"),
            ("moderated", "Pending <span class=\"count\">(%s)</span>"),
            ("approved", "Approved <span class=\"count\">(%s)</span>"),
            ("spam", "Spam <span class=\"count\">(%s)</span>"),
            ("trash", "Trash <span class=\"count\">(%s)</span>"),
        ];
        let empty_trash = rf_models::comments::empty_trash_days(ctx) == 0;
        let mut link = admin_url(ctx, "edit-comments.php");
        if !g.comment_type.is_empty() && g.comment_type != "all" {
            link = add_query_arg(&[("comment_type", Some(&g.comment_type))], &link);
        }
        let mut links = Vec::new();
        for (status, label) in statuses {
            if status == "trash" && empty_trash {
                continue;
            }
            if status == "mine" {
                let me = current_user_id(ctx);
                let n = rf_models::comments::query::get_comments(ctx, &json!({"post_id": g.post_id, "user_id": me, "count": true, "orderby": "none"}))
                    .map(|r| r.count())
                    .unwrap_or(0);
                num["mine"] = json!(n);
                link = add_query_arg(&[("user_id", Some(&me.to_string()))], &link);
            } else {
                link = remove_query_arg(&["user_id"], &link);
            }
            if num.get(status).is_none() {
                num[status] = json!(10);
            }
            link = add_query_arg(&[("comment_status", Some(status))], &link);
            if g.post_id > 0 {
                link = add_query_arg(&[("p", Some(&g.post_id.to_string()))], &link);
            }
            let n = value_intval(&num[status]);
            let text = sprintf(
                &_nx(ctx, label, label, n, "comments"),
                &[&format!("<span class=\"{}-count\">{}</span>", if status == "moderated" { "pending" } else { status }, number_format_i18n(ctx, n))],
            );
            links.push((status.to_string(), esc_url(ctx, &link), text, status == g.comment_status));
        }
        let views = get_views_links(ctx, &links);
        let v = Value::Object(views.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        crate::screen::value_to_str_map(&apply_filters(ctx, "comment_status_links", v, &[]))
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        if !can(ctx, "moderate_comments") {
            return json!({});
        }
        let s = globals(ctx).comment_status;
        let mut a = rf_core::Map::new();
        if ["all", "approved"].contains(&s.as_str()) {
            a.insert("unapprove".into(), json!(__(ctx, "Unapprove")));
        }
        if ["all", "moderated"].contains(&s.as_str()) {
            a.insert("approve".into(), json!(__(ctx, "Approve")));
        }
        if ["all", "moderated", "approved", "trash"].contains(&s.as_str()) {
            a.insert("spam".into(), json!(_x(ctx, "Mark as spam", "comment")));
        }
        if s == "trash" {
            a.insert("untrash".into(), json!(__(ctx, "Restore")));
        } else if s == "spam" {
            a.insert("unspam".into(), json!(_x(ctx, "Not spam", "comment")));
        }
        if s == "trash" || s == "spam" || rf_models::comments::empty_trash_days(ctx) == 0 {
            a.insert("delete".into(), json!(__(ctx, "Delete permanently")));
        } else {
            a.insert("trash".into(), json!(__(ctx, "Move to Trash")));
        }
        Value::Object(a)
    }
    fn extra_tablenav(&mut self, ctx: &Ctx, which: &str) {
        let g = globals(ctx);
        if self.nav_has_items.is_none() {
            self.nav_has_items = Some(self.has_items());
        }
        ctx.echo("<div class=\"alignleft actions\">");
        if which == "top" {
            let mut output = self.comment_type_dropdown(ctx, &g.comment_type).unwrap_or_default();
            output.push_str(&ctx.capture(|| do_action(ctx, "restrict_manage_comments", &[])));
            if !output.is_empty() && self.has_items() {
                ctx.echo(&output);
                ctx.echo(&crate::template::get_submit_button_attrs(ctx, &__(ctx, "Filter"), "compact", "filter_action", false, &[("id", "post-query-submit")]));
            }
        }
        if (g.comment_status == "spam" || g.comment_status == "trash") && self.nav_has_items == Some(true) && can(ctx, "moderate_comments") {
            ctx.echo(&wp_nonce_field(ctx, "bulk-destroy", "_destroy_nonce", true));
            let title = if g.comment_status == "spam" { esc_attr__(ctx, "Empty Spam") } else { esc_attr__(ctx, "Empty Trash") };
            ctx.echo(&crate::template::get_submit_button_attrs(ctx, &title, "apply", "delete_all", false, &[]));
        }
        do_action(ctx, "manage_comments_nav", &[json!(g.comment_status), json!(which)]);
        ctx.echo("</div>");
    }
}

// ---------------------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------------------

/// `wp_comment_reply( $position, $checkbox, $mode, $table_row )`. `column_count` is
/// `$wp_list_table->get_column_count()`.
pub fn wp_comment_reply(ctx: &Ctx, position: &str, checkbox: bool, mode: &str, table_row: bool, column_count: usize) {
    let content = apply_filters(ctx, "wp_comment_reply", json!(""), &[json!({"position": position, "checkbox": checkbox, "mode": mode})]);
    if truthy(&content) {
        ctx.echo(&to_php_string(&content));
        return;
    }
    ctx.echo("<form method=\"get\">\n\t");
    if table_row {
        ctx.echo(&format!("<table style=\"display:none;\"><tbody id=\"com-reply\"><tr id=\"replyrow\" class=\"inline-edit-row\" style=\"display:none;\"><td colspan=\"{column_count}\" class=\"colspanchange\">\n"));
    } else {
        ctx.echo("<div id=\"com-reply\" style=\"display:none;\"><div id=\"replyrow\" style=\"display:none;\">\n");
    }
    ctx.echo(&format!(
        "\t<fieldset class=\"comment-reply\">\n\t<legend>\n\t\t<span class=\"hidden\" id=\"editlegend\">{}</span>\n\t\t<span class=\"hidden\" id=\"replyhead\">{}</span>\n\t\t<span class=\"hidden\" id=\"addhead\">{}</span>\n\t</legend>\n\n\t<div id=\"replycontainer\">\n\t<label for=\"replycontent\" class=\"screen-reader-text\">\n\t\t{}\t</label>\n\t",
        __(ctx, "Edit Comment"),
        __(ctx, "Reply to Comment"),
        __(ctx, "Add Comment"),
        __(ctx, "Comment")
    ));
    crate::editor::wp_editor(ctx, "", "replycontent", &json!({"media_buttons": false, "tinymce": false, "quicktags": {"buttons": "strong,em,link,block,del,ins,img,ul,ol,li,code,close"}}));
    ctx.echo(&format!(
        "\t</div>\n\n\t<div id=\"edithead\" style=\"display:none;\">\n\t\t<div class=\"inside\">\n\t\t<label for=\"author-name\">{}</label>\n\t\t<input type=\"text\" name=\"newcomment_author\" size=\"50\" value=\"\" id=\"author-name\" />\n\t\t</div>\n\n\t\t<div class=\"inside\">\n\t\t<label for=\"author-email\">{}</label>\n\t\t<input type=\"text\" name=\"newcomment_author_email\" size=\"50\" class=\"code\" value=\"\" id=\"author-email\" />\n\t\t</div>\n\n\t\t<div class=\"inside\">\n\t\t<label for=\"author-url\">{}</label>\n\t\t<input type=\"text\" id=\"author-url\" name=\"newcomment_author_url\" class=\"code\" size=\"103\" value=\"\" />\n\t\t</div>\n\t</div>\n\n\t<div id=\"replysubmit\" class=\"submit\">\n\t\t<p class=\"reply-submit-buttons\">\n\t\t\t<button type=\"button\" class=\"save button button-primary\">\n\t\t\t\t<span id=\"addbtn\" style=\"display: none;\">{}</span>\n\t\t\t\t<span id=\"savebtn\" style=\"display: none;\">{}</span>\n\t\t\t\t<span id=\"replybtn\" style=\"display: none;\">{}</span>\n\t\t\t</button>\n\t\t\t<button type=\"button\" class=\"cancel button\">{}</button>\n\t\t\t<span class=\"waiting spinner\"></span>\n\t\t</p>\n\t\t",
        __(ctx, "Name"),
        __(ctx, "Email"),
        __(ctx, "URL"),
        __(ctx, "Add Comment"),
        __(ctx, "Update Comment"),
        __(ctx, "Submit Reply"),
        __(ctx, "Cancel")
    ));
    wp_admin_notice(
        ctx,
        "<p class=\"error\"></p>",
        &NoticeArgs { kind: "error".into(), additional_classes: vec!["notice-alt".into(), "inline".into(), "hidden".into()], paragraph_wrap: false, ..Default::default() },
    );
    ctx.echo(&format!(
        "\t</div>\n\n\t<input type=\"hidden\" name=\"action\" id=\"action\" value=\"\" />\n\t<input type=\"hidden\" name=\"comment_ID\" id=\"comment_ID\" value=\"\" />\n\t<input type=\"hidden\" name=\"comment_post_ID\" id=\"comment_post_ID\" value=\"\" />\n\t<input type=\"hidden\" name=\"status\" id=\"status\" value=\"\" />\n\t<input type=\"hidden\" name=\"position\" id=\"position\" value=\"{position}\" />\n\t<input type=\"hidden\" name=\"checkbox\" id=\"checkbox\" value=\"{}\" />\n\t<input type=\"hidden\" name=\"mode\" id=\"mode\" value=\"{}\" />\n\t",
        if checkbox { 1 } else { 0 },
        esc_attr(ctx, mode)
    ));
    ctx.echo(&wp_nonce_field(ctx, "replyto-comment", "_ajax_nonce-replyto-comment", false));
    if can(ctx, "unfiltered_html") {
        ctx.echo(&wp_nonce_field(ctx, "unfiltered-html-comment", "_wp_unfiltered_html_comment", false));
    }
    ctx.echo("\t</fieldset>\n\t");
    if table_row {
        ctx.echo("</td></tr></tbody></table>\n\t");
    } else {
        ctx.echo("</div></div>\n\t");
    }
    ctx.echo("</form>\n\t");
}

/// `wp_comment_trashnotice()`.
pub fn wp_comment_trashnotice(ctx: &Ctx) {
    ctx.echo(&format!(
        "<div class=\"hidden\" id=\"trash-undo-holder\">\n\t<div class=\"trash-undo-inside\">\n\t\t{}\t\t<span class=\"undo untrash\"><a href=\"#\">{}</a></span>\n\t</div>\n</div>\n<div class=\"hidden\" id=\"spam-undo-holder\">\n\t<div class=\"spam-undo-inside\">\n\t\t{}\t\t<span class=\"undo unspam\"><a href=\"#\">{}</a></span>\n\t</div>\n</div>\n\t",
        sprintf(&__(ctx, "Comment by %s moved to the Trash."), &["<strong></strong>"]),
        __(ctx, "Undo"),
        sprintf(&__(ctx, "Comment by %s marked as spam."), &["<strong></strong>"]),
        __(ctx, "Undo")
    ));
}

/// `enqueue_comment_hotkeys_js()`.
pub fn enqueue_comment_hotkeys_js(ctx: &Ctx) {
    if to_php_string(&rf_models::users::get_user_option(ctx, "comment_shortcuts", 0)) == "true" {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery-table-hotkeys");
    }
}

// ---------------------------------------------------------------------------------------
// edit-comments.php
// ---------------------------------------------------------------------------------------

/// `wp-admin/edit-comments.php`.
pub fn edit_comments_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "edit_posts") {
        let m = format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to edit comments."));
        return Err(rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16));
    }
    let mut table = WpCommentsListTable::new(ctx, None);
    let pagenum = table.get_pagenum(ctx);
    if let Some(mut doaction) = table.current_action(ctx) {
        check_admin_referer(ctx, "bulk-comments", "_wpnonce")?;
        let ids: Vec<String>;
        if doaction == "delete_all" && req_nonempty(ctx, "pagegen_timestamp") {
            let status = req(ctx, "comment_status").unwrap_or_default();
            let time = req(ctx, "pagegen_timestamp").unwrap_or_default();
            let sql = format!("SELECT comment_ID FROM {}comments\n\t\t\t\tWHERE comment_approved = ? AND ? > comment_date_gmt", ctx.db().prefix);
            ids = ctx.db().get_col(&sql, (status, time))?;
            doaction = "delete".into();
        } else if req_isset(ctx, "delete_comments") {
            ids = req_list(ctx, "delete_comments");
            doaction = req(ctx, "action").unwrap_or_default();
        } else if req_isset(ctx, "ids") {
            ids = req(ctx, "ids").unwrap_or_default().split(',').map(|i| rf_core::php::absint(&json!(i)).to_string()).collect();
        } else if let Some(r) = rf_auth::nonces::wp_get_referer(ctx) {
            return Err(safe_redirect_exit(ctx, &r));
        } else {
            ids = Vec::new();
        }
        let (mut approved, mut unapproved, mut spammed, mut unspammed, mut trashed, mut untrashed, mut deleted) = (0, 0, 0, 0, 0, 0, 0);
        let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_else(|| ctx.request_uri());
        let mut redirect_to = remove_query_arg(&["trashed", "untrashed", "deleted", "spammed", "unspammed", "approved", "unapproved", "ids"], &referer);
        redirect_to = add_query_arg(&[("paged", Some(&pagenum.to_string()))], &redirect_to);
        rf_models::comments::wp_defer_comment_counting(ctx, Some(true))?;
        for id in &ids {
            let cid = rf_core::php::absint(&json!(id));
            if !can_id(ctx, "edit_comment", cid) {
                continue;
            }
            match doaction.as_str() {
                "approve" => {
                    let _ = rf_models::comments::wp_set_comment_status(ctx, cid, "approve", false)?;
                    approved += 1;
                }
                "unapprove" => {
                    let _ = rf_models::comments::wp_set_comment_status(ctx, cid, "hold", false)?;
                    unapproved += 1;
                }
                "spam" => {
                    rf_models::comments::wp_spam_comment(ctx, cid)?;
                    spammed += 1;
                }
                "unspam" => {
                    rf_models::comments::wp_unspam_comment(ctx, cid)?;
                    unspammed += 1;
                }
                "trash" => {
                    rf_models::comments::wp_trash_comment(ctx, cid)?;
                    trashed += 1;
                }
                "untrash" => {
                    rf_models::comments::wp_untrash_comment(ctx, cid)?;
                    untrashed += 1;
                }
                "delete" => {
                    rf_models::comments::wp_delete_comment(ctx, cid, false)?;
                    deleted += 1;
                }
                _ => {}
            }
        }
        if !["approve", "unapprove", "spam", "unspam", "trash", "delete"].contains(&doaction.as_str()) {
            let screen = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
            let ids_v: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
            redirect_to = to_php_string(&apply_filters(ctx, &format!("handle_bulk_actions-{screen}"), json!(redirect_to), &[json!(doaction), Value::Array(ids_v)]));
        }
        rf_models::comments::wp_defer_comment_counting(ctx, Some(false))?;
        for (k, n) in [("approved", approved), ("unapproved", unapproved), ("spammed", spammed), ("unspammed", unspammed), ("trashed", trashed), ("untrashed", untrashed), ("deleted", deleted)] {
            if n > 0 {
                redirect_to = add_query_arg(&[(k, Some(&n.to_string()))], &redirect_to);
            }
        }
        if trashed > 0 || spammed > 0 {
            redirect_to = add_query_arg(&[("ids", Some(&ids.join(",")))], &redirect_to);
        }
        return Err(safe_redirect_exit(ctx, &redirect_to));
    } else if get(ctx, "_wp_http_referer").is_some_and(|r| !r.is_empty() && r != "0") {
        let url = remove_query_arg(&["_wp_http_referer", "_wpnonce"], &ctx.request_uri());
        return Err(redirect_exit(ctx, &url));
    }
    table.prepare_items(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "admin-comments");
    enqueue_comment_hotkeys_js(ctx);
    let post_id = globals(ctx).post_id;
    let counts = rf_models::comments::wp_count_comments(ctx, post_id)?;
    let moderated = value_intval(&counts["moderated"]);
    let title = if post_id > 0 {
        let t = rf_formatting::text::wp_html_excerpt(&draft_or_post_title(ctx, post_id), 50, Some("&hellip;"));
        if moderated > 0 {
            sprintf(&__(ctx, "Comments (%1$s) on &#8220;%2$s&#8221;"), &[&number_format_i18n(ctx, moderated), &t])
        } else {
            sprintf(&__(ctx, "Comments on &#8220;%s&#8221;"), &[&t])
        }
    } else if moderated > 0 {
        sprintf(&__(ctx, "Comments (%s)"), &[&number_format_i18n(ctx, moderated)])
    } else {
        __(ctx, "Comments")
    };
    crate::state::set_title(ctx, &title);
    add_screen_option(ctx, "per_page", json!({}));
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!("<p>{}</p>", __(ctx, "You can manage comments made on your site similar to the way you manage posts and other content. This screen is customizable in the same ways as other management screens, and you can act on comments using the on-hover action links or the bulk actions."))));
        let help: String = [
            "A red bar on the left means the comment is waiting for you to moderate it.",
            "In the <strong>Author</strong> column, in addition to the author&#8217;s name, email address, and site URL, the commenter&#8217;s IP address is shown. Clicking on this link will show you all the comments made from this IP address.",
            "In the <strong>Comment</strong> column, hovering over any comment gives you options to approve, reply (and approve), quick edit, edit, spam mark, or trash that comment.",
            "In the <strong>In response to</strong> column, there are three elements. The text is the name of the post that inspired the comment, and links to the post editor for that entry. The View Post link leads to that post on your live site. The small bubble with the number in it shows the number of approved comments that post has received. If there are pending comments, a red notification circle with the number of pending comments is displayed. Clicking the notification circle will filter the comments screen to show only pending comments on that post.",
            "In the <strong>Submitted on</strong> column, the date and time the comment was left on your site appears. Clicking on the date/time link will take you to that comment on your live site.",
            "Many people take advantage of keyboard shortcuts to moderate their comments more quickly. Use the link to the side to learn more.",
        ]
        .iter()
        .map(|t| format!("<p>{}</p>", __(ctx, t)))
        .collect();
        s.add_help_tab(ctx, HelpTab::new("moderating-comments", &__(ctx, "Moderating Comments"), &help));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/comments-screen/\">Documentation on Comments</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/understand-comment-spam/\">Documentation on Comment Spam</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/keyboard-shortcuts-classic-editor/#keyboard-shortcuts-for-comments\">Documentation on Keyboard Shortcuts</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
        let (a, b, c) = (__(ctx, "Filter comments list"), __(ctx, "Comments list navigation"), __(ctx, "Comments list"));
        s.set_screen_reader_content(ctx, &[("heading_views", &a), ("heading_pagination", &b), ("heading_list", &c)]);
    }
    admin_header(ctx)?;
    ctx.echo("\n<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">\n");
    if post_id > 0 {
        let link = format!(
            "<a href=\"{}\">{}</a>",
            crate::links::get_edit_post_link(ctx, post_id, "display").unwrap_or_default(),
            rf_formatting::text::wp_html_excerpt(&draft_or_post_title(ctx, post_id), 50, Some("&hellip;"))
        );
        ctx.echo(&sprintf(&__(ctx, "Comments on &#8220;%s&#8221;"), &[&link]));
    } else {
        ctx.echo(&__(ctx, "Comments"));
    }
    ctx.echo("</h1>\n\n");
    if post_id > 0
        && let Ok(Some(p)) = rf_models::posts::get_post(ctx, post_id)
        && let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &p.post_type)
    {
        ctx.echo(&format!("<a href=\"{}\" class=\"comments-view-item-link\">{}</a>", crate::links::get_permalink(ctx, post_id), pt.label_of("view_item").unwrap_or_default()));
    }
    if let Some(s) = req(ctx, "s").filter(|s| !s.is_empty()) {
        ctx.echo("<span class=\"subtitle\">");
        ctx.echo(&sprintf(&__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", esc_html(ctx, &s))]));
        ctx.echo("</span>");
    }
    ctx.echo("\n<hr class=\"wp-header-end\">\n\n");
    if req_isset(ctx, "error") {
        let msg = match req_int(ctx, "error") {
            1 => __(ctx, "Invalid comment ID."),
            2 => __(ctx, "Sorry, you are not allowed to edit comments on this post."),
            _ => String::new(),
        };
        if !msg.is_empty() {
            wp_admin_notice(ctx, &msg, &NoticeArgs { id: "moderated".into(), additional_classes: vec!["error".into()], ..Default::default() });
        }
    }
    edit_comments_messages(ctx);
    ctx.echo("\n");
    table.views(ctx);
    ctx.echo("\n<form id=\"comments-form\" method=\"get\">\n\n");
    table.search_box(ctx, &__(ctx, "Search Comments"), "comment");
    ctx.echo("\n");
    if post_id > 0 {
        ctx.echo(&format!("<input type=\"hidden\" name=\"p\" value=\"{post_id}\" />\n"));
    }
    let status = globals(ctx).comment_status;
    let now = rf_l10n::date::current_time(ctx, "mysql", true);
    ctx.echo(&format!(
        "<input type=\"hidden\" name=\"comment_status\" value=\"{}\" />\n<input type=\"hidden\" name=\"pagegen_timestamp\" value=\"{}\" />\n\n<input type=\"hidden\" name=\"_total\" value=\"{}\" />\n<input type=\"hidden\" name=\"_per_page\" value=\"{}\" />\n<input type=\"hidden\" name=\"_page\" value=\"{}\" />\n\n",
        esc_attr(ctx, &status),
        esc_attr(ctx, &now),
        table.get_pagination_arg(ctx, "total_items"),
        table.get_pagination_arg(ctx, "per_page"),
        table.get_pagination_arg(ctx, "page")
    ));
    if req_isset(ctx, "paged") {
        ctx.echo(&format!("\t<input type=\"hidden\" name=\"paged\" value=\"{}\" />\n", rf_core::php::absint(&json!(req(ctx, "paged").unwrap_or_default()))));
    }
    ctx.echo("\n");
    table.display_table(ctx);
    ctx.echo("</form>\n</div>\n\n<div id=\"ajax-response\"></div>\n\n");
    let n = table.get_column_count(ctx);
    wp_comment_reply(ctx, "-1", true, "detail", true, n);
    wp_comment_trashnotice(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// The `approved`/`deleted`/`trashed`/… messages of edit-comments.php.
fn edit_comments_messages(ctx: &Ctx) {
    let keys = ["approved", "deleted", "trashed", "untrashed", "spammed", "unspammed", "same"];
    if !keys.iter().any(|k| req_isset(ctx, k)) {
        return;
    }
    let n = |k: &str| if req_isset(ctx, k) { req_int(ctx, k) } else { 0 };
    let (approved, deleted, trashed, untrashed, spammed, unspammed, same) = (n("approved"), n("deleted"), n("trashed"), n("untrashed"), n("spammed"), n("unspammed"), n("same"));
    if !(approved > 0 || deleted > 0 || trashed > 0 || untrashed > 0 || spammed > 0 || unspammed > 0 || same > 0) {
        return;
    }
    let mut messages: Vec<String> = Vec::new();
    let ids = req(ctx, "ids").unwrap_or_else(|| "0".into());
    let undo = |action: &str| {
        format!(
            " <a href=\"{}\">{}</a><br />",
            esc_url(ctx, &rf_auth::nonces::wp_nonce_url(ctx, &format!("edit-comments.php?doaction=undo&action={action}&ids={ids}"), "bulk-comments", "_wpnonce")),
            __(ctx, "Undo")
        )
    };
    if approved > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment approved.", "%s comments approved.", approved), &[&approved.to_string()]));
    }
    if spammed > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment marked as spam.", "%s comments marked as spam.", spammed), &[&spammed.to_string()]) + &undo("unspam"));
    }
    if unspammed > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment restored from the spam.", "%s comments restored from the spam.", unspammed), &[&unspammed.to_string()]));
    }
    if trashed > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment moved to the Trash.", "%s comments moved to the Trash.", trashed), &[&trashed.to_string()]) + &undo("untrash"));
    }
    if untrashed > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment restored from the Trash.", "%s comments restored from the Trash.", untrashed), &[&untrashed.to_string()]));
    }
    if deleted > 0 {
        messages.push(sprintf(&_n(ctx, "%s comment permanently deleted.", "%s comments permanently deleted.", deleted), &[&deleted.to_string()]));
    }
    if same > 0
        && let Ok(Some(c)) = rf_models::comments::get_comment(ctx, same as u64)
    {
        let edit = format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &admin_url(ctx, &format!("comment.php?action=editcomment&c={same}"))), __(ctx, "Edit comment"));
        match c.comment_approved.as_str() {
            "1" => messages.push(__(ctx, "This comment is already approved.") + &edit),
            "trash" => messages.push(
                __(ctx, "This comment is already in the Trash.")
                    + &format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &admin_url(ctx, "edit-comments.php?comment_status=trash")), __(ctx, "View Trash")),
            ),
            "spam" => messages.push(__(ctx, "This comment is already marked as spam.") + &edit),
            _ => {}
        }
    }
    wp_admin_notice(
        ctx,
        &messages.join("<br />\n"),
        &NoticeArgs { id: "moderated".into(), additional_classes: vec!["updated".into()], dismissible: true, ..Default::default() },
    );
}

// ---------------------------------------------------------------------------------------
// comment.php
// ---------------------------------------------------------------------------------------

/// `comment_footer_die( $msg )`: the message, the admin footer, exit.
fn comment_footer_die(ctx: &Ctx, msg: &str) -> RfResult<Response> {
    ctx.echo(&format!("<div class='wrap'><p>{msg}</p></div>"));
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/comment.php`: the moderation confirmation screens (`approve`, `trash`,
/// `spam`, `delete`, `cdc`, `mac`, `dt=`) and the actions (`approvecomment`, …). The
/// `editcomment` form and `editedcomment` save go through the
/// [`crate::slots::AdminSlots::comment_edit_screen`] slot (`wp_die( 'Unknown action.' )`
/// without it).
pub fn comment_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    crate::state::set_parent_file(ctx, "edit-comments.php");
    crate::state::set_submenu_file(ctx, "edit-comments.php");
    let mut action = req(ctx, "action").filter(|a| !a.is_empty() && a != "0").map(|a| sanitize_text_field(ctx, &a)).unwrap_or_default();
    if post_isset(ctx, "deletecomment") {
        action = "deletecomment".into();
    }
    if action == "cdc" {
        action = "delete".into();
    } else if action == "mac" {
        action = "approve".into();
    }
    match get(ctx, "dt").as_deref() {
        Some("spam") => action = "spam".into(),
        Some("trash") => action = "trash".into(),
        _ => {}
    }
    let (comment_id, comment) = if req_isset(ctx, "c") {
        let id = rf_core::php::absint(&json!(req(ctx, "c").unwrap_or_default()));
        let c = rf_models::comments::get_comment(ctx, id)?;
        if let Some(c) = &c
            && rf_models::posts::get_post_status(ctx, c.comment_post_id)?.as_deref() == Some("trash")
        {
            return Err(die(ctx, &__(ctx, "You cannot edit this comment because the associated post is in the Trash. Please restore the post first, then try again.")));
        }
        (id, c)
    } else {
        (0, None)
    };
    match action.as_str() {
        "editcomment" | "editedcomment" => {
            if let Some(f) = crate::slots::slots(ctx).comment_edit_screen {
                return f(ctx, &action);
            }
            Err(die(ctx, &__(ctx, "Unknown action.")))
        }
        "delete" | "approve" | "trash" | "spam" => {
            crate::state::set_title(ctx, &__(ctx, "Moderate Comment"));
            let Some(c) = comment else {
                return Err(redirect_exit(ctx, &admin_url(ctx, "edit-comments.php?error=1")));
            };
            if !can_id(ctx, "edit_comment", c.comment_id) {
                return Err(redirect_exit(ctx, &admin_url(ctx, "edit-comments.php?error=2")));
            }
            if c.comment_approved.replace('1', "approve") == action {
                return Err(redirect_exit(ctx, &admin_url(ctx, &format!("edit-comments.php?same={comment_id}"))));
            }
            admin_header(ctx)?;
            moderate_comment_screen(ctx, &action, &c);
            admin_footer(ctx);
            Ok(finish(ctx))
        }
        "deletecomment" | "trashcomment" | "untrashcomment" | "spamcomment" | "unspamcomment" | "approvecomment" | "unapprovecomment" => {
            let comment_id = rf_core::php::absint(&json!(req(ctx, "c").unwrap_or_default()));
            if action == "approvecomment" || action == "unapprovecomment" {
                check_admin_referer(ctx, &format!("approve-comment_{comment_id}"), "_wpnonce")?;
            } else {
                check_admin_referer(ctx, &format!("delete-comment_{comment_id}"), "_wpnonce")?;
            }
            let noredir = req_isset(ctx, "noredir");
            let Some(c) = rf_models::comments::get_comment(ctx, comment_id)? else {
                return comment_footer_die(ctx, &format!("{} <a href=\"edit-comments.php\">{}</a>.", __(ctx, "Invalid comment ID."), __(ctx, "Go back")));
            };
            if !can_id(ctx, "edit_comment", c.comment_id) {
                return comment_footer_die(ctx, &__(ctx, "Sorry, you are not allowed to edit comments on this post."));
            }
            let referer = rf_auth::nonces::wp_get_referer(ctx);
            let original = rf_auth::nonces::wp_get_original_referer(ctx);
            let mut redir = if let Some(r) = referer.filter(|r| !noredir && !r.contains("comment.php")) {
                r
            } else if let Some(o) = original.filter(|_| !noredir) {
                o
            } else if action == "approvecomment" || action == "unapprovecomment" {
                admin_url(ctx, &format!("edit-comments.php?p={}", c.comment_post_id))
            } else {
                admin_url(ctx, "edit-comments.php")
            };
            redir = remove_query_arg(&["spammed", "unspammed", "trashed", "untrashed", "deleted", "ids", "approved", "unapproved"], &redir);
            let id_s = comment_id.to_string();
            match action.as_str() {
                "deletecomment" => {
                    rf_models::comments::wp_delete_comment(ctx, comment_id, false)?;
                    redir = add_query_arg(&[("deleted", Some("1"))], &redir);
                }
                "trashcomment" => {
                    rf_models::comments::wp_trash_comment(ctx, comment_id)?;
                    redir = add_query_arg(&[("trashed", Some("1")), ("ids", Some(&id_s))], &redir);
                }
                "untrashcomment" => {
                    rf_models::comments::wp_untrash_comment(ctx, comment_id)?;
                    redir = add_query_arg(&[("untrashed", Some("1"))], &redir);
                }
                "spamcomment" => {
                    rf_models::comments::wp_spam_comment(ctx, comment_id)?;
                    redir = add_query_arg(&[("spammed", Some("1")), ("ids", Some(&id_s))], &redir);
                }
                "unspamcomment" => {
                    rf_models::comments::wp_unspam_comment(ctx, comment_id)?;
                    redir = add_query_arg(&[("unspammed", Some("1"))], &redir);
                }
                "approvecomment" => {
                    let _ = rf_models::comments::wp_set_comment_status(ctx, comment_id, "approve", false)?;
                    redir = add_query_arg(&[("approved", Some("1"))], &redir);
                }
                _ => {
                    let _ = rf_models::comments::wp_set_comment_status(ctx, comment_id, "hold", false)?;
                    redir = add_query_arg(&[("unapproved", Some("1"))], &redir);
                }
            }
            Err(redirect_exit(ctx, &redir))
        }
        _ => Err(die(ctx, &__(ctx, "Unknown action."))),
    }
}

/// The confirmation screen of comment.php (`delete`/`approve`/`trash`/`spam`).
fn moderate_comment_screen(ctx: &Ctx, action: &str, c: &Comment) {
    let title = __(ctx, "Moderate Comment");
    let formaction = format!("{action}comment");
    let nonce_action = format!("{}{}", if action == "approve" { "approve-comment_" } else { "delete-comment_" }, c.comment_id);
    ctx.echo(&format!("\t<div class=\"wrap\">\n\n\t<h1>{}</h1>\n\n\t\t", esc_html(ctx, &title)));
    let (caution, button) = match action {
        "spam" => (__(ctx, "You are about to mark the following comment as spam:"), _x(ctx, "Mark as spam", "comment")),
        "trash" => (__(ctx, "You are about to move the following comment to the Trash:"), __(ctx, "Move to Trash")),
        "delete" => (__(ctx, "You are about to delete the following comment:"), __(ctx, "Permanently delete comment")),
        _ => (__(ctx, "You are about to approve the following comment:"), __(ctx, "Approve comment")),
    };
    if c.comment_approved != "0" {
        let message = match c.comment_approved.as_str() {
            "1" => __(ctx, "This comment is currently approved."),
            "spam" => __(ctx, "This comment is currently marked as spam."),
            "trash" => __(ctx, "This comment is currently in the Trash."),
            _ => String::new(),
        };
        if !message.is_empty() {
            wp_admin_notice(ctx, &message, &NoticeArgs { kind: "info".into(), id: "message".into(), ..Default::default() });
        }
    }
    wp_admin_notice(ctx, &format!("<strong>{}</strong> {caution}", __(ctx, "Caution:")), &NoticeArgs { kind: "warning".into(), id: "message".into(), ..Default::default() });
    ctx.echo(&format!("\n<table class=\"form-table comment-ays\">\n<tr>\n\t<th scope=\"row\">{}</th>\n\t<td>{}</td>\n</tr>\n\t\t", __(ctx, "Author"), comment_author(ctx, c)));
    if !get_comment_author_email(ctx, c).is_empty() {
        ctx.echo(&format!("<tr>\n\t<th scope=\"row\">{}</th>\n\t<td>{}</td>\n</tr>\n", __(ctx, "Email"), comment_author_email(ctx, c)));
    }
    ctx.echo("\t\t");
    if !get_comment_author_url(ctx, c).is_empty() {
        let u = comment_author_url(ctx, c);
        ctx.echo(&format!("<tr>\n\t<th scope=\"row\">{}</th>\n\t<td><a href=\"{u}\">{u}</a></td>\n</tr>\n", __(ctx, "URL")));
    }
    ctx.echo(&format!("<tr>\n\t<th scope=\"row\">{}</th>\n\t<td>\n\t\t", __(ctx, "In response to")));
    let post_id = c.comment_post_id;
    let title_h = esc_html(ctx, &crate::links::get_the_title(ctx, post_id));
    if can_id(ctx, "edit_post", post_id) {
        ctx.echo(&format!("<a href='{}'>{title_h}</a>", esc_url(ctx, &crate::links::get_edit_post_link(ctx, post_id, "display").unwrap_or_default())));
    } else {
        ctx.echo(&title_h);
    }
    if c.comment_parent > 0 {
        let parent = rf_models::comments::get_comment(ctx, c.comment_parent).ok().flatten();
        let link = parent.as_ref().map(|p| esc_url(ctx, &crate::ajax::get_comment_link(ctx, p.comment_id))).unwrap_or_default();
        let name = parent.as_ref().map(|p| get_comment_author(ctx, p)).unwrap_or_default();
        ctx.echo(&sprintf(&format!(" | {}", __(ctx, "In reply to %s.")), &[&format!("<a href=\"{link}\">{name}</a>")]));
    }
    ctx.echo(&format!("\t</td>\n</tr>\n<tr>\n\t<th scope=\"row\">{}</th>\n\t<td>\n\t\t", __(ctx, "Submitted on")));
    let submitted = sprintf(&__(ctx, "%1$s at %2$s"), &[&get_comment_date(ctx, &__(ctx, "Y/m/d"), c), &get_comment_date(ctx, &__(ctx, "g:i a"), c)]);
    let approved = rf_models::comments::wp_get_comment_status(ctx, c.comment_id).ok().flatten() == Some("approved");
    if approved && c.comment_post_id > 0 {
        ctx.echo(&format!("<a href=\"{}\">{submitted}</a>", esc_url(ctx, &crate::ajax::get_comment_link(ctx, c.comment_id))));
    } else {
        ctx.echo(&submitted);
    }
    ctx.echo(&format!("\t</td>\n</tr>\n<tr>\n\t<th scope=\"row\">{}</th>\n\t<td class=\"comment-content\">\n\t\t", _x(ctx, "Comment", "noun")));
    ctx.echo(&comment_text(ctx, c));
    ctx.echo(&format!(
        "\t\t<p class=\"edit-comment\">\n\t\t\t<a href=\"{}\">{}</a>\n\t\t</p>\n\t</td>\n</tr>\n</table>\n\n<form action=\"comment.php\" method=\"get\" class=\"comment-ays-submit\">\n\t<p>\n\t\t",
        esc_url(ctx, &admin_url(ctx, &format!("comment.php?action=editcomment&c={}", c.comment_id))),
        esc_html__(ctx, "Edit")
    ));
    submit_button(ctx, &button, "primary", "submit", false, None);
    ctx.echo(&format!("\t\t<a href=\"{}\" class=\"button-cancel\">{}</a>\n\t</p>\n\n\t\t", esc_url(ctx, &admin_url(ctx, "edit-comments.php")), esc_html__(ctx, "Cancel")));
    ctx.echo(&wp_nonce_field(ctx, &nonce_action, "_wpnonce", true));
    ctx.echo(&format!(
        "\t<input type=\"hidden\" name=\"action\" value=\"{}\" />\n\t<input type=\"hidden\" name=\"c\" value=\"{}\" />\n\t<input type=\"hidden\" name=\"noredir\" value=\"1\" />\n</form>\n\n</div>\n\t\t",
        esc_attr(ctx, &formaction),
        c.comment_id
    ));
}
