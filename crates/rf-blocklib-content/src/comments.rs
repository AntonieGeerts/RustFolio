//! The comment blocks: blocks/comments.php, comment-template.php, comment-author-name.php,
//! comment-content.php, comment-date.php, comment-edit-link.php, comment-reply-link.php,
//! comments-pagination*.php, comments-title.php, post-comments-count.php,
//! post-comments-form.php, post-comments-link.php, latest-comments.php and avatar.php.

use crate::comment_template::{
    build_comment_query_vars_from_block, comment_query_max_num_pages, get_comment,
    get_comment_date, get_comment_reply_link, get_comment_text, get_comments_link,
    get_comments_number, get_comments_pagination_arrow, get_post, post_password_required,
};
use crate::util::{
    __, _n, align_and_link_classes, esc_attr, esc_html, esc_url, get_str, isset, not_empty,
    sprintf, wrapper, wrapper_with_class,
};
use rf_blocks::Block;
use rf_blocks::php_json::php_empty;
use rf_core::hooks::{add_filter, apply_filters, remove_filter};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_models::Comment;
use rf_models::comments::query::{CommentsResult, ThreadedComment};
use rf_models::comments::template as ct;

fn ctx_id(block: &Block, key: &str) -> Option<u64> {
    block
        .context
        .get(key)
        .filter(|v| !v.is_null())
        .map(|v| value_intval(v).max(0) as u64)
}

fn wp_kses_none(ctx: &Ctx, s: &str) -> String {
    rf_formatting::kses::wp_kses(
        ctx,
        s,
        rf_formatting::kses::AllowedHtml::Html(&json!({})),
        &[],
    )
}

fn show_pending_links(ctx: &Ctx) -> bool {
    let commenter = rf_models::comments::wp_get_current_commenter(ctx);
    commenter.get("comment_author").is_some_and(truthy)
}

/// `get_the_title( $post )` for a post ID (`0` = the global post).
pub fn get_the_title_id(ctx: &Ctx, post_id: u64) -> String {
    if post_id == 0 {
        return rf_query::post_template::get_the_title(ctx, None);
    }
    match get_post(ctx, post_id) {
        Some(p) => rf_query::post_template::get_the_title(ctx, Some(&p)),
        None => rf_core::hooks::apply_filters_str(ctx, "the_title", "", &[json!(0)]),
    }
}

// ---------------------------------------------------------------------------------------
// core/comments

/// `render_block_core_comments( $attributes, $content, $block )`.
pub fn render_block_core_comments(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = ctx_id(block, "postId") else {
        return String::new();
    };
    let open = rf_models::comments::comments_open(ctx, post_id).unwrap_or(false);
    if !open && value_intval(&get_comments_number(ctx, post_id)) == 0 {
        return String::new();
    }
    let is_legacy =
        block.name.as_deref() == Some("core/post-comments") || not_empty(attributes, &["legacy"]);
    if !is_legacy {
        let mut b = block.clone();
        return b.render_with(ctx, false);
    }

    let post_before = rf_query::state::global_post(ctx);
    let post = get_post(ctx, post_id);
    rf_query::state::set_global_post(ctx, post.clone());
    if let Some(p) = &post {
        rf_query::conditionals::setup_postdata(ctx, p);
    }
    ctx.ob_start();
    // WordPress silences the `theme-compat/comments.php` deprecation notice meanwhile.
    add_filter(
        ctx,
        "deprecated_file_trigger_error",
        "__return_false",
        10,
        |_ctx, _v, _a| Value::Bool(false),
    );
    comments_template(ctx);
    remove_filter(
        ctx,
        "deprecated_file_trigger_error",
        "__return_false",
        Some(10),
    );
    let output = ctx.ob_get_clean().unwrap_or_default();
    rf_query::state::set_global_post(ctx, post_before);

    let mut classnames = Vec::new();
    if attributes.get("legacy").is_some_and(|v| !v.is_null()) {
        classnames.push("wp-block-post-comments".to_string());
    }
    if isset(attributes, &["textAlign"]) {
        classnames.push(format!(
            "has-text-align-{}",
            get_str(attributes, &["textAlign"])
        ));
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classnames.join(" "));
    crate::enqueue_script(ctx, "comment-reply");
    enqueue_legacy_post_comments_block_styles(ctx, block.name.as_deref().unwrap_or(""));
    format!("<div {wrapper_attributes}>{output}</div>")
}

/// `comments_template()` with its default arguments (echoes): rf-frontend's, through
/// [`crate::ContentBlockSlots::comments_template`]. Without it the legacy block renders an
/// empty wrapper (logged at `warn`).
fn comments_template(ctx: &Ctx) {
    if let Some(f) = ctx
        .reg::<crate::ContentBlockSlots>()
        .and_then(|s| s.comments_template.clone())
    {
        f(ctx);
        return;
    }
    tracing::warn!(
        "comments_template() is not wired (ContentBlockSlots::comments_template); the legacy comments block renders empty"
    );
}

#[derive(Default)]
struct LegacyStylesEnqueued(bool);

/// `enqueue_legacy_post_comments_block_styles( $block_name )`.
pub fn enqueue_legacy_post_comments_block_styles(ctx: &Ctx, block_name: &str) {
    let st = ctx.st::<LegacyStylesEnqueued>();
    if st.borrow().0 {
        return;
    }
    for handle in [
        "wp-block-post-comments",
        "wp-block-buttons",
        "wp-block-button",
    ] {
        rf_assets::loader::wp_enqueue_block_style(
            ctx,
            block_name,
            rf_assets::loader::BlockStyleArgs {
                handle: handle.into(),
                ..Default::default()
            },
        );
    }
    st.borrow_mut().0 = true;
}

/// `comments_block_form_defaults( $fields )` (filter `comment_form_defaults`).
pub fn comments_block_form_defaults(ctx: &Ctx, mut fields: Value) -> Value {
    if rf_theme::wp_is_block_theme(ctx) && fields.is_object() {
        fields["submit_button"] = json!(format!(
            "<input name=\"%1$s\" type=\"submit\" id=\"%2$s\" class=\"%3$s wp-block-button__link {}\" value=\"%4$s\" />",
            rf_theme::wp_theme_get_element_class_name("button")
        ));
        fields["submit_field"] = json!("<p class=\"form-submit wp-block-button\">%1$s %2$s</p>");
    }
    fields
}

// ---------------------------------------------------------------------------------------
// core/comment-template

fn render_comments(
    ctx: &Ctx,
    comments: &[ThreadedComment],
    block: &Block,
    thread_comments: bool,
    thread_comments_depth: i64,
) -> String {
    let globals = ct::comment_loop_globals(ctx);
    if globals.borrow().comment_depth == 0 {
        globals.borrow_mut().comment_depth = 1;
    }
    let mut content = String::new();
    for tc in comments {
        let comment = &tc.comment;
        let comment_id = comment.comment_id.to_string();
        let filter_id = format!("block_core_comment_template_render_comments_context_{comment_id}");
        let cid = comment_id.clone();
        add_filter(
            ctx,
            "render_block_context",
            &filter_id,
            1,
            move |_ctx, v, _args| {
                let mut m = match v {
                    Value::Object(m) => m,
                    Value::Array(a) => a
                        .into_iter()
                        .enumerate()
                        .map(|(i, x)| (i.to_string(), x))
                        .collect(),
                    _ => Map::new(),
                };
                m.insert("commentId".into(), json!(cid));
                Value::Object(m)
            },
        );
        let mut b = Block::new(ctx, block.parsed_block.clone(), Map::new());
        b.parsed_block_extra = block.parsed_block_extra.clone();
        let mut block_content = b.render_with(ctx, false);
        remove_filter(ctx, "render_block_context", &filter_id, Some(1));

        let comment_classes = ct::comment_class(
            ctx,
            &json!(""),
            comment,
            Some(comment.comment_post_id),
            false,
        )
        .unwrap_or_default();

        if !tc.children.is_empty() && thread_comments {
            let depth = globals.borrow().comment_depth;
            if depth < thread_comments_depth {
                globals.borrow_mut().comment_depth += 1;
                let inner = render_comments(
                    ctx,
                    &tc.children,
                    block,
                    thread_comments,
                    thread_comments_depth,
                );
                block_content.push_str(&format!("<ol>{inner}</ol>"));
                globals.borrow_mut().comment_depth -= 1;
            } else {
                block_content.push_str(&render_comments(
                    ctx,
                    &tc.children,
                    block,
                    thread_comments,
                    thread_comments_depth,
                ));
            }
        }
        content.push_str(&format!(
            "<li id=\"comment-{comment_id}\" {comment_classes}>{block_content}</li>"
        ));
    }
    content
}

/// `render_block_core_comment_template( $attributes, $content, $block )`.
pub fn render_block_core_comment_template(
    ctx: &Ctx,
    _attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = block
        .context
        .get("postId")
        .filter(|v| !php_empty(v))
        .map(|v| value_intval(v).max(0) as u64)
    else {
        return String::new();
    };
    if post_password_required(ctx, post_id) {
        return String::new();
    }
    let vars = build_comment_query_vars_from_block(ctx, block);
    let result = match rf_models::comments::query::get_comments(ctx, &Value::Object(vars)) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("comment template query failed: {e}");
            return String::new();
        }
    };
    let mut comments: Vec<ThreadedComment> = match result {
        CommentsResult::Threaded(t) => t,
        CommentsResult::Comments(c) => c
            .into_iter()
            .map(|comment| ThreadedComment {
                comment,
                children: Vec::new(),
            })
            .collect(),
        _ => Vec::new(),
    };
    if comments.is_empty() {
        return String::new();
    }
    if get_option_str(ctx, "comment_order") == "desc" {
        comments.reverse();
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    let thread_comments = truthy(&get_option(ctx, "thread_comments"));
    let depth = value_intval(&get_option(ctx, "thread_comments_depth"));
    format!(
        "<ol {wrapper_attributes}>{}</ol>",
        render_comments(ctx, &comments, block, thread_comments, depth)
    )
}

// ---------------------------------------------------------------------------------------
// core/comment-author-name, comment-content, comment-date, comment-edit-link, comment-reply-link

fn block_comment(ctx: &Ctx, block: &Block) -> Option<Comment> {
    let id = ctx_id(block, "commentId")?;
    get_comment(ctx, id)
}

/// `render_block_core_comment_author_name()`.
pub fn render_block_core_comment_author_name(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if ctx_id(block, "commentId").is_none() {
        return String::new();
    }
    let comment = block_comment(ctx, block);
    let show_pending_links = show_pending_links(ctx);
    let Some(comment) = comment else {
        return String::new();
    };
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let mut comment_author = ct::get_comment_author(ctx, &comment);
    let link = ct::get_comment_author_url(ctx, &comment);
    if !link.is_empty()
        && link != "0"
        && not_empty(attributes, &["isLink"])
        && not_empty(attributes, &["linkTarget"])
    {
        comment_author = format!(
            "<a rel=\"external nofollow ugc\" href=\"{}\" target=\"{}\" >{}</a>",
            esc_url(ctx, &link),
            esc_attr(ctx, &get_str(attributes, &["linkTarget"])),
            comment_author
        );
    }
    if comment.comment_approved == "0" && !show_pending_links {
        comment_author = wp_kses_none(ctx, &comment_author);
    }
    format!("<div {wrapper_attributes}>{comment_author}</div>")
}

/// `render_block_core_comment_content()`.
pub fn render_block_core_comment_content(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if ctx_id(block, "commentId").is_none() {
        return String::new();
    }
    let comment = block_comment(ctx, block);
    let show_pending_links = show_pending_links(ctx);
    let Some(comment) = comment else {
        return String::new();
    };
    let args = json!([]);
    let comment_text = get_comment_text(ctx, &comment, &args);
    if comment_text.is_empty() || comment_text == "0" {
        return String::new();
    }
    let mut comment_text = to_php_string(&apply_filters(
        ctx,
        "comment_text",
        json!(comment_text),
        &[rf_models::comments::comment_to_value(&comment), args],
    ));
    let mut moderation_note = String::new();
    if comment.comment_approved == "0" {
        let commenter = rf_models::comments::wp_get_current_commenter(ctx);
        let note = if commenter.get("comment_author_email").is_some_and(truthy) {
            __(ctx, "Your comment is awaiting moderation.")
        } else {
            __(
                ctx,
                "Your comment is awaiting moderation. This is a preview; your comment will be visible after it has been approved.",
            )
        };
        moderation_note = format!("<p><em class=\"comment-awaiting-moderation\">{note}</em></p>");
        if !show_pending_links {
            comment_text = wp_kses_none(ctx, &comment_text);
        }
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<div {wrapper_attributes}>{moderation_note}{comment_text}</div>")
}

/// `render_block_core_comment_date()`.
pub fn render_block_core_comment_date(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(comment) = block_comment(ctx, block) else {
        return String::new();
    };
    let classes = if isset(attributes, &["style", "elements", "link", "color", "text"]) {
        "has-link-color"
    } else {
        ""
    };
    let wrapper_attributes = wrapper_with_class(ctx, classes);
    let format = get_str(attributes, &["format"]);
    let formatted_date = if isset(attributes, &["format"]) && format == "human-diff" {
        let u = rf_core::php::intval(&get_comment_date(ctx, "U", &comment));
        sprintf(
            &__(ctx, "%s ago"),
            &[&rf_l10n::human_time_diff(ctx, u, None)],
        )
    } else {
        let f = if not_empty(attributes, &["format"]) {
            format
        } else {
            String::new()
        };
        get_comment_date(ctx, &f, &comment)
    };
    let link = ct::get_comment_link(ctx, &comment, &json!({})).unwrap_or_default();
    let formatted_date = if not_empty(attributes, &["isLink"]) {
        format!(
            "<a href=\"{}\">{}</a>",
            esc_url(ctx, &link),
            esc_html(ctx, &formatted_date)
        )
    } else {
        esc_html(ctx, &formatted_date)
    };
    format!(
        "<div {wrapper_attributes}><time datetime=\"{}\">{formatted_date}</time></div>",
        esc_attr(ctx, &get_comment_date(ctx, "c", &comment))
    )
}

/// `render_block_core_comment_edit_link()`.
pub fn render_block_core_comment_edit_link(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(raw) = block.context.get("commentId").filter(|v| !v.is_null()) else {
        return String::new();
    };
    let comment_id = value_intval(raw).max(0) as u64;
    if !rf_models::capabilities::current_user_can(ctx, "edit_comment", std::slice::from_ref(raw)) {
        return String::new();
    }
    let edit_comment_link =
        rf_rewrite::links::get_edit_comment_link(ctx, comment_id, "display").unwrap_or_default();
    let mut link_atts = String::new();
    if not_empty(attributes, &["linkTarget"]) {
        link_atts.push_str(&format!(
            "target=\"{}\"",
            esc_attr(ctx, &get_str(attributes, &["linkTarget"]))
        ));
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!(
        "<div {wrapper_attributes}><a href=\"{}\" {link_atts}>{}</a></div>",
        esc_url(ctx, &edit_comment_link),
        rf_l10n::esc_html__(ctx, "Edit", "default")
    )
}

/// `render_block_core_comment_reply_link()`.
pub fn render_block_core_comment_reply_link(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if ctx_id(block, "commentId").is_none() {
        return String::new();
    }
    if !truthy(&get_option(ctx, "thread_comments")) {
        return String::new();
    }
    let Some(comment) = block_comment(ctx, block) else {
        return String::new();
    };
    let mut depth = 1;
    let max_depth = get_option(ctx, "thread_comments_depth");
    let mut parent_id = comment.comment_parent;
    while parent_id != 0 {
        depth += 1;
        parent_id = get_comment(ctx, parent_id)
            .map(|c| c.comment_parent)
            .unwrap_or(0);
    }
    let Some(link) = get_comment_reply_link(
        ctx,
        &json!({"depth": depth, "max_depth": max_depth}),
        &comment,
        None,
    ) else {
        return String::new();
    };
    if link.is_empty() || link == "0" {
        return String::new();
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<div {wrapper_attributes}>{link}</div>")
}

// ---------------------------------------------------------------------------------------
// core/comments-pagination (+ next / numbers / previous), core/comments-title

/// `render_block_core_comments_pagination( $attributes, $content )`.
pub fn render_block_core_comments_pagination(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if crate::util::php_trim(content).is_empty() {
        return String::new();
    }
    if rf_query::post_template::post_password_required(ctx, None) {
        return String::new();
    }
    let classes = if isset(attributes, &["style", "elements", "link", "color", "text"]) {
        "has-link-color"
    } else {
        ""
    };
    let label = __(ctx, "Comments pagination");
    let wrapper_attributes = wrapper(ctx, &[("aria-label", &label), ("class", classes)]);
    format!("<nav {wrapper_attributes}>{content}</nav>")
}

/// `render_block_core_comments_pagination_next()`.
pub fn render_block_core_comments_pagination_next(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if block.context.get("postId").is_none_or(php_empty) {
        return String::new();
    }
    let comment_vars = build_comment_query_vars_from_block(ctx, block);
    let max_page = comment_query_max_num_pages(ctx, &comment_vars);
    let default_label = __(ctx, "Newer Comments");
    let label = if not_empty(attributes, &["label"]) {
        get_str(attributes, &["label"])
    } else {
        default_label
    };
    let pagination_arrow = get_comments_pagination_arrow(block, "next");
    // `add_filter( 'next_comments_link_attributes', $filter_link_attributes )`; WordPress
    // then removes `next_posts_link_attributes` instead, so the filter stays.
    add_filter(
        ctx,
        "next_comments_link_attributes",
        "render_block_core_comments_pagination_next_link_attributes",
        10,
        |ctx, _v, _a| json!(rf_blocks::get_block_wrapper_attributes(ctx, &Map::new())),
    );
    let mut label = esc_html(ctx, &label);
    if let Some(arrow) = pagination_arrow {
        label.push_str(&arrow);
    }
    let page = comment_vars.get("paged").map(value_intval);
    rf_rewrite::nav::get_next_comments_link(ctx, &label, max_page, page).unwrap_or_default()
}

/// `render_block_core_comments_pagination_numbers()`.
pub fn render_block_core_comments_pagination_numbers(
    ctx: &Ctx,
    _attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if block.context.get("postId").is_none_or(php_empty) {
        return String::new();
    }
    let comment_vars = build_comment_query_vars_from_block(ctx, block);
    let total = comment_query_max_num_pages(ctx, &comment_vars);
    let current = comment_vars
        .get("paged")
        .filter(|v| !php_empty(v))
        .cloned()
        .unwrap_or(Value::Null);
    let content = rf_rewrite::nav::paginate_comments_links(
        ctx,
        &json!({"total": total, "current": current, "prev_next": false, "echo": false}),
    );
    if php_empty(&content) {
        return String::new();
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    format!(
        "<div {wrapper_attributes}>{}</div>",
        to_php_string(&content)
    )
}

/// `render_block_core_comments_pagination_previous()`.
pub fn render_block_core_comments_pagination_previous(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let default_label = __(ctx, "Older Comments");
    let label = if not_empty(attributes, &["label"]) {
        get_str(attributes, &["label"])
    } else {
        default_label
    };
    let pagination_arrow = get_comments_pagination_arrow(block, "previous");
    let mut label = esc_html(ctx, &label);
    if let Some(arrow) = pagination_arrow {
        label = format!("{arrow}{label}");
    }
    let filter_id = "render_block_core_comments_pagination_previous_link_attributes";
    add_filter(
        ctx,
        "previous_comments_link_attributes",
        filter_id,
        10,
        |ctx, _v, _a| json!(rf_blocks::get_block_wrapper_attributes(ctx, &Map::new())),
    );
    let comment_vars = build_comment_query_vars_from_block(ctx, block);
    let page = comment_vars.get("paged").map(value_intval);
    let link = rf_rewrite::nav::get_previous_comments_link(ctx, &label, page);
    remove_filter(
        ctx,
        "previous_comments_link_attributes",
        filter_id,
        Some(10),
    );
    link.unwrap_or_default()
}

/// `render_block_core_comments_title( $attributes )`.
pub fn render_block_core_comments_title(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    _block: &Block,
) -> String {
    if rf_query::post_template::post_password_required(ctx, None) {
        return String::new();
    }
    let align_class_name = if not_empty(attributes, &["textAlign"]) {
        format!("has-text-align-{}", get_str(attributes, &["textAlign"]))
    } else {
        String::new()
    };
    let show_post_title = not_empty(attributes, &["showPostTitle"]);
    let show_comments_count = not_empty(attributes, &["showCommentsCount"]);
    let wrapper_attributes = wrapper_with_class(ctx, &align_class_name);
    let comments_count = get_comments_number(ctx, 0);
    let post_title = rf_query::post_template::get_the_title(ctx, None);
    let tag_name = if isset(attributes, &["level"]) {
        format!("h{}", get_str(attributes, &["level"]))
    } else {
        "h2".to_string()
    };
    let is = |s: &str| comments_count == json!(s);
    if is("0") {
        return String::new();
    }
    let n = value_intval(&comments_count);
    let count_i18n = || {
        rf_l10n::number_format_i18n(
            ctx,
            rf_core::php::floatval(&to_php_string(&comments_count)),
            0,
        )
    };
    let comments_title = if show_comments_count {
        if show_post_title {
            if is("1") {
                sprintf(&__(ctx, "One response to &#8220;%s&#8221;"), &[&post_title])
            } else {
                sprintf(
                    &_n(
                        ctx,
                        "%1$s response to &#8220;%2$s&#8221;",
                        "%1$s responses to &#8220;%2$s&#8221;",
                        n,
                    ),
                    &[&count_i18n(), &post_title],
                )
            }
        } else if is("1") {
            __(ctx, "One response")
        } else {
            sprintf(&_n(ctx, "%s response", "%s responses", n), &[&count_i18n()])
        }
    } else if show_post_title {
        if is("1") {
            sprintf(&__(ctx, "Response to &#8220;%s&#8221;"), &[&post_title])
        } else {
            sprintf(&__(ctx, "Responses to &#8220;%s&#8221;"), &[&post_title])
        }
    } else if is("1") {
        __(ctx, "Response")
    } else {
        __(ctx, "Responses")
    };
    format!("<{tag_name} id=\"comments\" {wrapper_attributes}>{comments_title}</{tag_name}>")
}

// ---------------------------------------------------------------------------------------
// core/post-comments-count, post-comments-form, post-comments-link

/// `render_block_core_post_comments_count()`.
pub fn render_block_core_post_comments_count(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = ctx_id(block, "postId") else {
        return String::new();
    };
    let mut classes = String::new();
    if isset(attributes, &["textAlign"]) {
        classes.push_str(&format!(
            "has-text-align-{}",
            get_str(attributes, &["textAlign"])
        ));
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classes);
    format!(
        "<div {wrapper_attributes}>{}</div>",
        to_php_string(&get_comments_number(ctx, post_id))
    )
}

/// `post_comments_form_block_form_defaults( $fields )`.
pub fn post_comments_form_block_form_defaults(ctx: &Ctx, mut fields: Value) -> Value {
    if rf_theme::wp_is_block_theme(ctx) && fields.is_object() {
        fields["submit_button"] = json!(format!(
            "<input name=\"%1$s\" type=\"submit\" id=\"%2$s\" class=\"wp-block-button__link {}\" value=\"%4$s\" />",
            rf_theme::wp_theme_get_element_class_name("button")
        ));
        fields["submit_field"] = json!("<p class=\"form-submit wp-block-button\">%1$s %2$s</p>");
    }
    fields
}

/// `render_block_core_post_comments_form()`.
pub fn render_block_core_post_comments_form(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = ctx_id(block, "postId") else {
        return String::new();
    };
    if post_password_required(ctx, post_id) {
        return String::new();
    }
    let mut classes = vec!["comment-respond".to_string()];
    classes.extend(align_and_link_classes(attributes));
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    add_filter(
        ctx,
        "comment_form_defaults",
        "post_comments_form_block_form_defaults",
        10,
        |ctx, v, _a| post_comments_form_block_form_defaults(ctx, v),
    );
    ctx.ob_start();
    crate::comment_template::comment_form(ctx, &json!([]), post_id);
    let form = ctx.ob_get_clean().unwrap_or_default();
    remove_filter(
        ctx,
        "comment_form_defaults",
        "post_comments_form_block_form_defaults",
        Some(10),
    );
    let form = form.replace("class=\"comment-respond\"", &wrapper_attributes);
    crate::enqueue_script(ctx, "comment-reply");
    form
}

/// `render_block_core_post_comments_link()`.
pub fn render_block_core_post_comments_link(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = ctx_id(block, "postId") else {
        return String::new();
    };
    if !rf_models::comments::comments_open(ctx, post_id).unwrap_or(false) {
        return String::new();
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let comments_number = value_intval(&get_comments_number(ctx, post_id));
    let comments_link = get_comments_link(ctx, post_id);
    let post_title = get_the_title_id(ctx, post_id);
    let comment_html = if comments_number == 0 {
        sprintf(
            &__(
                ctx,
                "No comments<span class=\"screen-reader-text\"> on %s</span>",
            ),
            &[&post_title],
        )
    } else {
        sprintf(
            &_n(
                ctx,
                "%1$s comment<span class=\"screen-reader-text\"> on %2$s</span>",
                "%1$s comments<span class=\"screen-reader-text\"> on %2$s</span>",
                comments_number,
            ),
            &[
                &esc_html(
                    ctx,
                    &rf_l10n::number_format_i18n(ctx, comments_number as f64, 0),
                ),
                &post_title,
            ],
        )
    };
    format!(
        "<div {wrapper_attributes}><a href={}>{comment_html}</a></div>",
        esc_url(ctx, &comments_link)
    )
}

// ---------------------------------------------------------------------------------------
// core/latest-comments

/// `wp_latest_comments_draft_or_post_title( $post )`.
pub fn wp_latest_comments_draft_or_post_title(ctx: &Ctx, post_id: u64) -> String {
    let title = get_the_title_id(ctx, post_id);
    if title.is_empty() || title == "0" {
        __(ctx, "(no title)")
    } else {
        title
    }
}

/// `render_block_core_latest_comments( $attributes )`.
pub fn render_block_core_latest_comments(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    _block: &Block,
) -> String {
    let display_content = if isset(attributes, &["displayExcerpt"]) {
        if truthy(&attributes["displayExcerpt"]) {
            "excerpt".to_string()
        } else {
            "none".to_string()
        }
    } else if isset(attributes, &["displayContent"]) {
        get_str(attributes, &["displayContent"])
    } else {
        "excerpt".to_string()
    };
    let args = apply_filters(
        ctx,
        "widget_comments_args",
        json!({"number": attributes.get("commentsToShow").cloned().unwrap_or(Value::Null), "status": "approve", "post_status": "publish"}),
        &[json!([])],
    );
    let comments: Vec<Comment> = match rf_models::comments::query::get_comments(ctx, &args) {
        Ok(r) => r.comments(),
        Err(e) => {
            tracing::warn!("latest comments query failed: {e}");
            Vec::new()
        }
    };
    let display_avatar = attributes.get("displayAvatar").is_some_and(truthy);
    let display_date = attributes.get("displayDate").is_some_and(truthy);
    let mut list_items_markup = String::new();
    if !comments.is_empty() {
        let mut post_ids: Vec<u64> = Vec::new();
        for c in &comments {
            if !post_ids.contains(&c.comment_post_id) {
                post_ids.push(c.comment_post_id);
            }
        }
        let _ = rf_models::posts::_prime_post_caches(ctx, &post_ids, false);
        for comment in &comments {
            list_items_markup.push_str("<li class=\"wp-block-latest-comments__comment\">");
            if display_avatar {
                let avatar = rf_rewrite::avatar::get_avatar(
                    ctx,
                    &rf_rewrite::avatar::AvatarSubject::Comment(comment.clone()),
                    48,
                    "",
                    "",
                    &json!({"class": "wp-block-latest-comments__comment-avatar"}),
                );
                if let Some(a) = avatar.filter(|a| !a.is_empty()) {
                    list_items_markup.push_str(&a);
                }
            }
            list_items_markup.push_str("<article>");
            list_items_markup.push_str("<footer class=\"wp-block-latest-comments__comment-meta\">");
            let mut author_url = ct::get_comment_author_url(ctx, comment);
            if (author_url.is_empty() || author_url == "0") && comment.user_id != 0 {
                author_url =
                    rf_rewrite::links::get_author_posts_url(ctx, comment.user_id as i64, "");
            }
            let author_markup = if !author_url.is_empty() && author_url != "0" {
                format!(
                    "<a class=\"wp-block-latest-comments__comment-author\" href=\"{}\">{}</a>",
                    esc_url(ctx, &author_url),
                    ct::get_comment_author(ctx, comment)
                )
            } else {
                format!(
                    "<span class=\"wp-block-latest-comments__comment-author\">{}</span>",
                    ct::get_comment_author(ctx, comment)
                )
            };
            let post_title = format!(
                "<a class=\"wp-block-latest-comments__comment-link\" href=\"{}\">{}</a>",
                esc_url(
                    ctx,
                    &ct::get_comment_link(ctx, comment, &json!({})).unwrap_or_default()
                ),
                wp_latest_comments_draft_or_post_title(ctx, comment.comment_post_id)
            );
            list_items_markup.push_str(&sprintf(
                &__(ctx, "%1$s on %2$s"),
                &[&author_markup, &post_title],
            ));
            if display_date {
                let u = rf_core::php::intval(&get_comment_date(ctx, "U", comment));
                list_items_markup.push_str(&format!(
                    "<time datetime=\"{}\" class=\"wp-block-latest-comments__comment-date\">{}</time>",
                    esc_attr(ctx, &get_comment_date(ctx, "c", comment)),
                    rf_l10n::date_i18n(ctx, &get_option_str(ctx, "date_format"), Some(u), false)
                ));
            }
            list_items_markup.push_str("</footer>");
            if display_content == "full" {
                let text = if post_password_required(ctx, comment.comment_post_id) {
                    __(ctx, "Password protected")
                } else {
                    get_comment_text(ctx, comment, &json!([]))
                };
                list_items_markup.push_str(&format!(
                    "<div class=\"wp-block-latest-comments__comment-excerpt\">{}</div>",
                    rf_formatting::wpautop(&text, true)
                ));
            } else if display_content == "excerpt" {
                let excerpt = ct::get_comment_excerpt(ctx, comment).unwrap_or_default();
                list_items_markup.push_str(&format!(
                    "<div class=\"wp-block-latest-comments__comment-excerpt\">{}</div>",
                    rf_formatting::wpautop(&excerpt, true)
                ));
            }
            list_items_markup.push_str("</article></li>");
        }
    }
    let mut classnames = Vec::new();
    if display_avatar {
        classnames.push("has-avatars");
    }
    if display_date {
        classnames.push("has-dates");
    }
    if display_content != "none" {
        classnames.push("has-excerpts");
    }
    if comments.is_empty() {
        classnames.push("no-comments");
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classnames.join(" "));
    if !comments.is_empty() {
        format!("<ol {wrapper_attributes}>{list_items_markup}</ol>")
    } else {
        format!(
            "<div {wrapper_attributes}>{}</div>",
            __(ctx, "No comments to show.")
        )
    }
}

// ---------------------------------------------------------------------------------------
// core/avatar

/// `get_block_core_avatar_border_attributes( $attributes )` → (class, style).
pub fn get_block_core_avatar_border_attributes(ctx: &Ctx, attributes: &Value) -> (String, String) {
    let border_styles = crate::media::border_styles_from_attributes(attributes);
    let styles = rf_themejson::style_engine::wp_style_engine_get_styles(
        ctx,
        &json!({"border": border_styles}),
        &rf_themejson::style_engine::StyleEngineOptions::default(),
    );
    let class = styles
        .classnames
        .clone()
        .filter(|c| !c.is_empty() && c != "0")
        .unwrap_or_default();
    let style = styles
        .css
        .clone()
        .filter(|c| !c.is_empty() && c != "0")
        .unwrap_or_default();
    (class, style)
}

/// `render_block_core_avatar( $attributes, $content, $block )`.
pub fn render_block_core_avatar(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let size = attributes
        .get("size")
        .filter(|v| !v.is_null())
        .map(value_intval)
        .unwrap_or(96);
    let wrapper_attributes = wrapper(ctx, &[]);
    let (border_class, border_style) = get_block_core_avatar_border_attributes(ctx, attributes);
    let image_classes = if border_class.is_empty() {
        "wp-block-avatar__image".to_string()
    } else {
        format!("wp-block-avatar__image {border_class}")
    };
    let image_styles = if border_style.is_empty() {
        String::new()
    } else {
        format!(" style=\"{}\"", esc_attr(ctx, &border_style))
    };
    let link_target = get_str(attributes, &["linkTarget"]);
    let is_link = attributes.get("isLink").is_some_and(truthy);

    if block.context.get("commentId").is_none_or(Value::is_null) {
        let author_id: Value = if isset(attributes, &["userId"]) {
            attributes["userId"].clone()
        } else if let Some(pid) = block.context.get("postId").filter(|v| !v.is_null()) {
            let post = rf_models::posts::get_post(ctx, value_intval(pid).max(0) as u64)
                .ok()
                .flatten();
            post.map(|p| json!(p.post_author.to_string()))
                .unwrap_or(json!(""))
        } else {
            rf_query::conditionals::get_query_var(ctx, "author", json!(""))
        };
        if php_empty(&author_id) {
            return String::new();
        }
        let author_id = value_intval(&author_id).max(0) as u64;
        let author_name =
            rf_query::author_template::get_the_author_meta(ctx, "display_name", author_id);
        let alt = sprintf(&__(ctx, "%s Avatar"), &[&author_name]);
        let mut avatar_block = rf_rewrite::avatar::get_avatar(
            ctx,
            &rf_rewrite::avatar::AvatarSubject::Id(author_id),
            size,
            "",
            &alt,
            &json!({"extra_attr": image_styles, "class": image_classes}),
        )
        .unwrap_or_default();
        if is_link {
            let mut label = String::new();
            if link_target == "_blank" {
                label = format!(
                    "aria-label=\"{}\"",
                    esc_attr(
                        ctx,
                        &sprintf(
                            &__(ctx, "(%s author archive, opens in a new tab)"),
                            &[&author_name]
                        )
                    )
                );
            }
            avatar_block = format!(
                "<a href=\"{}\" target=\"{}\" {label} class=\"wp-block-avatar__link\">{avatar_block}</a>",
                esc_url(
                    ctx,
                    &rf_rewrite::links::get_author_posts_url(ctx, author_id as i64, "")
                ),
                esc_attr(ctx, &link_target)
            );
        }
        return format!("<div {wrapper_attributes}>{avatar_block}</div>");
    }
    let Some(comment) = block_comment(ctx, block) else {
        return String::new();
    };
    let alt = sprintf(&__(ctx, "%s Avatar"), &[&comment.comment_author]);
    let mut avatar_block = rf_rewrite::avatar::get_avatar(
        ctx,
        &rf_rewrite::avatar::AvatarSubject::Comment(comment.clone()),
        size,
        "",
        &alt,
        &json!({"extra_attr": image_styles, "class": image_classes}),
    )
    .unwrap_or_default();
    if is_link && !comment.comment_author_url.is_empty() {
        let mut label = String::new();
        if link_target == "_blank" {
            label = format!(
                "aria-label=\"{}\"",
                esc_attr(
                    ctx,
                    &sprintf(
                        &__(ctx, "(%s website link, opens in a new tab)"),
                        &[&comment.comment_author]
                    )
                )
            );
        }
        avatar_block = format!(
            "<a href=\"{}\" target=\"{}\" {label} class=\"wp-block-avatar__link\">{avatar_block}</a>",
            esc_url(ctx, &comment.comment_author_url),
            esc_attr(ctx, &link_target)
        );
    }
    format!("<div {wrapper_attributes}>{avatar_block}</div>")
}
