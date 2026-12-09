//! comment-template.php (front-end parts), class-walker-comment.php and
//! theme-compat/comments.php.
//!
//! * Template tags: [`get_comment`], [`get_comment_id`], [`get_comment_date`],
//!   [`get_comment_time`], [`get_comment_text`], [`comment_text`], [`get_comments_number`],
//!   [`get_comments_number_text`], [`get_comments_link`], [`get_comment_reply_link`],
//!   [`get_post_reply_link`], [`get_cancel_comment_reply_link`], [`get_comment_id_fields`],
//!   [`comment_form_title`], [`get_comment_reply_id`] (`_get_comment_reply_id()`),
//!   [`wp_required_field_indicator`], [`wp_required_field_message`],
//!   [`wp_comment_form_unfiltered_html_nonce`].
//! * [`comment_form`], [`wp_list_comments`] with [`WalkerComment`], [`comments_template`]
//!   (+ theme-compat/comments.php, [`theme_compat_comments`]).
//!
//! Functions that echo in PHP echo into `ctx` here too, except where the doc says they
//! return the string (`comment_text`, `comment_form_title`, `wp_list_comments`).
//!
//! PHP callables in arguments: `wp_list_comments( array( 'callback' => ..., 'end-callback'
//! => ... ) )` name a callback registered with [`register_comment_callback`]; a custom
//! `walker` object is not supported (the default walker is used).
//!
//! Per-request globals (`$withcomments`, `$overridden_cpage`, `$in_comment_loop`,
//! `$wp_query->comments_by_type`) live in [`CommentsState`]; `$comment_alt`,
//! `$comment_depth`, `$comment_thread_alt` are rf-models' `CommentLoopGlobals`.

use indexmap::IndexMap;
use rf_core::hooks::{
    add_filter, apply_filters, apply_filters_str, do_action, has_action_id, remove_filter,
};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{is_numeric, to_php_string, truthy, value_intval};
use rf_core::util::{sprintf, wp_parse_args};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_models::comments::template as ct;
use rf_models::comments::{comment_from_value, comment_to_value};
use rf_models::{Comment, Post};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

fn __(ctx: &Ctx, s: &str) -> String {
    rf_l10n::__(ctx, s, "default")
}

fn _x(ctx: &Ctx, s: &str, c: &str) -> String {
    rf_l10n::_x(ctx, s, c, "default")
}

fn _n(ctx: &Ctx, s: &str, p: &str, n: i64) -> String {
    rf_l10n::_n(ctx, s, p, n, "default")
}

fn arg_s(args: &Value, k: &str) -> String {
    args.get(k).map(to_php_string).unwrap_or_default()
}

fn map_s(args: &Map<String, Value>, k: &str) -> String {
    args.get(k).map(to_php_string).unwrap_or_default()
}

/// PHP `empty( $a[ $k ] )`.
fn empty_key(args: &Map<String, Value>, k: &str) -> bool {
    !args.get(k).is_some_and(truthy)
}

/// The comment-template per-request globals (see the module docs).
#[derive(Default)]
pub struct CommentsState {
    /// `$withcomments`.
    pub withcomments: bool,
    /// `$overridden_cpage`.
    pub overridden_cpage: bool,
    /// `$in_comment_loop`.
    pub in_comment_loop: bool,
    /// `$wp_query->comments_by_type`.
    pub comments_by_type: IndexMap<String, Vec<Comment>>,
}

/// The per-request [`CommentsState`].
pub fn state(ctx: &Ctx) -> Rc<RefCell<CommentsState>> {
    ctx.st::<CommentsState>()
}

/// `$withcomments = true` (comments_template() outside single posts / pages).
pub fn set_withcomments(ctx: &Ctx, on: bool) {
    state(ctx).borrow_mut().withcomments = on;
}

/// `(ctx, comment, args, depth)` — a `wp_list_comments()` `callback` / `end-callback`
/// (echoes into `ctx`).
pub type CommentCallbackFn = Arc<dyn Fn(&Ctx, &Comment, &Map<String, Value>, i64) + Send + Sync>;

/// Named `wp_list_comments()` callbacks (App registry; see [`register_comment_callback`]).
#[derive(Default, Clone)]
pub struct CommentCallbacks {
    pub map: HashMap<String, CommentCallbackFn>,
}

/// Registers `f` under `name`; `wp_list_comments( array( 'callback' => name ) )` calls it.
pub fn register_comment_callback(b: &mut AppBuilder, name: &str, f: CommentCallbackFn) {
    b.registry::<CommentCallbacks>()
        .map
        .insert(name.to_string(), f);
}

fn comment_callback(ctx: &Ctx, name: &str) -> Option<CommentCallbackFn> {
    let f = ctx
        .reg::<CommentCallbacks>()
        .and_then(|c| c.map.get(name).cloned());
    if f.is_none() {
        tracing::warn!(
            callback = name,
            "wp_list_comments(): unknown callback (register it with rf_frontend::comments::register_comment_callback)"
        );
    }
    f
}

/// Registers the comment-template hooks of default-filters.php and fills rf-models'
/// `CommentTemplateBridges::in_comment_loop` when nothing else did.
pub fn register_hooks(b: &mut AppBuilder) {
    b.hooks.add_action(
        "comment_form",
        "wp_comment_form_unfiltered_html_nonce",
        10,
        |ctx, _| wp_comment_form_unfiltered_html_nonce(ctx),
    );
    let br = b.registry::<ct::CommentTemplateBridges>();
    if br.in_comment_loop.is_none() {
        br.in_comment_loop = Some(Arc::new(|ctx| state(ctx).borrow().in_comment_loop));
    }
}

// ---------------------------------------------------------------------------------------
// Template tags.
// ---------------------------------------------------------------------------------------

/// `get_post( $post )` (`0` = the global post).
pub fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    if id == 0 {
        return rf_query::state::global_post(ctx);
    }
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

/// `get_comment( $comment )` (`0` = the global `$comment`).
pub fn get_comment(ctx: &Ctx, id: u64) -> Option<Comment> {
    if id == 0 {
        return rf_query::state::global_comment(ctx);
    }
    rf_models::comments::get_comment(ctx, id).ok().flatten()
}

fn set_global_comment(ctx: &Ctx, c: Option<Comment>) {
    rf_query::state::with_globals_mut(ctx, |g| g.comment = c);
}

/// `get_comment_ID()`.
pub fn get_comment_id(ctx: &Ctx) -> String {
    let comment = get_comment(ctx, 0);
    let id = comment
        .as_ref()
        .map(|c| c.comment_id.to_string())
        .unwrap_or_else(|| "0".into());
    let cv = comment
        .as_ref()
        .map(comment_to_value)
        .unwrap_or(Value::Null);
    to_php_string(&apply_filters(ctx, "get_comment_ID", json!(id), &[cv]))
}

/// `mysql2date()` as the PHP value (`false` for an empty date, an int for `U` / `G`).
fn mysql2date_value(ctx: &Ctx, format: &str, date: &str, translate: bool) -> Value {
    match rf_l10n::mysql2date(ctx, format, date, translate) {
        None => Value::Bool(false),
        Some(s) if format == "U" || format == "G" => {
            s.parse::<i64>().map(|n| json!(n)).unwrap_or(json!(s))
        }
        Some(s) => json!(s),
    }
}

/// `get_comment_date( $format, $comment )`.
pub fn get_comment_date(ctx: &Ctx, format: &str, comment: &Comment) -> String {
    let fmt = if format.is_empty() || format == "0" {
        get_option_str(ctx, "date_format")
    } else {
        format.to_string()
    };
    let date = mysql2date_value(ctx, &fmt, &comment.comment_date, true);
    to_php_string(&apply_filters(
        ctx,
        "get_comment_date",
        date,
        &[json!(format), comment_to_value(comment)],
    ))
}

/// `get_comment_time( $format, $gmt, $translate, $comment )`.
pub fn get_comment_time(
    ctx: &Ctx,
    format: &str,
    gmt: bool,
    translate: bool,
    comment: &Comment,
) -> String {
    let date = if gmt {
        &comment.comment_date_gmt
    } else {
        &comment.comment_date
    };
    let fmt = if format.is_empty() || format == "0" {
        get_option_str(ctx, "time_format")
    } else {
        format.to_string()
    };
    let time = mysql2date_value(ctx, &fmt, date, translate);
    to_php_string(&apply_filters(
        ctx,
        "get_comment_time",
        time,
        &[
            json!(format),
            json!(gmt),
            json!(translate),
            comment_to_value(comment),
        ],
    ))
}

/// `get_comment_text( $comment, $args )`.
pub fn get_comment_text(ctx: &Ctx, comment: &Comment, args: &Value) -> String {
    let mut text = comment.comment_content.clone();
    if rf_query::conditionals::is_comment_feed(ctx)
        && comment.comment_parent > 0
        && let Some(parent) = get_comment(ctx, comment.comment_parent)
    {
        let parent_link = esc_url(
            ctx,
            &ct::get_comment_link(ctx, &parent, &json!({})).unwrap_or_default(),
        );
        let name = ct::get_comment_author(ctx, &parent);
        let fmt = rf_formatting::entities::ent2ncr(ctx, &__(ctx, "In reply to %s."));
        text = format!(
            "{}\n\n{text}",
            sprintf(&fmt, &[&format!("<a href=\"{parent_link}\">{name}</a>")])
        );
    }
    apply_filters_str(
        ctx,
        "get_comment_text",
        text,
        &[comment_to_value(comment), args.clone()],
    )
}

/// `comment_text( $comment, $args )` — returns what PHP echoes.
pub fn comment_text(ctx: &Ctx, comment: &Comment, args: &Value) -> String {
    let text = get_comment_text(ctx, comment, args);
    to_php_string(&apply_filters(
        ctx,
        "comment_text",
        json!(text),
        &[comment_to_value(comment), args.clone()],
    ))
}

/// `get_comments_number( $post )`: `$post->comment_count` (a numeric string, as read from
/// the database) or `0`, through the `get_comments_number` filter.
pub fn get_comments_number(ctx: &Ctx, post_id: u64) -> Value {
    let post = get_post(ctx, post_id);
    let n = post
        .as_ref()
        .map(|p| json!(p.comment_count.to_string()))
        .unwrap_or(json!(0));
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    apply_filters(ctx, "get_comments_number", n, &[json!(id)])
}

/// `get_comments_number_text( $zero, $one, $more, $post )` (`None` = PHP's `false`).
pub fn get_comments_number_text(
    ctx: &Ctx,
    zero: Option<&str>,
    one: Option<&str>,
    more: Option<&str>,
    post_id: u64,
) -> String {
    let n = value_intval(&get_comments_number(ctx, post_id));
    let text = if n > 1 {
        match more {
            None => sprintf(
                &_n(ctx, "%s Comment", "%s Comments", n),
                &[&rf_l10n::number_format_i18n(ctx, n as f64, 0)],
            ),
            Some(more) => {
                let mut more = more.to_string();
                if _x(ctx, "off", "Comment number declension: on or off") == "on" {
                    let t = regex::Regex::new(r#"<span class="screen-reader-text">.+?</span>"#)
                        .unwrap()
                        .replace_all(&more, "");
                    let t = regex::Regex::new(r"&.+?;")
                        .unwrap()
                        .replace_all(&t, "")
                        .into_owned();
                    let t = rf_formatting::text::wp_strip_all_tags(&t, false);
                    let t = t.trim_matches(|c| c == '%' || c == ' ').to_string();
                    if !t.is_empty() && !t.chars().any(|c| c.is_ascii_digit()) && more.contains('%')
                    {
                        let new_text = sprintf(&_n(ctx, "%s Comment", "%s Comments", n), &[""])
                            .trim()
                            .to_string();
                        more = more.replace(&t, &new_text);
                        if !more.contains('%') {
                            more = format!("% {more}");
                        }
                    }
                }
                more.replace('%', &rf_l10n::number_format_i18n(ctx, n as f64, 0))
            }
        }
    } else if n == 0 {
        zero.map(str::to_string)
            .unwrap_or_else(|| __(ctx, "No Comments"))
    } else {
        one.map(str::to_string)
            .unwrap_or_else(|| __(ctx, "1 Comment"))
    };
    apply_filters_str(ctx, "comments_number", text, &[json!(n)])
}

/// `get_permalink( $post )` ('' when there is no post).
fn get_permalink(ctx: &Ctx, post_id: u64) -> String {
    let arg = if post_id == 0 {
        rf_rewrite::links::PostArg::Current
    } else {
        rf_rewrite::links::PostArg::Id(post_id)
    };
    rf_rewrite::links::get_permalink(ctx, arg, false).unwrap_or_default()
}

/// `get_comments_link( $post )`.
pub fn get_comments_link(ctx: &Ctx, post_id: u64) -> String {
    let hash = if truthy(&get_comments_number(ctx, post_id)) {
        "#comments"
    } else {
        "#respond"
    };
    let link = format!("{}{hash}", get_permalink(ctx, post_id));
    apply_filters_str(ctx, "get_comments_link", link, &[json!(post_id)])
}

/// `_get_comment_reply_id( $post )`.
pub fn get_comment_reply_id(ctx: &Ctx, post_id: u64) -> u64 {
    let Some(post) = get_post(ctx, post_id) else {
        return 0;
    };
    let Some(r) = ctx.req.get.get("replytocom") else {
        return 0;
    };
    if !(r.is_string() || r.is_number()) || !is_numeric(&to_php_string(r)) {
        return 0;
    }
    let reply_to_id = value_intval(r);
    if reply_to_id <= 0 {
        return 0;
    }
    match get_comment(ctx, reply_to_id as u64) {
        Some(c)
            if value_intval(&json!(c.comment_approved)) != 0 && c.comment_post_id == post.id =>
        {
            reply_to_id as u64
        }
        _ => 0,
    }
}

/// `get_comment_reply_link( $args, $comment, $post )`; `None` for PHP's `null` / `false`.
pub fn get_comment_reply_link(
    ctx: &Ctx,
    args: &Value,
    comment: &Comment,
    post_id: Option<u64>,
) -> Option<String> {
    let defaults = json!({
        "add_below": "comment",
        "respond_id": "respond",
        "reply_text": _x(ctx, "Reply", "verb"),
        "reply_to_text": __(ctx, "Reply to %s"),
        "login_text": __(ctx, "Log in to Reply"),
        "max_depth": 0,
        "depth": 0,
        "before": "",
        "after": "",
        "show_reply_to_text": false,
    });
    let mut args = wp_parse_args(args, &defaults);
    let max_depth = value_intval(&args["max_depth"]);
    let depth = value_intval(&args["depth"]);
    args["max_depth"] = json!(max_depth);
    args["depth"] = json!(depth);
    if depth == 0 || max_depth <= depth {
        return None;
    }
    let post = get_post(
        ctx,
        post_id
            .filter(|p| *p > 0)
            .unwrap_or(comment.comment_post_id),
    )?;
    if !rf_models::comments::comments_open(ctx, post.id).unwrap_or(false) {
        return None;
    }
    let permalink = if truthy(&get_option(ctx, "page_comments")) {
        ct::get_comment_link(ctx, comment, &json!({}))
            .unwrap_or_default()
            .replace(&format!("#comment-{}", comment.comment_id), "")
    } else {
        get_permalink(ctx, post.id)
    };
    let args = apply_filters(
        ctx,
        "comment_reply_link_args",
        args,
        &[comment_to_value(comment), post.to_value()],
    );
    let s = |k: &str| arg_s(&args, k);
    let link = if truthy(&get_option(ctx, "comment_registration")) && !ctx.is_user_logged_in() {
        format!(
            "<a rel=\"nofollow\" class=\"comment-reply-login\" href=\"{}\">{}</a>",
            esc_url(
                ctx,
                &rf_core::links::wp_login_url(ctx, &get_permalink(ctx, 0), false)
            ),
            s("login_text")
        )
    } else {
        let author = ct::get_comment_author(ctx, comment);
        let reply_to = sprintf(&s("reply_to_text"), &[&author]);
        let data: [(&str, String); 5] = [
            ("commentid", comment.comment_id.to_string()),
            ("postid", post.id.to_string()),
            (
                "belowelement",
                format!("{}-{}", s("add_below"), comment.comment_id),
            ),
            ("respondelement", s("respond_id")),
            ("replyto", reply_to.clone()),
        ];
        let data_attribute_string: String = data
            .iter()
            .map(|(name, value)| format!(" data-{name}=\"{}\"", esc_attr(ctx, value)))
            .collect();
        let show_reply_to = truthy(&args["show_reply_to_text"]);
        let reply_text = if show_reply_to {
            reply_to.clone()
        } else {
            s("reply_text")
        };
        let aria_label = if show_reply_to {
            String::new()
        } else {
            reply_to
        };
        let href = rf_core::util::add_query_arg_values(
            &[
                ("replytocom", Some(json!(comment.comment_id.to_string()))),
                ("unapproved", None),
                ("moderation-hash", None),
            ],
            &permalink,
        );
        format!(
            "<a rel=\"nofollow\" class=\"comment-reply-link\" href=\"{}#{}\" {}{}>{}</a>",
            esc_url(ctx, &href),
            s("respond_id"),
            data_attribute_string.trim(),
            if aria_label.is_empty() {
                String::new()
            } else {
                format!(" aria-label=\"{}\"", esc_attr(ctx, &aria_label))
            },
            reply_text
        )
    };
    let out = format!("{}{link}{}", s("before"), s("after"));
    let r = apply_filters(
        ctx,
        "comment_reply_link",
        json!(out),
        &[args.clone(), comment_to_value(comment), post.to_value()],
    );
    if r.is_null() || r == Value::Bool(false) {
        return None;
    }
    Some(to_php_string(&r))
}

/// `get_post_reply_link( $args, $post )`; `None` when comments are closed.
pub fn get_post_reply_link(ctx: &Ctx, args: &Value, post_id: u64) -> Option<String> {
    let defaults = json!({
        "add_below": "post",
        "respond_id": "respond",
        "reply_text": __(ctx, "Leave a Comment"),
        "login_text": __(ctx, "Log in to leave a Comment"),
        "before": "",
        "after": "",
    });
    let args = wp_parse_args(args, &defaults);
    let s = |k: &str| arg_s(&args, k);
    let post = get_post(ctx, post_id)?;
    if !rf_models::comments::comments_open(ctx, post.id).unwrap_or(false) {
        return None;
    }
    let link = if truthy(&get_option(ctx, "comment_registration")) && !ctx.is_user_logged_in() {
        format!(
            "<a rel=\"nofollow\" class=\"comment-reply-login\" href=\"{}\">{}</a>",
            rf_core::links::wp_login_url(ctx, &get_permalink(ctx, 0), false),
            s("login_text")
        )
    } else {
        let onclick = format!(
            "return addComment.moveForm( \"{0}-{1}\", \"0\", \"{2}\", \"{1}\" )",
            s("add_below"),
            post.id,
            s("respond_id")
        );
        format!(
            "<a rel='nofollow' class='comment-reply-link' href='{}#{}' onclick='{onclick}'>{}</a>",
            get_permalink(ctx, post.id),
            s("respond_id"),
            s("reply_text")
        )
    };
    let out = format!("{}{link}{}", s("before"), s("after"));
    Some(apply_filters_str(
        ctx,
        "post_comments_link",
        out,
        &[post.to_value()],
    ))
}

/// `get_cancel_comment_reply_link( $link_text, $post )`.
pub fn get_cancel_comment_reply_link(ctx: &Ctx, link_text: &str, post_id: u64) -> String {
    let link_text = if link_text.is_empty() {
        __(ctx, "Click here to cancel reply.")
    } else {
        link_text.to_string()
    };
    let reply_to_id = if get_post(ctx, post_id).is_some() {
        get_comment_reply_id(ctx, post_id)
    } else {
        0
    };
    let link_style = if reply_to_id != 0 {
        ""
    } else {
        " style=\"display:none;\""
    };
    let link_url = format!(
        "{}#respond",
        esc_url(
            ctx,
            &rf_core::util::remove_query_arg(
                &["replytocom", "unapproved", "moderation-hash"],
                &ctx.request_uri()
            )
        )
    );
    let link = format!(
        "<a rel=\"nofollow\" id=\"cancel-comment-reply-link\" href=\"{link_url}\"{link_style}>{link_text}</a>"
    );
    apply_filters_str(
        ctx,
        "cancel_comment_reply_link",
        link,
        &[json!(link_url), json!(link_text)],
    )
}

/// `get_comment_id_fields( $post )`.
pub fn get_comment_id_fields(ctx: &Ctx, post_id: u64) -> String {
    let Some(post) = get_post(ctx, post_id) else {
        return String::new();
    };
    let reply_to_id = get_comment_reply_id(ctx, post.id);
    let fields = format!(
        "<input type='hidden' name='comment_post_ID' value='{0}' id='comment_post_ID' />\n<input type='hidden' name='comment_parent' id='comment_parent' value='{reply_to_id}' />\n",
        post.id
    );
    apply_filters_str(
        ctx,
        "comment_id_fields",
        fields,
        &[json!(post.id), json!(reply_to_id)],
    )
}

/// `comment_form_title( $no_reply_text, $reply_text, $link_to_parent, $post )` — returns
/// what PHP echoes (and sets the global `$comment` like WordPress).
pub fn comment_form_title(
    ctx: &Ctx,
    no_reply_text: &str,
    reply_text: &str,
    link_to_parent: bool,
    post_id: u64,
) -> String {
    if get_post(ctx, post_id).is_none() {
        return no_reply_text.to_string();
    }
    let reply_to_id = get_comment_reply_id(ctx, post_id);
    if reply_to_id == 0 {
        return no_reply_text.to_string();
    }
    let comment = get_comment(ctx, reply_to_id);
    set_global_comment(ctx, comment.clone());
    let author = comment
        .as_ref()
        .map(|c| ct::get_comment_author(ctx, c))
        .unwrap_or_default();
    let comment_author = if link_to_parent {
        format!("<a href=\"#comment-{}\">{author}</a>", get_comment_id(ctx))
    } else {
        author
    };
    sprintf(reply_text, &[&comment_author])
}

/// `get_comment_author_email_link( $link_text, $before, $after, $comment )`.
pub fn get_comment_author_email_link(
    ctx: &Ctx,
    link_text: &str,
    before: &str,
    after: &str,
    comment: &Comment,
) -> String {
    let email = to_php_string(&apply_filters(
        ctx,
        "comment_email",
        json!(comment.comment_author_email),
        &[comment_to_value(comment)],
    ));
    if email.is_empty() || email == "@" {
        return String::new();
    }
    let display = if link_text.is_empty() {
        email.as_str()
    } else {
        link_text
    };
    format!(
        "{before}<a href=\"{}\">{}</a>{after}",
        esc_url(ctx, &format!("mailto:{email}")),
        esc_html(ctx, display)
    )
}

/// `get_comment_author_IP( $comment )`.
pub fn get_comment_author_ip(ctx: &Ctx, comment: &Comment) -> String {
    apply_filters_str(
        ctx,
        "get_comment_author_IP",
        comment.comment_author_ip.clone(),
        &[
            json!(comment.comment_id.to_string()),
            comment_to_value(comment),
        ],
    )
}

/// `get_comment_author_url_link( $link_text, $before, $after, $comment )`.
pub fn get_comment_author_url_link(
    ctx: &Ctx,
    link_text: &str,
    before: &str,
    after: &str,
    comment: &Comment,
) -> String {
    let url = ct::get_comment_author_url(ctx, comment);
    let display = if link_text.is_empty() {
        url.as_str()
    } else {
        link_text
    };
    let display = display.replace("http://www.", "").replace("http://", "");
    let display = display.strip_suffix('/').unwrap_or(&display);
    let link = format!("{before}<a href=\"{url}\" rel=\"external\">{display}</a>{after}");
    apply_filters_str(ctx, "get_comment_author_url_link", link, &[])
}

/// `get_trackback_url()` (of the current post).
pub fn get_trackback_url(ctx: &Ctx) -> String {
    let url = if truthy(&get_option(ctx, "permalink_structure")) {
        format!(
            "{}{}",
            rf_core::util::trailingslashit(&get_permalink(ctx, 0)),
            rf_rewrite::links::user_trailingslashit(ctx, "trackback", "single_trackback")
        )
    } else {
        let id = rf_query::post_template::get_the_id(ctx)
            .map(|id| id.to_string())
            .unwrap_or_default();
        format!("{}/wp-trackback.php?p={id}", get_option_str(ctx, "siteurl"))
    };
    apply_filters_str(ctx, "trackback_url", url, &[])
}

/// `trackback_rdf()` — returns what PHP echoes (nothing for the W3C validator).
pub fn trackback_rdf(ctx: &Ctx) -> String {
    if ctx
        .req
        .user_agent()
        .to_ascii_lowercase()
        .contains("w3c_validator")
    {
        return String::new();
    }
    let permalink = rf_rewrite::links::the_permalink(ctx, rf_rewrite::links::PostArg::Current);
    let title =
        rf_formatting::phpfn::strip_tags(&rf_query::post_template::get_the_title(ctx, None));
    let title = rf_formatting::wptexturize(ctx, &title).replace("--", "&#x2d;&#x2d;");
    format!(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n\t\t\txmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\t\t\txmlns:trackback=\"http://madskills.com/public/xml/rss/module/trackback/\">\n\t\t<rdf:Description rdf:about=\"{permalink}\"\n    dc:identifier=\"{permalink}\"\n    dc:title=\"{title}\"\n    trackback:ping=\"{}\" />\n</rdf:RDF>",
        get_trackback_url(ctx)
    )
}

/// `comments_popup_link( $zero, $one, $more, $css_class, $none )` (`None` = PHP's `false`)
/// — returns what PHP echoes.
pub fn comments_popup_link(
    ctx: &Ctx,
    zero: Option<&str>,
    one: Option<&str>,
    more: Option<&str>,
    css_class: &str,
    none: Option<&str>,
) -> String {
    let post_id = rf_query::post_template::get_the_id(ctx).unwrap_or(0);
    let post_title = rf_query::post_template::get_the_title(ctx, None);
    let n = value_intval(&get_comments_number(ctx, post_id));
    let zero = zero.map(str::to_string).unwrap_or_else(|| {
        sprintf(
            &__(
                ctx,
                "No Comments<span class=\"screen-reader-text\"> on %s</span>",
            ),
            &[&post_title],
        )
    });
    let one = one.map(str::to_string).unwrap_or_else(|| {
        sprintf(
            &__(
                ctx,
                "1 Comment<span class=\"screen-reader-text\"> on %s</span>",
            ),
            &[&post_title],
        )
    });
    let more = more.map(str::to_string).unwrap_or_else(|| {
        let more = _n(
            ctx,
            "%1$s Comment<span class=\"screen-reader-text\"> on %2$s</span>",
            "%1$s Comments<span class=\"screen-reader-text\"> on %2$s</span>",
            n,
        );
        sprintf(
            &more,
            &[&rf_l10n::number_format_i18n(ctx, n as f64, 0), &post_title],
        )
    });
    let none = none.map(str::to_string).unwrap_or_else(|| {
        sprintf(
            &__(
                ctx,
                "Comments Off<span class=\"screen-reader-text\"> on %s</span>",
            ),
            &[&post_title],
        )
    });
    if n == 0
        && !rf_models::comments::comments_open(ctx, post_id).unwrap_or(false)
        && !rf_models::comments::pings_open(ctx, post_id).unwrap_or(false)
    {
        let class = if css_class.is_empty() {
            String::new()
        } else {
            format!(" class=\"{}\"", esc_attr(ctx, css_class))
        };
        return format!("<span{class}>{none}</span>");
    }
    if rf_query::post_template::post_password_required(ctx, None) {
        return __(ctx, "Enter your password to view comments.");
    }
    let comments_link = if n == 0 {
        let respond_link = format!("{}#respond", get_permalink(ctx, 0));
        apply_filters_str(ctx, "respond_link", respond_link, &[json!(post_id)])
    } else {
        get_comments_link(ctx, 0)
    };
    let link_attributes =
        apply_filters_str(ctx, "comments_popup_link_attributes", String::new(), &[]);
    let class = if css_class.is_empty() {
        String::new()
    } else {
        format!(" class=\"{css_class}\" ")
    };
    format!(
        "<a href=\"{}\"{class}{link_attributes}>{}</a>",
        esc_url(ctx, &comments_link),
        get_comments_number_text(ctx, Some(&zero), Some(&one), Some(&more), 0)
    )
}

/// `wp_required_field_indicator()`.
pub fn wp_required_field_indicator(ctx: &Ctx) -> String {
    let indicator = format!(
        "<span class=\"required\">{}</span>",
        esc_html(ctx, &__(ctx, "*"))
    );
    apply_filters_str(ctx, "wp_required_field_indicator", indicator, &[])
}

/// `wp_required_field_message()`.
pub fn wp_required_field_message(ctx: &Ctx) -> String {
    let message = format!(
        "<span class=\"required-field-message\">{}</span>",
        sprintf(
            &__(ctx, "Required fields are marked %s"),
            &[&wp_required_field_indicator(ctx)]
        )
    );
    apply_filters_str(ctx, "wp_required_field_message", message, &[])
}

/// `wp_comment_form_unfiltered_html_nonce()` (the `comment_form` action; echoes).
pub fn wp_comment_form_unfiltered_html_nonce(ctx: &Ctx) {
    let post_id = rf_query::state::global_post(ctx).map(|p| p.id).unwrap_or(0);
    if rf_models::capabilities::current_user_can(ctx, "unfiltered_html", &[]) {
        ctx.echo(&rf_auth::nonces::wp_nonce_field(
            ctx,
            &format!("unfiltered-html-comment_{post_id}"),
            "_wp_unfiltered_html_comment_disabled",
            false,
        ));
        rf_assets::tags::wp_print_inline_script_tag(
            ctx,
            "(function(){if(window===window.parent){document.getElementById('_wp_unfiltered_html_comment_disabled').name='_wp_unfiltered_html_comment';}})();\n//# sourceURL=wp_comment_form_unfiltered_html_nonce",
            Map::new(),
        );
    }
}

// ---------------------------------------------------------------------------------------
// comment_form()
// ---------------------------------------------------------------------------------------

/// `comment_form( $args, $post )` (`post_id` 0 = the global post); echoes into `ctx`.
pub fn comment_form(ctx: &Ctx, args: &Value, post_id: u64) {
    let post = get_post(ctx, post_id);
    let Some(post) =
        post.filter(|p| rf_models::comments::comments_open(ctx, p.id).unwrap_or(false))
    else {
        do_action(ctx, "comment_form_comments_closed", &[]);
        return;
    };
    let post_id = post.id;
    let commenter = rf_models::comments::wp_get_current_commenter(ctx);
    let user = rf_models::users::wp_get_current_user(ctx);
    let user_identity = if user.id > 0 {
        user.display_name.clone()
    } else {
        String::new()
    };
    let cv = |k: &str| arg_s(&commenter, k);

    let mut args = match wp_parse_args(args, &json!({})) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if !args.get("format").is_some_and(|v| !v.is_null()) {
        let html5 =
            rf_theme::supports::current_theme_supports(ctx, "html5", &[json!("comment-form")]);
        args.insert(
            "format".into(),
            json!(if html5 { "html5" } else { "xhtml" }),
        );
    }
    let req = truthy(&get_option(ctx, "require_name_email"));
    let html5 = map_s(&args, "format") == "html5";
    let required_attribute = if html5 {
        " required"
    } else {
        " required=\"required\""
    };
    let checked_attribute = if html5 {
        " checked"
    } else {
        " checked=\"checked\""
    };
    let required_indicator = format!(" {}", wp_required_field_indicator(ctx));
    let required_text = format!(" {}", wp_required_field_message(ctx));
    let ri = if req { required_indicator.as_str() } else { "" };
    let ra = if req { required_attribute } else { "" };

    let mut fields = Map::new();
    fields.insert(
        "author".into(),
        json!(format!(
            "<p class=\"comment-form-author\"><label for=\"author\">{}{ri}</label> <input id=\"author\" name=\"author\" type=\"text\" value=\"{}\" size=\"30\" maxlength=\"245\" autocomplete=\"name\"{ra} /></p>",
            __(ctx, "Name"),
            esc_attr(ctx, &cv("comment_author"))
        )),
    );
    fields.insert(
        "email".into(),
        json!(format!(
            "<p class=\"comment-form-email\"><label for=\"email\">{}{ri}</label> <input id=\"email\" name=\"email\" {} value=\"{}\" size=\"30\" maxlength=\"100\" aria-describedby=\"email-notes\" autocomplete=\"email\"{ra} /></p>",
            __(ctx, "Email"),
            if html5 { "type=\"email\"" } else { "type=\"text\"" },
            esc_attr(ctx, &cv("comment_author_email"))
        )),
    );
    fields.insert(
        "url".into(),
        json!(format!(
            "<p class=\"comment-form-url\"><label for=\"url\">{}</label> <input id=\"url\" name=\"url\" {} value=\"{}\" size=\"30\" maxlength=\"200\" autocomplete=\"url\" /></p>",
            __(ctx, "Website"),
            if html5 { "type=\"url\"" } else { "type=\"text\"" },
            esc_attr(ctx, &cv("comment_author_url"))
        )),
    );
    if has_action_id(ctx, "set_comment_cookies", "wp_set_comment_cookies").is_some()
        && truthy(&get_option(ctx, "show_comments_cookies_opt_in"))
    {
        let consent = if cv("comment_author_email").is_empty() || cv("comment_author_email") == "0"
        {
            ""
        } else {
            checked_attribute
        };
        let cookies = format!(
            "<p class=\"comment-form-cookies-consent\"><input id=\"wp-comment-cookies-consent\" name=\"wp-comment-cookies-consent\" type=\"checkbox\" value=\"yes\"{consent} /> <label for=\"wp-comment-cookies-consent\">{}</label></p>",
            __(
                ctx,
                "Save my name, email, and website in this browser for the next time I comment."
            )
        );
        fields.insert("cookies".into(), json!(cookies));
        if let Some(Value::Object(f)) = args.get_mut("fields")
            && !f.contains_key("cookies")
        {
            f.insert("cookies".into(), json!(cookies));
        }
    }
    let original_fields = fields.clone();
    let fields = apply_filters(
        ctx,
        "comment_form_default_fields",
        Value::Object(fields),
        &[],
    );

    let permalink = |ctx: &Ctx| {
        apply_filters_str(
            ctx,
            "the_permalink",
            get_permalink(ctx, post_id),
            &[json!(post_id)],
        )
    };
    let mut defaults = Map::new();
    defaults.insert("fields".into(), fields);
    defaults.insert(
        "comment_field".into(),
        json!(format!(
            "<p class=\"comment-form-comment\"><label for=\"comment\">{}{required_indicator}</label> <textarea id=\"comment\" name=\"comment\" cols=\"45\" rows=\"8\" maxlength=\"65525\"{required_attribute}></textarea></p>",
            _x(ctx, "Comment", "noun")
        )),
    );
    defaults.insert(
        "must_log_in".into(),
        json!(format!(
            "<p class=\"must-log-in\">{}</p>",
            sprintf(
                &__(
                    ctx,
                    "You must be <a href=\"%s\">logged in</a> to post a comment."
                ),
                &[&rf_core::links::wp_login_url(ctx, &permalink(ctx), false)]
            )
        )),
    );
    defaults.insert(
        "logged_in_as".into(),
        json!(format!(
            "<p class=\"logged-in-as\">{}{required_text}</p>",
            sprintf(
                &__(ctx, "Logged in as %1$s. <a href=\"%2$s\">Edit your profile</a>. <a href=\"%3$s\">Log out?</a>"),
                &[
                    &user_identity,
                    &rf_rewrite::links::get_edit_user_link(ctx, 0),
                    &rf_auth::nonces::wp_logout_url(ctx, &permalink(ctx)),
                ]
            )
        )),
    );
    defaults.insert(
        "comment_notes_before".into(),
        json!(format!(
            "<p class=\"comment-notes\"><span id=\"email-notes\">{}</span>{required_text}</p>",
            __(ctx, "Your email address will not be published.")
        )),
    );
    let plain = [
        ("comment_notes_after", String::new()),
        (
            "action",
            rf_core::links::site_url(ctx, "/wp-comments-post.php"),
        ),
    ];
    for (k, v) in plain {
        defaults.insert(k.into(), json!(v));
    }
    defaults.insert("novalidate".into(), json!(false));
    for (k, v) in [
        ("id_form", "commentform".to_string()),
        ("id_submit", "submit".into()),
        ("class_container", "comment-respond".into()),
        ("class_form", "comment-form".into()),
        ("class_submit", "submit".into()),
        ("name_submit", "submit".into()),
        ("title_reply", __(ctx, "Leave a Reply")),
        ("title_reply_to", __(ctx, "Leave a Reply to %s")),
        (
            "title_reply_before",
            "<h3 id=\"reply-title\" class=\"comment-reply-title\">".into(),
        ),
        ("title_reply_after", "</h3>".into()),
        ("cancel_reply_before", " <small>".into()),
        ("cancel_reply_after", "</small>".into()),
        ("cancel_reply_link", __(ctx, "Cancel reply")),
        ("label_submit", __(ctx, "Post Comment")),
        (
            "submit_button",
            "<input name=\"%1$s\" type=\"submit\" id=\"%2$s\" class=\"%3$s\" value=\"%4$s\" />"
                .into(),
        ),
        (
            "submit_field",
            "<p class=\"form-submit\">%1$s %2$s</p>".into(),
        ),
        ("format", "xhtml".into()),
    ] {
        defaults.insert(k.into(), json!(v));
    }
    let defaults = Value::Object(defaults);
    let filtered = apply_filters(ctx, "comment_form_defaults", defaults.clone(), &[]);
    let parsed = wp_parse_args(&Value::Object(args), &filtered);
    // array_merge( $defaults, $args ).
    let mut a = match defaults {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Value::Object(p) = parsed {
        for (k, v) in p {
            a.insert(k, v);
        }
    }
    let s = |k: &str| map_s(&a, k);
    if !s("comment_notes_before").contains("id=\"email-notes\"")
        && let Some(Value::Object(f)) = a.get_mut("fields")
        && let Some(email) = f.get("email").map(to_php_string)
    {
        f.insert(
            "email".into(),
            json!(email.replace(" aria-describedby=\"email-notes\"", "")),
        );
    }
    let s = |k: &str| map_s(&a, k);

    do_action(ctx, "comment_form_before", &[]);
    ctx.echo(&format!(
        "\t<div id=\"respond\" class=\"{}\">\n\t\t",
        esc_attr(ctx, &s("class_container"))
    ));
    ctx.echo(&s("title_reply_before"));
    ctx.echo(&comment_form_title(
        ctx,
        &s("title_reply"),
        &s("title_reply_to"),
        true,
        post_id,
    ));
    if truthy(&get_option(ctx, "thread_comments")) {
        ctx.echo(&s("cancel_reply_before"));
        ctx.echo(&get_cancel_comment_reply_link(
            ctx,
            &s("cancel_reply_link"),
            0,
        ));
        ctx.echo(&s("cancel_reply_after"));
    }
    ctx.echo(&s("title_reply_after"));
    if truthy(&get_option(ctx, "comment_registration")) && !ctx.is_user_logged_in() {
        ctx.echo(&s("must_log_in"));
        do_action(ctx, "comment_form_must_log_in_after", &[]);
    } else {
        ctx.echo(&format!(
            "<form action=\"{}\" method=\"post\" id=\"{}\" class=\"{}\"{}>",
            esc_url(ctx, &s("action")),
            esc_attr(ctx, &s("id_form")),
            esc_attr(ctx, &s("class_form")),
            if a.get("novalidate").is_some_and(truthy) {
                " novalidate"
            } else {
                ""
            }
        ));
        do_action(ctx, "comment_form_top", &[]);
        if ctx.is_user_logged_in() {
            ctx.echo(&to_php_string(&apply_filters(
                ctx,
                "comment_form_logged_in",
                json!(s("logged_in_as")),
                &[commenter.clone(), json!(user_identity)],
            )));
            do_action(
                ctx,
                "comment_form_logged_in_after",
                &[commenter.clone(), json!(user_identity)],
            );
        } else {
            ctx.echo(&s("comment_notes_before"));
        }
        let mut comment_fields = Map::new();
        comment_fields.insert(
            "comment".into(),
            a.get("comment_field").cloned().unwrap_or(json!("")),
        );
        match a.get("fields") {
            Some(Value::Object(f)) => {
                for (k, v) in f {
                    if !comment_fields.contains_key(k) {
                        comment_fields.insert(k.clone(), v.clone());
                    }
                }
            }
            Some(Value::Array(l)) => {
                for (i, v) in l.iter().enumerate() {
                    comment_fields.insert(i.to_string(), v.clone());
                }
            }
            Some(v) if !v.is_null() => {
                comment_fields.insert("0".into(), v.clone());
            }
            _ => {}
        }
        let comment_fields = match apply_filters(
            ctx,
            "comment_form_fields",
            Value::Object(comment_fields),
            &[],
        ) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let keys: Vec<&String> = comment_fields
            .keys()
            .filter(|k| k.as_str() != "comment")
            .collect();
        let first = keys.first().map(|k| k.to_string());
        let last = keys.last().map(|k| k.to_string());
        for (name, field) in &comment_fields {
            if name == "comment" {
                ctx.echo(&to_php_string(&apply_filters(
                    ctx,
                    "comment_form_field_comment",
                    field.clone(),
                    &[],
                )));
                ctx.echo(&s("comment_notes_after"));
            } else if !ctx.is_user_logged_in() || !original_fields.contains_key(name) {
                if first.as_deref() == Some(name.as_str()) {
                    do_action(ctx, "comment_form_before_fields", &[]);
                }
                ctx.echo(&format!(
                    "{}\n",
                    to_php_string(&apply_filters(
                        ctx,
                        &format!("comment_form_field_{name}"),
                        field.clone(),
                        &[]
                    ))
                ));
                if last.as_deref() == Some(name.as_str()) {
                    do_action(ctx, "comment_form_after_fields", &[]);
                }
            }
        }
        let args_v = Value::Object(a.clone());
        let submit_button = sprintf(
            &s("submit_button"),
            &[
                &esc_attr(ctx, &s("name_submit")),
                &esc_attr(ctx, &s("id_submit")),
                &esc_attr(ctx, &s("class_submit")),
                &esc_attr(ctx, &s("label_submit")),
            ],
        );
        let submit_button = apply_filters_str(
            ctx,
            "comment_form_submit_button",
            submit_button,
            std::slice::from_ref(&args_v),
        );
        let submit_field = sprintf(
            &s("submit_field"),
            &[&submit_button, &get_comment_id_fields(ctx, post_id)],
        );
        ctx.echo(&apply_filters_str(
            ctx,
            "comment_form_submit_field",
            submit_field,
            &[args_v],
        ));
        do_action(ctx, "comment_form", &[json!(post_id)]);
        ctx.echo("</form>");
    }
    ctx.echo("\t</div><!-- #respond -->\n\t");
    do_action(ctx, "comment_form_after", &[]);
}

// ---------------------------------------------------------------------------------------
// Walker_Comment / wp_list_comments()
// ---------------------------------------------------------------------------------------

/// `Walker_Comment`.
#[derive(Default)]
pub struct WalkerComment {
    /// `$this->has_children`.
    pub has_children: bool,
}

type Children = IndexMap<u64, Vec<Comment>>;

fn set_comment_depth(ctx: &Ctx, depth: i64) {
    ct::comment_loop_globals(ctx).borrow_mut().comment_depth = depth;
}

impl WalkerComment {
    /// `start_lvl()`.
    pub fn start_lvl(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        depth: i64,
        args: &Map<String, Value>,
    ) {
        set_comment_depth(ctx, depth + 1);
        match map_s(args, "style").as_str() {
            "div" => {}
            "ol" => out.push_str("<ol class=\"children\">\n"),
            _ => out.push_str("<ul class=\"children\">\n"),
        }
    }

    /// `end_lvl()`.
    pub fn end_lvl(&mut self, ctx: &Ctx, out: &mut String, depth: i64, args: &Map<String, Value>) {
        set_comment_depth(ctx, depth + 1);
        match map_s(args, "style").as_str() {
            "div" => {}
            "ol" => out.push_str("</ol><!-- .children -->\n"),
            _ => out.push_str("</ul><!-- .children -->\n"),
        }
    }

    /// `Walker::display_element()` + the `Walker_Comment` override (children past the
    /// max depth are displayed at this level).
    #[allow(clippy::too_many_arguments)]
    pub fn display_element(
        &mut self,
        ctx: &Ctx,
        e: &Comment,
        children: &mut Children,
        max_depth: i64,
        depth: i64,
        args: &mut Map<String, Value>,
        out: &mut String,
    ) {
        let id = e.comment_id;
        let has = children.get(&id).is_some_and(|c| !c.is_empty());
        self.has_children = has;
        args.insert("has_children".into(), json!(has));
        self.start_el(ctx, out, e, depth, args);
        let mut newlevel = false;
        if (max_depth == 0 || max_depth > depth + 1)
            && let Some(kids) = children.get(&id).cloned()
        {
            for child in &kids {
                if !newlevel {
                    newlevel = true;
                    self.start_lvl(ctx, out, depth, args);
                }
                self.display_element(ctx, child, children, max_depth, depth + 1, args, out);
            }
            children.shift_remove(&id);
        }
        if newlevel {
            self.end_lvl(ctx, out, depth, args);
        }
        self.end_el(ctx, out, e, depth, args);
        if max_depth <= depth + 1
            && let Some(kids) = children.get(&id).cloned()
        {
            for child in &kids {
                self.display_element(ctx, child, children, max_depth, depth, args, out);
            }
            children.shift_remove(&id);
        }
    }

    fn unset_children(e: &Comment, children: &mut Children) {
        if let Some(kids) = children.shift_remove(&e.comment_id) {
            for k in &kids {
                Self::unset_children(k, children);
            }
        }
    }

    /// `Walker::paged_walk( $elements, $max_depth, $page_num, $per_page, $args )`.
    pub fn paged_walk(
        &mut self,
        ctx: &Ctx,
        elements: &[Comment],
        max_depth: i64,
        page_num: i64,
        per_page: i64,
        args: &mut Map<String, Value>,
    ) -> String {
        let mut out = String::new();
        if elements.is_empty() || max_depth < -1 {
            return out;
        }
        let mut count: i64 = -1;
        let mut total_top = if max_depth == -1 {
            elements.len() as i64
        } else {
            0
        };
        let paging = !(page_num < 1 || per_page < 0);
        let (mut start, mut end) = if paging {
            (
                (page_num - 1) * per_page,
                (page_num - 1) * per_page + per_page,
            )
        } else {
            (0, if max_depth == -1 { total_top } else { 0 })
        };
        let reverse_top = !empty_key(args, "reverse_top_level");
        if max_depth == -1 {
            let mut elems = elements.to_vec();
            if reverse_top {
                elems.reverse();
                let old = start;
                start = total_top - end;
                end = total_top - old;
            }
            let mut empty = Children::new();
            for e in &elems {
                count += 1;
                if count < start {
                    continue;
                }
                if count >= end {
                    break;
                }
                self.display_element(ctx, e, &mut empty, 1, 0, args, &mut out);
            }
            return out;
        }
        let mut top: Vec<Comment> = Vec::new();
        let mut children = Children::new();
        for e in elements {
            if e.comment_parent == 0 {
                top.push(e.clone());
            } else {
                children
                    .entry(e.comment_parent)
                    .or_default()
                    .push(e.clone());
            }
        }
        total_top = top.len() as i64;
        if !paging {
            end = total_top;
        }
        if reverse_top {
            top.reverse();
            let old = start;
            start = total_top - end;
            end = total_top - old;
        }
        if !empty_key(args, "reverse_children") {
            for v in children.values_mut() {
                v.reverse();
            }
        }
        for e in &top {
            count += 1;
            if end >= total_top && count < start {
                Self::unset_children(e, &mut children);
            }
            if count < start {
                continue;
            }
            if count >= end {
                break;
            }
            self.display_element(ctx, e, &mut children, max_depth, 0, args, &mut out);
        }
        if end >= total_top && !children.is_empty() {
            let mut empty = Children::new();
            for (_, orphans) in std::mem::take(&mut children) {
                for op in &orphans {
                    self.display_element(ctx, op, &mut empty, 1, 0, args, &mut out);
                }
            }
        }
        out
    }

    /// `start_el()`.
    pub fn start_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        comment: &Comment,
        depth: i64,
        args: &Map<String, Value>,
    ) {
        let depth = depth + 1;
        set_comment_depth(ctx, depth);
        set_global_comment(ctx, Some(comment.clone()));
        if !empty_key(args, "callback") {
            if let Some(f) = comment_callback(ctx, &map_s(args, "callback")) {
                ctx.ob_start();
                f(ctx, comment, args, depth);
                out.push_str(&ctx.ob_get_clean().unwrap_or_default());
            }
            return;
        }
        let is_comment = comment.comment_type == "comment";
        if is_comment {
            add_filter(
                ctx,
                "comment_text",
                "Walker_Comment::filter_comment_text",
                40,
                |ctx, text, args| {
                    filter_comment_text(ctx, text, args.first().unwrap_or(&Value::Null))
                },
            );
        }
        let is_ping = comment.comment_type == "pingback" || comment.comment_type == "trackback";
        if is_ping && !empty_key(args, "short_ping") {
            out.push_str(&self.ping(ctx, comment, args));
        } else if map_s(args, "format") == "html5" {
            out.push_str(&self.html5_comment(ctx, comment, depth, args));
        } else {
            out.push_str(&self.comment(ctx, comment, depth, args));
        }
        if is_comment {
            remove_filter(
                ctx,
                "comment_text",
                "Walker_Comment::filter_comment_text",
                Some(40),
            );
        }
    }

    /// `end_el()`.
    pub fn end_el(
        &mut self,
        ctx: &Ctx,
        out: &mut String,
        comment: &Comment,
        depth: i64,
        args: &Map<String, Value>,
    ) {
        if !empty_key(args, "end-callback") {
            if let Some(f) = comment_callback(ctx, &map_s(args, "end-callback")) {
                ctx.ob_start();
                f(ctx, comment, args, depth);
                out.push_str(&ctx.ob_get_clean().unwrap_or_default());
            }
            return;
        }
        if map_s(args, "style") == "div" {
            out.push_str("</div><!-- #comment-## -->\n");
        } else {
            out.push_str("</li><!-- #comment-## -->\n");
        }
    }

    fn class_attr(&self, ctx: &Ctx, comment: &Comment, parent: bool) -> String {
        let cls = if parent && self.has_children {
            "parent"
        } else {
            ""
        };
        ct::comment_class(ctx, &json!(cls), comment, None, false).unwrap_or_default()
    }

    /// `ping()` — returns the markup.
    pub fn ping(&self, ctx: &Ctx, comment: &Comment, args: &Map<String, Value>) -> String {
        let tag = if map_s(args, "style") == "div" {
            "div"
        } else {
            "li"
        };
        let edit = rf_rewrite::links::edit_comment_link(
            ctx,
            Some(&__(ctx, "Edit")),
            "<span class=\"edit-link\">",
            "</span>",
        );
        format!(
            "\t\t<{tag} id=\"comment-{}\" {}>\n\t\t\t<div class=\"comment-body\">\n\t\t\t\t{} {} {edit}\t\t\t</div>\n\t\t",
            get_comment_id(ctx),
            self.class_attr(ctx, comment, false),
            __(ctx, "Pingback:"),
            ct::get_comment_author_link(ctx, comment),
        )
    }

    fn moderation(ctx: &Ctx) -> (bool, String) {
        let commenter = rf_models::comments::wp_get_current_commenter(ctx);
        let show_pending_links = truthy(commenter.get("comment_author").unwrap_or(&Value::Null));
        let note = if truthy(
            commenter
                .get("comment_author_email")
                .unwrap_or(&Value::Null),
        ) {
            __(ctx, "Your comment is awaiting moderation.")
        } else {
            __(
                ctx,
                "Your comment is awaiting moderation. This is a preview; your comment will be visible after it has been approved.",
            )
        };
        (show_pending_links, note)
    }

    fn avatar(ctx: &Ctx, comment: &Comment, args: &Map<String, Value>) -> String {
        match args.get("avatar_size") {
            Some(Value::Number(n)) if n.as_i64() == Some(0) => String::new(),
            v => {
                let size = v.map(value_intval).unwrap_or(32);
                rf_rewrite::avatar::get_avatar(
                    ctx,
                    &rf_rewrite::avatar::AvatarSubject::Comment(comment.clone()),
                    size,
                    "",
                    "",
                    &Value::Null,
                )
                .unwrap_or_default()
            }
        }
    }

    fn author(ctx: &Ctx, comment: &Comment, show_pending_links: bool) -> String {
        if comment.comment_approved == "0" && !show_pending_links {
            ct::get_comment_author(ctx, comment)
        } else {
            ct::get_comment_author_link(ctx, comment)
        }
    }

    fn merged_args(args: &Map<String, Value>, extra: Value) -> Value {
        let mut m = args.clone();
        if let Value::Object(e) = extra {
            for (k, v) in e {
                m.insert(k, v);
            }
        }
        Value::Object(m)
    }

    /// `comment()` (the XHTML markup) — returns it.
    pub fn comment(
        &self,
        ctx: &Ctx,
        comment: &Comment,
        depth: i64,
        args: &Map<String, Value>,
    ) -> String {
        let div = map_s(args, "style") == "div";
        let (tag, add_below) = if div {
            ("div", "comment")
        } else {
            ("li", "div-comment")
        };
        let (show_pending_links, note) = Self::moderation(ctx);
        let id = get_comment_id(ctx);
        let mut o = format!(
            "\t\t<{tag} {} id=\"comment-{id}\">\n\t\t",
            self.class_attr(ctx, comment, true)
        );
        if !div {
            o.push_str(&format!(
                "\t\t<div id=\"div-comment-{id}\" class=\"comment-body\">\n\t\t"
            ));
        }
        o.push_str("\t\t<div class=\"comment-author vcard\">\n\t\t\t");
        o.push_str(&Self::avatar(ctx, comment, args));
        o.push_str("\t\t\t");
        let cite = format!(
            "<cite class=\"fn\">{}</cite>",
            Self::author(ctx, comment, show_pending_links)
        );
        o.push_str(&sprintf(
            &__(ctx, "%s <span class=\"says\">says:</span>"),
            &[&cite],
        ));
        o.push_str("\t\t</div>\n\t\t");
        if comment.comment_approved == "0" {
            o.push_str(&format!(
                "\t\t<em class=\"comment-awaiting-moderation\">{note}</em>\n\t\t<br />\n\t\t"
            ));
        }
        o.push_str("\n\t\t<div class=\"comment-meta commentmetadata\">\n\t\t\t");
        let args_v = Value::Object(args.clone());
        o.push_str(&format!(
            "<a href=\"{}\">{}</a>",
            esc_url(
                ctx,
                &ct::get_comment_link(ctx, comment, &args_v).unwrap_or_default()
            ),
            sprintf(
                &__(ctx, "%1$s at %2$s"),
                &[
                    &get_comment_date(ctx, "", comment),
                    &get_comment_time(
                        ctx,
                        "",
                        false,
                        true,
                        &get_comment(ctx, 0).unwrap_or_else(|| comment.clone())
                    )
                ]
            )
        ));
        o.push_str(&rf_rewrite::links::edit_comment_link(
            ctx,
            Some(&__(ctx, "(Edit)")),
            " &nbsp;&nbsp;",
            "",
        ));
        o.push_str("\t\t</div>\n\n\t\t");
        let max_depth = args.get("max_depth").cloned().unwrap_or(Value::Null);
        o.push_str(&comment_text(
            ctx,
            comment,
            &Self::merged_args(
                args,
                json!({"add_below": add_below, "depth": depth, "max_depth": max_depth}),
            ),
        ));
        o.push_str("\n\t\t");
        o.push_str(
            &get_comment_reply_link(
                ctx,
                &Self::merged_args(
                    args,
                    json!({"add_below": add_below, "depth": depth, "max_depth": max_depth, "before": "<div class=\"reply\">", "after": "</div>"}),
                ),
                comment,
                None,
            )
            .unwrap_or_default(),
        );
        o.push_str("\n\t\t");
        if !div {
            o.push_str("\t\t</div>\n\t\t");
        }
        o.push_str("\t\t");
        o
    }

    /// `html5_comment()` — returns the markup.
    pub fn html5_comment(
        &self,
        ctx: &Ctx,
        comment: &Comment,
        depth: i64,
        args: &Map<String, Value>,
    ) -> String {
        let tag = if map_s(args, "style") == "div" {
            "div"
        } else {
            "li"
        };
        let (show_pending_links, note) = Self::moderation(ctx);
        let id = get_comment_id(ctx);
        let mut o = format!(
            "\t\t<{tag} id=\"comment-{id}\" {}>\n\t\t\t<article id=\"div-comment-{id}\" class=\"comment-body\">\n\t\t\t\t<footer class=\"comment-meta\">\n\t\t\t\t\t<div class=\"comment-author vcard\">\n\t\t\t\t\t\t",
            self.class_attr(ctx, comment, true)
        );
        o.push_str(&Self::avatar(ctx, comment, args));
        o.push_str("\t\t\t\t\t\t");
        let b = format!(
            "<b class=\"fn\">{}</b>",
            Self::author(ctx, comment, show_pending_links)
        );
        o.push_str(&sprintf(
            &__(ctx, "%s <span class=\"says\">says:</span>"),
            &[&b],
        ));
        o.push_str("\t\t\t\t\t</div><!-- .comment-author -->\n\n\t\t\t\t\t<div class=\"comment-metadata\">\n\t\t\t\t\t\t");
        let global = get_comment(ctx, 0).unwrap_or_else(|| comment.clone());
        let args_v = Value::Object(args.clone());
        o.push_str(&format!(
            "<a href=\"{}\"><time datetime=\"{}\">{}</time></a>",
            esc_url(
                ctx,
                &ct::get_comment_link(ctx, comment, &args_v).unwrap_or_default()
            ),
            get_comment_time(ctx, "c", false, true, &global),
            sprintf(
                &__(ctx, "%1$s at %2$s"),
                &[
                    &get_comment_date(ctx, "", comment),
                    &get_comment_time(ctx, "", false, true, &global)
                ]
            )
        ));
        o.push_str(&rf_rewrite::links::edit_comment_link(
            ctx,
            Some(&__(ctx, "Edit")),
            " <span class=\"edit-link\">",
            "</span>",
        ));
        o.push_str("\t\t\t\t\t</div><!-- .comment-metadata -->\n\n\t\t\t\t\t");
        if comment.comment_approved == "0" {
            o.push_str(&format!(
                "\t\t\t\t\t<em class=\"comment-awaiting-moderation\">{note}</em>\n\t\t\t\t\t"
            ));
        }
        o.push_str("\t\t\t\t</footer><!-- .comment-meta -->\n\n\t\t\t\t<div class=\"comment-content\">\n\t\t\t\t\t");
        o.push_str(&comment_text(ctx, &global, &json!([])));
        o.push_str("\t\t\t\t</div><!-- .comment-content -->\n\n\t\t\t\t");
        if comment.comment_approved == "1" || show_pending_links {
            let max_depth = args.get("max_depth").cloned().unwrap_or(Value::Null);
            o.push_str(
                &get_comment_reply_link(
                    ctx,
                    &Self::merged_args(
                        args,
                        json!({"add_below": "div-comment", "depth": depth, "max_depth": max_depth, "before": "<div class=\"reply\">", "after": "</div>"}),
                    ),
                    comment,
                    None,
                )
                .unwrap_or_default(),
            );
        }
        o.push_str("\t\t\t</article><!-- .comment-body -->\n\t\t");
        o
    }
}

/// `Walker_Comment::filter_comment_text()` (the `comment_text`@40 filter while a comment
/// is rendered): strips the markup of a pending comment for visitors without the
/// commenter cookies.
pub fn filter_comment_text(ctx: &Ctx, text: Value, comment: &Value) -> Value {
    let commenter = rf_models::comments::wp_get_current_commenter(ctx);
    let show_pending_links = truthy(commenter.get("comment_author").unwrap_or(&Value::Null));
    let pending = comment.get("comment_approved").is_some_and(|v| v == "0");
    if pending && !show_pending_links {
        let empty = json!({});
        return json!(rf_formatting::kses::wp_kses(
            ctx,
            &to_php_string(&text),
            rf_formatting::kses::AllowedHtml::Html(&empty),
            &[]
        ));
    }
    text
}

fn include_unapproved(ctx: &Ctx) -> Option<Value> {
    if ctx.is_user_logged_in() {
        return Some(json!([ctx.current_user_id()]));
    }
    let email =
        rf_models::comments::wp_get_unapproved_comment_author_email(ctx).unwrap_or_default();
    (!email.is_empty()).then(|| json!([email]))
}

/// `wp_list_comments( $args, $comments )` — returns the markup (PHP echoes it unless
/// `echo` is false; the caller echoes). `None` when PHP returns early.
pub fn wp_list_comments(ctx: &Ctx, args: &Value, comments: Option<&[Comment]>) -> Option<String> {
    state(ctx).borrow_mut().in_comment_loop = true;
    {
        let g = ct::comment_loop_globals(ctx);
        let mut g = g.borrow_mut();
        g.comment_alt = 0;
        g.comment_thread_alt = 0;
        g.comment_depth = 1;
    }
    let html5 = rf_theme::supports::current_theme_supports(ctx, "html5", &[json!("comment-list")]);
    let defaults = json!({
        "walker": null,
        "max_depth": "",
        "style": "ul",
        "callback": null,
        "end-callback": null,
        "type": "all",
        "page": "",
        "per_page": "",
        "avatar_size": 32,
        "reverse_top_level": null,
        "reverse_children": "",
        "format": if html5 { "html5" } else { "xhtml" },
        "short_ping": false,
        "echo": true,
    });
    let parsed = apply_filters(
        ctx,
        "wp_list_comments_args",
        wp_parse_args(args, &defaults),
        &[],
    );
    let mut pa = match parsed {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let ty = map_s(&pa, "type");
    let mq = rf_query::state::main_query(ctx);
    let by_type = |list: &[Comment]| -> Option<Vec<Comment>> {
        let sep = rf_models::comments::separate_comments(list);
        sep.get(&ty).filter(|v| !v.is_empty()).cloned()
    };
    let mut list: Vec<Comment>;
    if let Some(c) = comments {
        if c.is_empty() {
            return None;
        }
        list = if ty != "all" { by_type(c)? } else { c.to_vec() };
    } else {
        let qcomments = mq.data().comments.clone();
        list = Vec::new();
        let mut from_query = true;
        if !empty_key(&pa, "page") || !empty_key(&pa, "per_page") {
            let mut current_cpage = value_intval(&rf_query::conditionals::get_query_var(
                ctx,
                "cpage",
                json!(""),
            ));
            if current_cpage == 0 {
                current_cpage = if get_option_str(ctx, "default_comments_page") == "newest" {
                    1
                } else {
                    mq.data().max_num_comment_pages
                };
            }
            let current_per_page = value_intval(&rf_query::conditionals::get_query_var(
                ctx,
                "comments_per_page",
                json!(""),
            ));
            if value_intval(&pa["page"]) != current_cpage
                || value_intval(&pa["per_page"]) != current_per_page
            {
                let post_id = rf_query::state::global_post(ctx).map(|p| p.id).unwrap_or(0);
                let mut q = json!({"post_id": post_id, "orderby": "comment_date_gmt", "order": "ASC", "status": "approve"});
                if let Some(iu) = include_unapproved(ctx) {
                    q["include_unapproved"] = iu;
                }
                let got = rf_models::comments::get_comments(ctx, &q)
                    .map(|r| r.comments())
                    .unwrap_or_default();
                list = if ty != "all" { by_type(&got)? } else { got };
                from_query = false;
            }
        }
        if from_query {
            if !(!empty_key(&pa, "page") || !empty_key(&pa, "per_page")) {
                if qcomments.is_empty() {
                    return None;
                }
                if ty != "all" {
                    let st = state(ctx);
                    if st.borrow().comments_by_type.is_empty() {
                        st.borrow_mut().comments_by_type =
                            rf_models::comments::separate_comments(&qcomments);
                    }
                    list = st
                        .borrow()
                        .comments_by_type
                        .get(&ty)
                        .filter(|v| !v.is_empty())
                        .cloned()?;
                } else {
                    list = qcomments;
                }
                if mq.data().max_num_comment_pages != 0 {
                    let cpage = value_intval(&rf_query::conditionals::get_query_var(
                        ctx,
                        "cpage",
                        json!(""),
                    ));
                    let v = if get_option_str(ctx, "default_comments_page") == "newest" {
                        json!(cpage)
                    } else if cpage == 1 {
                        json!("")
                    } else {
                        json!(cpage)
                    };
                    pa.insert("cpage".into(), v);
                    pa.insert("page".into(), json!(0));
                    pa.insert("per_page".into(), json!(0));
                }
            } else {
                // page / per_page match the current query: `$_comments` stays unset in PHP,
                // so nothing is listed.
                list = Vec::new();
            }
        }
    }
    if pa.get("per_page").is_some_and(|v| v == "") && truthy(&get_option(ctx, "page_comments")) {
        pa.insert(
            "per_page".into(),
            rf_query::conditionals::get_query_var(ctx, "comments_per_page", json!("")),
        );
    }
    if empty_key(&pa, "per_page") {
        pa.insert("per_page".into(), json!(0));
        pa.insert("page".into(), json!(0));
    }
    if pa.get("max_depth").is_some_and(|v| v == "") {
        let md = if truthy(&get_option(ctx, "thread_comments")) {
            get_option(ctx, "thread_comments_depth")
        } else {
            json!(-1)
        };
        pa.insert("max_depth".into(), md);
    }
    if pa.get("page").is_some_and(|v| v == "") {
        if !state(ctx).borrow().overridden_cpage {
            pa.insert(
                "page".into(),
                rf_query::conditionals::get_query_var(ctx, "cpage", json!("")),
            );
        } else {
            let threaded = value_intval(&pa["max_depth"]) != -1;
            let page = if get_option_str(ctx, "default_comments_page") == "newest" {
                rf_models::comments::get_comment_pages_count(
                    ctx,
                    &list,
                    Some(value_intval(&pa["per_page"])),
                    Some(threaded),
                )
            } else {
                1
            };
            pa.insert("page".into(), json!(page));
            rf_query::conditionals::set_query_var(ctx, "cpage", json!(page));
        }
    }
    let mut page = value_intval(&pa["page"]);
    let per_page = value_intval(&pa["per_page"]);
    if page == 0 && per_page != 0 {
        page = 1;
    }
    pa.insert("page".into(), json!(page));
    pa.insert("per_page".into(), json!(per_page));
    if pa.get("reverse_top_level").is_none_or(Value::is_null) {
        pa.insert(
            "reverse_top_level".into(),
            json!(get_option_str(ctx, "comment_order") == "desc"),
        );
    }
    if !empty_key(&pa, "walker") {
        tracing::warn!(
            "wp_list_comments(): custom walkers are not supported; using Walker_Comment"
        );
    }
    let max_depth = value_intval(&pa["max_depth"]);
    let mut walker = WalkerComment::default();
    let output = walker.paged_walk(ctx, &list, max_depth, page, per_page, &mut pa);
    state(ctx).borrow_mut().in_comment_loop = false;
    Some(output)
}

// ---------------------------------------------------------------------------------------
// comments_template()
// ---------------------------------------------------------------------------------------

/// `_deprecated_file( $file, $version, $replacement, $message )`: fires
/// `deprecated_file_included`; the `E_USER_DEPRECATED` notice (only with `WP_DEBUG`) is
/// logged instead of printed.
pub fn deprecated_file(
    ctx: &Ctx,
    file: &str,
    version: &str,
    replacement: Option<&str>,
    message: &str,
) {
    let replacement_v = replacement.map(|r| json!(r)).unwrap_or(Value::Null);
    do_action(
        ctx,
        "deprecated_file_included",
        &[
            json!(file),
            replacement_v.clone(),
            json!(version),
            json!(message),
        ],
    );
    if ctx.cfg().constant_bool("WP_DEBUG", false)
        && rf_core::hooks::apply_filters_bool(ctx, "deprecated_file_trigger_error", true, &[])
    {
        tracing::warn!(
            file,
            version,
            replacement,
            message,
            "deprecated file included"
        );
    }
}

/// `comments_template( $file, $separate_comments )` (echoes into `ctx`).
///
/// A theme `comments.php` (PHP) cannot run: it is handed to
/// `FrontendSlots::render_classic_template` when installed, otherwise
/// theme-compat/comments.php is used (logged at `warn`).
pub fn comments_template(ctx: &Ctx, file: &str, separate_comments: bool) {
    let Some(post) = rf_query::state::global_post(ctx) else {
        return;
    };
    // `global $withcomments`: set by a caller, or by WP::register_globals() from the
    // `withcomments` query var (e.g. `/comments/feed/` → `withcomments=1`).
    let withcomments = state(ctx).borrow().withcomments
        || rf_rewrite::wp::registered_globals(ctx)
            .query_vars
            .get("withcomments")
            .is_some_and(rf_core::php::truthy);
    let none = json!("");
    if !(rf_query::conditionals::is_single(ctx, &none)
        || rf_query::conditionals::is_page(ctx, &none)
        || withcomments)
    {
        return;
    }
    let file = if file.is_empty() || file == "0" {
        "/comments.php"
    } else {
        file
    };
    let threaded = truthy(&get_option(ctx, "thread_comments"));
    let mut comment_args = json!({
        "orderby": "comment_date_gmt",
        "order": "ASC",
        "status": "approve",
        "post_id": post.id,
        "no_found_rows": false,
        "hierarchical": if threaded { json!("threaded") } else { json!(false) },
    });
    let iu = include_unapproved(ctx);
    if let Some(iu) = &iu {
        comment_args["include_unapproved"] = iu.clone();
    }
    if truthy(&get_option(ctx, "page_comments")) {
        let mut per_page = value_intval(&rf_query::conditionals::get_query_var(
            ctx,
            "comments_per_page",
            json!(""),
        ));
        if per_page == 0 {
            per_page = value_intval(&get_option(ctx, "comments_per_page"));
        }
        comment_args["number"] = json!(per_page);
        let page = value_intval(&rf_query::conditionals::get_query_var(
            ctx,
            "cpage",
            json!(""),
        ));
        if page != 0 {
            comment_args["offset"] = json!((page - 1) * per_page);
        } else if get_option_str(ctx, "default_comments_page") == "oldest" {
            comment_args["offset"] = json!(0);
        } else {
            let mut top =
                json!({"count": true, "orderby": false, "post_id": post.id, "status": "approve"});
            if threaded {
                top["parent"] = json!(0);
            }
            if let Some(iu) = &iu {
                top["include_unapproved"] = iu.clone();
            }
            let top = apply_filters(ctx, "comments_template_top_level_query_args", top, &[]);
            let count = rf_models::comments::CommentQuery::new()
                .query(ctx, &top)
                .map(|r| r.count())
                .unwrap_or(0) as i64;
            let pages = if per_page > 0 {
                (count as f64 / per_page as f64).ceil() as i64
            } else {
                0
            };
            comment_args["offset"] = json!((pages - 1) * per_page);
        }
    }
    let comment_args = apply_filters(ctx, "comments_template_query_args", comment_args, &[]);
    let (flat, max_pages) = match rf_models::comments::CommentQuery::new_with(ctx, &comment_args) {
        Ok(q) => (
            q.comments
                .as_ref()
                .map(|r| r.comments())
                .unwrap_or_default(),
            q.max_num_pages as i64,
        ),
        Err(e) => {
            tracing::warn!(error = %e, "comments_template(): comment query failed");
            (Vec::new(), 0)
        }
    };
    let filtered = apply_filters(
        ctx,
        "comments_array",
        Value::Array(flat.iter().map(comment_to_value).collect()),
        &[json!(post.id)],
    );
    let comments: Vec<Comment> = match &filtered {
        Value::Array(a) => a.iter().filter_map(comment_from_value).collect(),
        Value::Object(m) => m.values().filter_map(comment_from_value).collect(),
        _ => Vec::new(),
    };
    let mq = rf_query::state::main_query(ctx);
    {
        let mut d = mq.data_mut();
        d.comment_count = comments.len() as i64;
        d.comments = comments.clone();
        d.max_num_comment_pages = max_pages;
    }
    state(ctx).borrow_mut().comments_by_type = if separate_comments {
        rf_models::comments::separate_comments(&comments)
    } else {
        IndexMap::new()
    };
    state(ctx).borrow_mut().overridden_cpage = false;
    if rf_query::conditionals::get_query_var(ctx, "cpage", json!("")) == json!("") && max_pages > 1
    {
        let v = if get_option_str(ctx, "default_comments_page") == "newest" {
            ct::get_comment_pages_count_full(ctx, None, None, None)
        } else {
            1
        };
        rf_query::conditionals::set_query_var(ctx, "cpage", json!(v));
        state(ctx).borrow_mut().overridden_cpage = true;
    }
    let stylesheet = rf_theme::dirs::get_stylesheet_directory(ctx);
    let template = rf_theme::dirs::get_template_directory(ctx);
    let theme_template = format!("{}{file}", rf_core::util::trailingslashit(&stylesheet));
    let include = apply_filters_str(ctx, "comments_template", theme_template, &[]);
    let template_file = format!("{}{file}", rf_core::util::trailingslashit(&template));
    let found = [include, template_file]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file());
    if let Some(path) = found {
        if let Some(render) = crate::slots(ctx).render_classic_template {
            render(ctx, &path);
            return;
        }
        tracing::warn!(
            path,
            "comments_template(): theme comments templates (PHP) are not supported; using theme-compat/comments.php"
        );
    }
    theme_compat_comments(ctx);
}

/// wp-includes/theme-compat/comments.php (echoes into `ctx`).
pub fn theme_compat_comments(ctx: &Ctx) {
    deprecated_file(
        ctx,
        &sprintf(&__(ctx, "Theme without %s"), &["comments.php"]),
        "3.0.0",
        None,
        &sprintf(
            &__(ctx, "Please include a %s template in your theme."),
            &["comments.php"],
        ),
    );
    if rf_query::post_template::post_password_required(ctx, None) {
        ctx.echo(&format!(
            "\t\t<p class=\"nocomments\">{}</p>\n\t",
            __(
                ctx,
                "This post is password protected. Enter the password to view comments."
            )
        ));
        return;
    }
    ctx.echo("\n<!-- You can start editing here. -->\n\n");
    if rf_query::conditionals::have_comments(ctx) {
        ctx.echo("\t<h3 id=\"comments\">\n\t\t");
        let n = get_comments_number(ctx, 0);
        let title = format!(
            "&#8220;{}&#8221;",
            rf_query::post_template::get_the_title(ctx, None)
        );
        if n == json!("1") {
            ctx.echo(&sprintf(&__(ctx, "One response to %s"), &[&title]));
        } else {
            let count = value_intval(&n);
            ctx.echo(&sprintf(
                &_n(
                    ctx,
                    "%1$s response to %2$s",
                    "%1$s responses to %2$s",
                    count,
                ),
                &[&rf_l10n::number_format_i18n(ctx, count as f64, 0), &title],
            ));
        }
        let nav = |ctx: &Ctx| {
            format!(
                "\t<div class=\"navigation\">\n\t\t<div class=\"alignleft\">{}</div>\n\t\t<div class=\"alignright\">{}</div>\n\t</div>\n",
                rf_rewrite::nav::previous_comments_link(ctx, ""),
                rf_rewrite::nav::next_comments_link(ctx, "", 0)
            )
        };
        ctx.echo("\t</h3>\n\n");
        ctx.echo(&nav(ctx));
        ctx.echo("\n\t<ol class=\"commentlist\">\n\t");
        let list = wp_list_comments(ctx, &json!({}), None).unwrap_or_default();
        ctx.echo(&list);
        ctx.echo("\t</ol>\n\n");
        ctx.echo(&nav(ctx));
    } else {
        ctx.echo("\n\t");
        if rf_models::comments::comments_open(
            ctx,
            rf_query::state::global_post(ctx).map(|p| p.id).unwrap_or(0),
        )
        .unwrap_or(false)
        {
            ctx.echo("\t\t<!-- If comments are open, but there are no comments. -->\n\n\t");
        } else {
            ctx.echo(&format!(
                "\t\t<!-- If comments are closed. -->\n\t\t<p class=\"nocomments\">{}</p>\n\n\t",
                __(ctx, "Comments are closed.")
            ));
        }
    }
    ctx.echo("\n");
    comment_form(ctx, &json!({}), 0);
}
