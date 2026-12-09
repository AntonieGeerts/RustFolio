//! The comment-template.php / general-template.php / blocks.php pieces the comment blocks
//! need and that no earlier crate provides: `get_comment_text()`, `get_comment_date()`,
//! `get_comments_number()`, `get_comments_link()`,
//! `get_comment_reply_link()`, `get_cancel_comment_reply_link()`,
//! `get_comment_id_fields()`, `comment_form_title()`, `_get_comment_reply_id()`,
//! `comment_form()`, `wp_required_field_indicator()`, `wp_required_field_message()`,
//! `wp_comment_form_unfiltered_html_nonce()`, `build_comment_query_vars_from_block()` and
//! `get_comments_pagination_arrow()`.
//!
//! `comment_form()` can be replaced by rf-frontend's version through
//! [`crate::ContentBlockSlots::comment_form`].

use crate::util::{__, _x, esc_attr, esc_url, sprintf};
use rf_blocks::Block;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, has_action_id};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{is_numeric, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_models::comments::comment_to_value;
use rf_models::{Comment, Post};

/// `get_post( $post )` (`0` = the global post).
pub fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    if id == 0 {
        return rf_query::state::global_post(ctx);
    }
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

/// `post_password_required( $post )` for a post ID (`0` = the global post). A post that
/// does not exist is not password protected (`get_post()` returns `null`).
pub fn post_password_required(ctx: &Ctx, post_id: u64) -> bool {
    if post_id == 0 {
        return rf_query::post_template::post_password_required(ctx, None);
    }
    match get_post(ctx, post_id) {
        Some(p) => rf_query::post_template::post_password_required(ctx, Some(&p)),
        None => {
            rf_core::hooks::apply_filters_bool(ctx, "post_password_required", false, &[Value::Null])
        }
    }
}

/// `get_comment( $id )`.
pub fn get_comment(ctx: &Ctx, id: u64) -> Option<Comment> {
    if id == 0 {
        return None;
    }
    rf_models::comments::get_comment(ctx, id).ok().flatten()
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

/// `get_permalink( $post )` ('' when there is no post).
pub fn get_permalink(ctx: &Ctx, post_id: u64) -> String {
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

/// `wp_get_unapproved_comment_author_email()`. Local because rf-models' version checks the
/// moderation hash with the `nonce` salt scheme while WordPress (and rf-login, which builds
/// the link) use `wp_hash( $comment->comment_date_gmt )` = the `auth` scheme.
pub fn wp_get_unapproved_comment_author_email(ctx: &Ctx) -> String {
    let g = |k: &str| ctx.req.get.get(k).cloned().unwrap_or(Value::Null);
    let mut email = String::new();
    if truthy(&g("unapproved")) && truthy(&g("moderation-hash")) {
        let id = value_intval(&g("unapproved"));
        if let Some(c) = (id > 0).then(|| get_comment(ctx, id as u64)).flatten()
            && to_php_string(&g("moderation-hash"))
                == rf_models::users::util::wp_hash(ctx, &c.comment_date_gmt, "auth")
        {
            let expires = rf_models::posts::time::strtotime_gmt(&c.comment_date_gmt)
                .map(|t| t + 600)
                .unwrap_or(0);
            if ctx.time() < expires {
                email = c.comment_author_email;
            }
        }
    }
    if email.is_empty() {
        let commenter = rf_models::comments::wp_get_current_commenter(ctx);
        email = commenter
            .get("comment_author_email")
            .map(to_php_string)
            .unwrap_or_default();
    }
    email
}

/// `get_comment_text( $comment, $args )` (the `get_comment_text` filter).
pub fn get_comment_text(ctx: &Ctx, comment: &Comment, args: &Value) -> String {
    let mut text = comment.comment_content.clone();
    if rf_query::conditionals::is_comment_feed(ctx)
        && comment.comment_parent > 0
        && let Some(parent) = get_comment(ctx, comment.comment_parent)
    {
        let parent_link = esc_url(
            ctx,
            &rf_models::comments::template::get_comment_link(ctx, &parent, &json!({}))
                .unwrap_or_default(),
        );
        let name = rf_models::comments::template::get_comment_author(ctx, &parent);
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

/// `_get_comment_reply_id( $post )`.
pub fn get_comment_reply_id(ctx: &Ctx, post_id: u64) -> u64 {
    let Some(post) = get_post(ctx, post_id) else {
        return 0;
    };
    let Some(r) = ctx.req.get.get("replytocom") else {
        return 0;
    };
    let rs = to_php_string(r);
    if !r.is_string() && !r.is_number() || !is_numeric(&rs) {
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

/// `get_comment_reply_link( $args, $comment, $post )`. `None` for PHP's `null` / `false`.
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
    let mut args = rf_core::util::wp_parse_args(args, &defaults);
    let max_depth = value_intval(&args["max_depth"]);
    let depth = value_intval(&args["depth"]);
    args["max_depth"] = json!(max_depth);
    args["depth"] = json!(depth);
    if depth == 0 || max_depth <= depth {
        return None;
    }
    let post_id = post_id
        .filter(|p| *p > 0)
        .unwrap_or(comment.comment_post_id);
    let post = get_post(ctx, post_id)?;
    if !rf_models::comments::comments_open(ctx, post.id).unwrap_or(false) {
        return None;
    }
    let permalink = if truthy(&get_option(ctx, "page_comments")) {
        rf_models::comments::template::get_comment_link(ctx, comment, &json!({}))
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
    let s = |k: &str| args.get(k).map(to_php_string).unwrap_or_default();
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
        let author = rf_models::comments::template::get_comment_author(ctx, comment);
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
        let mut data_attribute_string = String::new();
        for (name, value) in data {
            data_attribute_string.push_str(&format!(" data-{name}=\"{}\"", esc_attr(ctx, &value)));
        }
        let data_attribute_string = crate::util::php_trim(&data_attribute_string).to_string();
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
        let cid = comment.comment_id.to_string();
        let href = rf_core::util::add_query_arg_values(
            &[
                ("replytocom", Some(json!(cid))),
                ("unapproved", None),
                ("moderation-hash", None),
            ],
            &permalink,
        );
        format!(
            "<a rel=\"nofollow\" class=\"comment-reply-link\" href=\"{}#{}\" {}{}>{}</a>",
            esc_url(ctx, &href),
            s("respond_id"),
            data_attribute_string,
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
/// what PHP echoes (sets the global `$comment` like WordPress).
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
    if let Some(c) = &comment {
        rf_query::state::with_globals_mut(ctx, |g| g.comment = Some(c.clone()));
    }
    let author = comment
        .as_ref()
        .map(|c| rf_models::comments::template::get_comment_author(ctx, c))
        .unwrap_or_default();
    let comment_author = if link_to_parent {
        format!("<a href=\"#comment-{reply_to_id}\">{author}</a>")
    } else {
        author
    };
    sprintf(reply_text, &[&comment_author])
}

/// `wp_required_field_indicator()`.
pub fn wp_required_field_indicator(ctx: &Ctx) -> String {
    let glyph = __(ctx, "*");
    let indicator = format!(
        "<span class=\"required\">{}</span>",
        crate::util::esc_html(ctx, &glyph)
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

/// `wp_comment_form_unfiltered_html_nonce()` (echoes).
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

fn arg_s(args: &Value, k: &str) -> String {
    args.get(k).map(to_php_string).unwrap_or_default()
}

/// `comment_form( $args, $post )` — echoes the form (into `ctx`'s output buffer) like PHP.
/// Uses [`crate::ContentBlockSlots::comment_form`] when the integrator installed one.
pub fn comment_form(ctx: &Ctx, args: &Value, post_id: u64) {
    if let Some(f) = ctx
        .reg::<crate::ContentBlockSlots>()
        .and_then(|s| s.comment_form.clone())
    {
        f(ctx, args, post_id);
        return;
    }
    comment_form_local(ctx, args, post_id);
}

/// The local port of `comment_form()` (see [`comment_form`]).
pub fn comment_form_local(ctx: &Ctx, args: &Value, post_id: u64) {
    let post = get_post(ctx, post_id);
    let open = post
        .as_ref()
        .is_some_and(|p| rf_models::comments::comments_open(ctx, p.id).unwrap_or(false));
    let Some(post) = post.filter(|_| open) else {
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

    let mut args = match args {
        Value::Object(m) => Value::Object(m.clone()),
        _ => json!({}),
    };
    if args.get("format").is_none_or(Value::is_null) {
        let html5 =
            rf_theme::supports::current_theme_supports(ctx, "html5", &[json!("comment-form")]);
        args["format"] = json!(if html5 { "html5" } else { "xhtml" });
    }
    let req = truthy(&get_option(ctx, "require_name_email"));
    let html5 = arg_s(&args, "format") == "html5";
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
    let cv = |k: &str| commenter.get(k).map(to_php_string).unwrap_or_default();

    let mut fields = Map::new();
    fields.insert(
        "author".into(),
        json!(format!(
            "<p class=\"comment-form-author\">{} {}</p>",
            format!("<label for=\"author\">{}{}</label>", __(ctx, "Name"), if req { required_indicator.as_str() } else { "" }),
            format!(
                "<input id=\"author\" name=\"author\" type=\"text\" value=\"{}\" size=\"30\" maxlength=\"245\" autocomplete=\"name\"{} />",
                esc_attr(ctx, &cv("comment_author")),
                if req { required_attribute } else { "" }
            )
        )),
    );
    fields.insert(
        "email".into(),
        json!(format!(
            "<p class=\"comment-form-email\">{} {}</p>",
            format!("<label for=\"email\">{}{}</label>", __(ctx, "Email"), if req { required_indicator.as_str() } else { "" }),
            format!(
                "<input id=\"email\" name=\"email\" {} value=\"{}\" size=\"30\" maxlength=\"100\" aria-describedby=\"email-notes\" autocomplete=\"email\"{} />",
                if html5 { "type=\"email\"" } else { "type=\"text\"" },
                esc_attr(ctx, &cv("comment_author_email")),
                if req { required_attribute } else { "" }
            )
        )),
    );
    fields.insert(
        "url".into(),
        json!(format!(
            "<p class=\"comment-form-url\">{} {}</p>",
            format!("<label for=\"url\">{}</label>", __(ctx, "Website")),
            format!(
                "<input id=\"url\" name=\"url\" {} value=\"{}\" size=\"30\" maxlength=\"200\" autocomplete=\"url\" />",
                if html5 { "type=\"url\"" } else { "type=\"text\"" },
                esc_attr(ctx, &cv("comment_author_url"))
            )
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

    let permalink = apply_filters_str(
        ctx,
        "the_permalink",
        get_permalink(ctx, post_id),
        &[json!(post_id)],
    );
    let must_log_in = format!(
        "<p class=\"must-log-in\">{}</p>",
        sprintf(
            &__(
                ctx,
                "You must be <a href=\"%s\">logged in</a> to post a comment."
            ),
            &[&rf_core::links::wp_login_url(ctx, &permalink, false)]
        )
    );
    let permalink2 = apply_filters_str(
        ctx,
        "the_permalink",
        get_permalink(ctx, post_id),
        &[json!(post_id)],
    );
    let logged_in_as = format!(
        "<p class=\"logged-in-as\">{}{}</p>",
        sprintf(
            &__(
                ctx,
                "Logged in as %1$s. <a href=\"%2$s\">Edit your profile</a>. <a href=\"%3$s\">Log out?</a>"
            ),
            &[
                &user_identity,
                &rf_rewrite::links::get_edit_user_link(ctx, 0),
                &rf_auth::nonces::wp_logout_url(ctx, &permalink2),
            ]
        ),
        required_text
    );
    let defaults = json!({
        "fields": fields,
        "comment_field": format!(
            "<p class=\"comment-form-comment\">{} {}</p>",
            format!("<label for=\"comment\">{}{}</label>", _x(ctx, "Comment", "noun"), required_indicator),
            format!("<textarea id=\"comment\" name=\"comment\" cols=\"45\" rows=\"8\" maxlength=\"65525\"{required_attribute}></textarea>")
        ),
        "must_log_in": must_log_in,
        "logged_in_as": logged_in_as,
        "comment_notes_before": format!(
            "<p class=\"comment-notes\">{}{}</p>",
            format!("<span id=\"email-notes\">{}</span>", __(ctx, "Your email address will not be published.")),
            required_text
        ),
        "comment_notes_after": "",
        "action": rf_core::links::site_url(ctx, "/wp-comments-post.php"),
        "novalidate": false,
        "id_form": "commentform",
        "id_submit": "submit",
        "class_container": "comment-respond",
        "class_form": "comment-form",
        "class_submit": "submit",
        "name_submit": "submit",
        "title_reply": __(ctx, "Leave a Reply"),
        "title_reply_to": __(ctx, "Leave a Reply to %s"),
        "title_reply_before": "<h3 id=\"reply-title\" class=\"comment-reply-title\">",
        "title_reply_after": "</h3>",
        "cancel_reply_before": " <small>",
        "cancel_reply_after": "</small>",
        "cancel_reply_link": __(ctx, "Cancel reply"),
        "label_submit": __(ctx, "Post Comment"),
        "submit_button": "<input name=\"%1$s\" type=\"submit\" id=\"%2$s\" class=\"%3$s\" value=\"%4$s\" />",
        "submit_field": "<p class=\"form-submit\">%1$s %2$s</p>",
        "format": "xhtml",
    });
    let filtered_defaults = apply_filters(ctx, "comment_form_defaults", defaults.clone(), &[]);
    let args = rf_core::util::wp_parse_args(&args, &filtered_defaults);
    // array_merge( $defaults, $args ).
    let mut merged = defaults.as_object().cloned().unwrap_or_default();
    if let Value::Object(a) = &args {
        for (k, v) in a {
            merged.insert(k.clone(), v.clone());
        }
    }
    let mut args = Value::Object(merged);
    if let Some(email) = args
        .get("fields")
        .and_then(|f| f.get("email"))
        .filter(|v| !v.is_null())
        .map(to_php_string)
        && !arg_s(&args, "comment_notes_before").contains("id=\"email-notes\"")
    {
        args["fields"]["email"] = json!(email.replace(" aria-describedby=\"email-notes\"", ""));
    }

    do_action(ctx, "comment_form_before", &[]);
    ctx.echo(&format!(
        "\t<div id=\"respond\" class=\"{}\">\n\t\t",
        esc_attr(ctx, &arg_s(&args, "class_container"))
    ));
    ctx.echo(&arg_s(&args, "title_reply_before"));
    let title = comment_form_title(
        ctx,
        &arg_s(&args, "title_reply"),
        &arg_s(&args, "title_reply_to"),
        true,
        post_id,
    );
    ctx.echo(&title);
    if truthy(&get_option(ctx, "thread_comments")) {
        ctx.echo(&arg_s(&args, "cancel_reply_before"));
        let link = get_cancel_comment_reply_link(ctx, &arg_s(&args, "cancel_reply_link"), 0);
        ctx.echo(&link);
        ctx.echo(&arg_s(&args, "cancel_reply_after"));
    }
    ctx.echo(&arg_s(&args, "title_reply_after"));
    if truthy(&get_option(ctx, "comment_registration")) && !ctx.is_user_logged_in() {
        ctx.echo(&arg_s(&args, "must_log_in"));
        do_action(ctx, "comment_form_must_log_in_after", &[]);
    } else {
        ctx.echo(&format!(
            "<form action=\"{}\" method=\"post\" id=\"{}\" class=\"{}\"{}>",
            esc_url(ctx, &arg_s(&args, "action")),
            esc_attr(ctx, &arg_s(&args, "id_form")),
            esc_attr(ctx, &arg_s(&args, "class_form")),
            if truthy(&args["novalidate"]) {
                " novalidate"
            } else {
                ""
            }
        ));
        do_action(ctx, "comment_form_top", &[]);
        let logged_in = ctx.is_user_logged_in();
        if logged_in {
            let s = apply_filters_str(
                ctx,
                "comment_form_logged_in",
                arg_s(&args, "logged_in_as"),
                &[commenter.clone(), json!(user_identity)],
            );
            ctx.echo(&s);
            do_action(
                ctx,
                "comment_form_logged_in_after",
                &[commenter.clone(), json!(user_identity)],
            );
        } else {
            ctx.echo(&arg_s(&args, "comment_notes_before"));
        }
        let mut comment_fields = Map::new();
        comment_fields.insert("comment".into(), args["comment_field"].clone());
        match &args["fields"] {
            Value::Object(f) => {
                for (k, v) in f {
                    comment_fields.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            Value::Array(a) => {
                for (i, v) in a.iter().enumerate() {
                    comment_fields
                        .entry(i.to_string())
                        .or_insert_with(|| v.clone());
                }
            }
            Value::Null => {}
            other => {
                comment_fields
                    .entry("0".to_string())
                    .or_insert_with(|| other.clone());
            }
        }
        let comment_fields = match apply_filters(
            ctx,
            "comment_form_fields",
            Value::Object(comment_fields),
            &[],
        ) {
            Value::Object(m) => m,
            Value::Array(a) => a
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Map::new(),
        };
        let keys: Vec<&String> = comment_fields
            .keys()
            .filter(|k| k.as_str() != "comment")
            .collect();
        let first_field = keys.first().map(|s| s.to_string());
        let last_field = keys.last().map(|s| s.to_string());
        for (name, field) in &comment_fields {
            if name == "comment" {
                let f = apply_filters(ctx, "comment_form_field_comment", field.clone(), &[]);
                ctx.echo(&to_php_string(&f));
                ctx.echo(&arg_s(&args, "comment_notes_after"));
            } else if !logged_in || !original_fields.contains_key(name) {
                if first_field.as_deref() == Some(name.as_str()) {
                    do_action(ctx, "comment_form_before_fields", &[]);
                }
                let f = apply_filters(
                    ctx,
                    &format!("comment_form_field_{name}"),
                    field.clone(),
                    &[],
                );
                ctx.echo(&format!("{}\n", to_php_string(&f)));
                if last_field.as_deref() == Some(name.as_str()) {
                    do_action(ctx, "comment_form_after_fields", &[]);
                }
            }
        }
        let submit_button = sprintf(
            &arg_s(&args, "submit_button"),
            &[
                &esc_attr(ctx, &arg_s(&args, "name_submit")),
                &esc_attr(ctx, &arg_s(&args, "id_submit")),
                &esc_attr(ctx, &arg_s(&args, "class_submit")),
                &esc_attr(ctx, &arg_s(&args, "label_submit")),
            ],
        );
        let submit_button = apply_filters_str(
            ctx,
            "comment_form_submit_button",
            submit_button,
            &[args.clone()],
        );
        let submit_field = sprintf(
            &arg_s(&args, "submit_field"),
            &[&submit_button, &get_comment_id_fields(ctx, post_id)],
        );
        let submit_field = apply_filters_str(
            ctx,
            "comment_form_submit_field",
            submit_field,
            &[args.clone()],
        );
        ctx.echo(&submit_field);
        do_action(ctx, "comment_form", &[json!(post_id)]);
        ctx.echo("</form>");
    }
    ctx.echo("\t</div><!-- #respond -->\n\t");
    do_action(ctx, "comment_form_after", &[]);
}

/// `build_comment_query_vars_from_block( $block )`.
pub fn build_comment_query_vars_from_block(ctx: &Ctx, block: &Block) -> Map<String, Value> {
    let mut args = Map::new();
    args.insert("orderby".into(), json!("comment_date_gmt"));
    args.insert("order".into(), json!("ASC"));
    args.insert("status".into(), json!("approve"));
    args.insert("no_found_rows".into(), json!(false));
    if ctx.is_user_logged_in() {
        args.insert("include_unapproved".into(), json!([ctx.current_user_id()]));
    } else {
        let email = wp_get_unapproved_comment_author_email(ctx);
        if !email.is_empty() {
            args.insert("include_unapproved".into(), json!([email]));
        }
    }
    if let Some(pid) = block
        .context
        .get("postId")
        .filter(|v| !rf_blocks::php_json::php_empty(v))
    {
        args.insert("post_id".into(), json!(value_intval(pid)));
    }
    if truthy(&get_option(ctx, "thread_comments")) {
        args.insert("hierarchical".into(), json!("threaded"));
    } else {
        args.insert("hierarchical".into(), json!(false));
    }
    let page_comments = get_option(ctx, "page_comments");
    if page_comments == json!("1") || page_comments == json!(true) {
        let per_page = get_option(ctx, "comments_per_page");
        let default_page = get_option_str(ctx, "default_comments_page");
        if rf_core::php::floatval(&to_php_string(&per_page)) > 0.0 {
            args.insert("number".into(), per_page.clone());
            let page = value_intval(&rf_query::conditionals::get_query_var(
                ctx,
                "cpage",
                json!(""),
            ));
            if page != 0 {
                args.insert("paged".into(), json!(page));
            } else if default_page == "oldest" {
                args.insert("paged".into(), json!(1));
            } else if default_page == "newest" {
                let max = comment_query_max_num_pages(ctx, &args);
                if max != 0 {
                    args.insert("paged".into(), json!(max));
                }
            }
        }
    }
    args
}

/// `( new WP_Comment_Query( $vars ) )->max_num_pages`.
pub fn comment_query_max_num_pages(ctx: &Ctx, vars: &Map<String, Value>) -> i64 {
    match rf_models::comments::query::CommentQuery::new_with(ctx, &Value::Object(vars.clone())) {
        Ok(q) => q.max_num_pages as i64,
        Err(e) => {
            tracing::warn!("WP_Comment_Query failed: {e}");
            0
        }
    }
}

/// `get_comments_pagination_arrow( $block, $pagination_type )`.
pub fn get_comments_pagination_arrow(block: &Block, pagination_type: &str) -> Option<String> {
    let arrow_attr = block
        .context
        .get("comments/paginationArrow")
        .filter(|v| !rf_blocks::php_json::php_empty(v))?;
    let attr = to_php_string(arrow_attr);
    let arrow = match (attr.as_str(), pagination_type) {
        ("arrow", "next") => "→",
        ("arrow", "previous") => "←",
        ("chevron", "next") => "»",
        ("chevron", "previous") => "«",
        _ => return None,
    };
    let classes = format!("wp-block-comments-pagination-{pagination_type}-arrow is-arrow-{attr}");
    Some(format!(
        "<span class='{classes}' aria-hidden='true'>{arrow}</span>"
    ))
}
