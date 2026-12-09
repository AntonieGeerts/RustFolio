//! comment-template.php functions that only need the data layer:
//! `get_comment_author()`, `get_comment_author_url()`, `get_comment_author_link()`,
//! `get_comment_excerpt()`, `get_comment_class()`, `get_comment_type()`,
//! `get_comment_link()`, and the full `get_comment_pages_count()` (with the `$wp_query`
//! fallbacks).
//!
//! Pieces owned by later crates come in through [`CommentTemplateBridges`] (app registry):
//! rf-formatting's `esc_url()` / `wp_is_internal_link()` / `wp_trim_words()`, rf-query's
//! loop state (`get_query_var()`, `$in_comment_loop`, `$wp_query->comments`,
//! `max_num_comment_pages`) and rf-rewrite's `using_permalinks()`,
//! `comments_pagination_base` and `user_trailingslashit()`. Without them, local fallbacks
//! (plain permalinks, a conservative `esc_url`, no loop) are used.
//!
//! The comment-loop globals `$comment_alt`, `$comment_depth` and `$comment_thread_alt`
//! live in [`CommentLoopGlobals`] (per request); the comment walker sets `comment_depth`.

use super::{comment_to_value, get_page_of_comment};
use crate::types::Comment;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::get_option;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, RfResult, Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// `(ctx, url, protocols) -> esc_url( $url, $protocols )`.
pub type EscUrlFn = Arc<dyn Fn(&Ctx, &str, &[&str]) -> String + Send + Sync>;
/// `(ctx, link) -> wp_is_internal_link( $link )`.
pub type IsInternalLinkFn = Arc<dyn Fn(&Ctx, &str) -> bool + Send + Sync>;
/// `(ctx, text, num_words, more) -> wp_trim_words( $text, $num_words, $more )`.
pub type TrimWordsFn = Arc<dyn Fn(&Ctx, &str, i64, &str) -> String + Send + Sync>;
/// `(ctx, var) -> get_query_var( $var )`.
pub type QueryVarFn = Arc<dyn Fn(&Ctx, &str) -> Value + Send + Sync>;
/// A per-request boolean (`$in_comment_loop`, `using_permalinks()`).
pub type CtxBoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;
/// A per-request integer (`$wp_query->max_num_comment_pages`).
pub type CtxIntFn = Arc<dyn Fn(&Ctx) -> i64 + Send + Sync>;
/// A per-request string (`$wp_rewrite->comments_pagination_base`).
pub type CtxStringFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;
/// `(ctx) -> $wp_query->comments`.
pub type CtxCommentsFn = Arc<dyn Fn(&Ctx) -> Vec<Comment> + Send + Sync>;
/// `(ctx, url, type) -> user_trailingslashit( $url, $type )`.
pub type TrailingSlashFn = Arc<dyn Fn(&Ctx, &str, &str) -> String + Send + Sync>;

/// Slots for the comment-template functions (see the module docs).
#[derive(Default, Clone)]
pub struct CommentTemplateBridges {
    /// rf-formatting `esc_url( $url, $protocols )`.
    pub esc_url: Option<EscUrlFn>,
    /// rf-formatting `wp_is_internal_link()`.
    pub wp_is_internal_link: Option<IsInternalLinkFn>,
    /// rf-formatting `wp_trim_words()`.
    pub wp_trim_words: Option<TrimWordsFn>,
    /// rf-query `get_query_var()` (`cpage`, `comments_per_page`).
    pub get_query_var: Option<QueryVarFn>,
    /// rf-query `$in_comment_loop`.
    pub in_comment_loop: Option<CtxBoolFn>,
    /// rf-query `$wp_query->max_num_comment_pages`.
    pub max_num_comment_pages: Option<CtxIntFn>,
    /// rf-query `$wp_query->comments`.
    pub query_comments: Option<CtxCommentsFn>,
    /// rf-rewrite `$wp_rewrite->using_permalinks()`.
    pub using_permalinks: Option<CtxBoolFn>,
    /// rf-rewrite `$wp_rewrite->comments_pagination_base`.
    pub comments_pagination_base: Option<CtxStringFn>,
    /// rf-rewrite `user_trailingslashit()`.
    pub user_trailingslashit: Option<TrailingSlashFn>,
}

fn bridges(ctx: &Ctx) -> CommentTemplateBridges {
    ctx.reg::<CommentTemplateBridges>().cloned().unwrap_or_default()
}

/// The comment-loop globals `$comment_alt`, `$comment_depth`, `$comment_thread_alt`.
#[derive(Debug, Clone, Default)]
pub struct CommentLoopGlobals {
    pub comment_alt: i64,
    pub comment_depth: i64,
    pub comment_thread_alt: i64,
}

/// The per-request [`CommentLoopGlobals`].
pub fn comment_loop_globals(ctx: &Ctx) -> Rc<RefCell<CommentLoopGlobals>> {
    ctx.st::<CommentLoopGlobals>()
}

fn get_query_var(ctx: &Ctx, var: &str) -> Value {
    match bridges(ctx).get_query_var {
        Some(f) => f(ctx, var),
        None => json!(""),
    }
}

/// `get_comment_author( $comment )`.
pub fn get_comment_author(ctx: &Ctx, comment: &Comment) -> String {
    let author = if comment.comment_author.is_empty() || comment.comment_author == "0" {
        let user = if comment.user_id > 0 { crate::users::get_userdata(ctx, comment.user_id).ok().flatten() } else { None };
        match user {
            Some(u) => u.display_name,
            None => rf_core::l10n::__(ctx, "Anonymous", "default"),
        }
    } else {
        comment.comment_author.clone()
    };
    apply_filters_str(ctx, "get_comment_author", author, &[json!(comment.comment_id.to_string()), comment_to_value(comment)])
}

/// `esc_url( $url, $protocols )` through the bridge (fallback: a conservative local port).
fn esc_url(ctx: &Ctx, url: &str, protocols: &[&str]) -> String {
    if let Some(f) = bridges(ctx).esc_url {
        return f(ctx, url, protocols);
    }
    let out = crate::posts::formatting::esc_url_local(url, "display");
    if let Some(colon) = out.find(':') {
        let scheme = out[..colon].to_ascii_lowercase();
        if !scheme.contains(['/', '?', '#']) && !protocols.contains(&scheme.as_str()) {
            return String::new();
        }
    }
    out
}

/// `get_comment_author_url( $comment )`.
pub fn get_comment_author_url(ctx: &Ctx, comment: &Comment) -> String {
    let url = if comment.comment_author_url == "http://" { "" } else { comment.comment_author_url.as_str() };
    let url = esc_url(ctx, url, &["http", "https"]);
    apply_filters_str(ctx, "get_comment_author_url", url, &[json!(comment.comment_id.to_string()), comment_to_value(comment)])
}

/// `wp_is_internal_link( $link )` through the bridge (fallback: scheme in the allowed
/// protocols and host in `wp_internal_hosts()`).
pub fn wp_is_internal_link(ctx: &Ctx, link: &str) -> bool {
    if let Some(f) = bridges(ctx).wp_is_internal_link {
        return f(ctx, link);
    }
    let link = link.to_lowercase();
    const PROTOCOLS: &[&str] = &[
        "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp", "feed", "telnet",
        "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
    ];
    let Some(parsed) = rf_core::url::parse_url(&link) else { return false };
    if !parsed.scheme.as_deref().is_some_and(|s| PROTOCOLS.contains(&s)) {
        return false;
    }
    let Some(host) = parsed.host else { return false };
    let home_host = rf_core::url::parse_url(&rf_core::links::home_url(ctx, "")).and_then(|p| p.host).unwrap_or_default();
    let hosts = apply_filters(ctx, "wp_internal_hosts", json!([home_host]), &[]);
    let hosts: Vec<String> = match hosts {
        Value::Array(a) => a.iter().map(|h| to_php_string(h).to_lowercase()).collect(),
        Value::Object(m) => m.values().map(|h| to_php_string(h).to_lowercase()).collect(),
        other => vec![to_php_string(&other).to_lowercase()],
    };
    hosts.contains(&host)
}

/// `get_comment_author_link( $comment )`.
pub fn get_comment_author_link(ctx: &Ctx, comment: &Comment) -> String {
    let url = get_comment_author_url(ctx, comment);
    let author = get_comment_author(ctx, comment);
    let link = if url.is_empty() || url == "http://" {
        author.clone()
    } else {
        let mut rel: Vec<Value> = vec![json!("ugc")];
        if !wp_is_internal_link(ctx, &url) {
            rel.push(json!("external"));
            rel.push(json!("nofollow"));
        }
        let rel = apply_filters(ctx, "comment_author_link_rel", Value::Array(rel), &[comment_to_value(comment)]);
        let rel: Vec<String> = match rel {
            Value::Array(a) => a.iter().map(to_php_string).collect(),
            Value::Object(m) => m.values().map(to_php_string).collect(),
            other => vec![to_php_string(&other)],
        };
        let rel = crate::users::util::esc_attr(ctx, &rel.join(" "));
        let rel = if rel.is_empty() || rel == "0" { String::new() } else { format!(" rel=\"{rel}\"") };
        format!("<a href=\"{url}\" class=\"url\"{rel}>{author}</a>")
    };
    apply_filters_str(ctx, "get_comment_author_link", link, &[json!(author), json!(comment.comment_id.to_string())])
}

/// `wp_trim_words( $text, $num_words, $more )` through the bridge (fallback: the
/// `words` word-count type).
pub fn wp_trim_words(ctx: &Ctx, text: &str, num_words: i64, more: &str) -> String {
    if let Some(f) = bridges(ctx).wp_trim_words {
        return f(ctx, text, num_words, more);
    }
    let original = text.to_string();
    let stripped = crate::posts::formatting::wp_strip_all_tags(text, false);
    let limit = (num_words + 1).max(1) as usize;
    let mut words: Vec<&str> = Vec::new();
    let mut rest = stripped.as_str();
    let is_sep = |c: char| matches!(c, '\n' | '\r' | '\t' | ' ');
    loop {
        rest = rest.trim_start_matches(is_sep);
        if rest.is_empty() {
            break;
        }
        if words.len() + 1 == limit {
            words.push(rest);
            break;
        }
        let end = rest.find(is_sep).unwrap_or(rest.len());
        words.push(&rest[..end]);
        rest = &rest[end..];
    }
    let out = if words.len() as i64 > num_words {
        words.pop();
        format!("{}{more}", words.join(" "))
    } else {
        words.join(" ")
    };
    apply_filters_str(ctx, "wp_trim_words", out, &[json!(num_words), json!(more), json!(original)])
}

/// `get_comment_excerpt( $comment )`.
pub fn get_comment_excerpt(ctx: &Ctx, comment: &Comment) -> RfResult<String> {
    let text = if !crate::posts::password::post_password_required(ctx, comment.comment_post_id)? {
        crate::posts::formatting::strip_tags(&comment.comment_content.replace(['\n', '\r'], " "))
    } else {
        rf_core::l10n::__(ctx, "Password protected", "default")
    };
    let len = rf_core::php::intval(&rf_core::l10n::_x(ctx, "20", "comment_excerpt_length", "default"));
    let len = value_intval(&apply_filters(ctx, "comment_excerpt_length", json!(len), &[]));
    let excerpt = wp_trim_words(ctx, &text, len, "&hellip;");
    Ok(apply_filters_str(
        ctx,
        "get_comment_excerpt",
        excerpt,
        &[json!(comment.comment_id.to_string()), comment_to_value(comment)],
    ))
}

/// `sanitize_html_class( $classname, $fallback )`.
pub fn sanitize_html_class(ctx: &Ctx, classname: &str, fallback: &str) -> String {
    static PCT: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"%[a-fA-F0-9][a-fA-F0-9]").unwrap());
    let s = PCT.replace_all(classname, "");
    let s: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if s.is_empty() && !fallback.is_empty() && fallback != "0" {
        return sanitize_html_class(ctx, fallback, "");
    }
    apply_filters_str(ctx, "sanitize_html_class", s, &[json!(classname), json!(fallback)])
}

/// `get_comment_class( $css_class, $comment, $post )`. `css_class` is a string (split on
/// whitespace) or an array; `post_id = None` means the global `$post`. Advances the
/// comment-loop globals like PHP.
pub fn get_comment_class(ctx: &Ctx, css_class: &Value, comment: &Comment, post_id: Option<u64>) -> Vec<String> {
    let mut classes: Vec<String> = Vec::new();
    classes.push(if comment.comment_type.is_empty() { "comment".into() } else { comment.comment_type.clone() });
    let user = if comment.user_id > 0 { crate::users::get_userdata(ctx, comment.user_id).ok().flatten() } else { None };
    if let Some(u) = user {
        classes.push("byuser".into());
        classes.push(format!("comment-author-{}", sanitize_html_class(ctx, &u.user_nicename, &comment.user_id.to_string())));
        if let Ok(Some(p)) = crate::posts::get_post_or_global(ctx, post_id.unwrap_or(0))
            && comment.user_id == p.post_author {
                classes.push("bypostauthor".into());
            }
    }
    {
        let g = comment_loop_globals(ctx);
        let mut g = g.borrow_mut();
        if g.comment_depth == 0 {
            g.comment_depth = 1;
        }
        if g.comment_alt % 2 != 0 {
            classes.push("odd".into());
            classes.push("alt".into());
        } else {
            classes.push("even".into());
        }
        g.comment_alt += 1;
        if g.comment_depth == 1 {
            if g.comment_thread_alt % 2 != 0 {
                classes.push("thread-odd".into());
                classes.push("thread-alt".into());
            } else {
                classes.push("thread-even".into());
            }
            g.comment_thread_alt += 1;
        }
        classes.push(format!("depth-{}", g.comment_depth));
    }
    if truthy(css_class) {
        match css_class {
            Value::Array(a) => classes.extend(a.iter().map(to_php_string)),
            Value::Object(m) => classes.extend(m.values().map(to_php_string)),
            other => {
                static WS: once_cell::sync::Lazy<regex::Regex> =
                    once_cell::sync::Lazy::new(|| regex::Regex::new(r"\s+").unwrap());
                classes.extend(WS.split(&to_php_string(other)).map(str::to_string));
            }
        }
    }
    let classes: Vec<Value> = classes.iter().map(|c| json!(crate::users::util::esc_attr(ctx, c))).collect();
    let post_arg = post_id.map(|p| json!(p)).unwrap_or(Value::Null);
    let r = apply_filters(
        ctx,
        "comment_class",
        Value::Array(classes),
        &[css_class.clone(), json!(comment.comment_id.to_string()), comment_to_value(comment), post_arg],
    );
    match r {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `comment_class( $css_class, $comment, $post, $display )`: `class="..."` from
/// [`get_comment_class`], echoed (`ctx.echo`) when `display`, returned otherwise.
pub fn comment_class(ctx: &Ctx, css_class: &Value, comment: &Comment, post_id: Option<u64>, display: bool) -> Option<String> {
    let s = format!("class=\"{}\"", get_comment_class(ctx, css_class, comment, post_id).join(" "));
    if display {
        ctx.echo(&s);
        None
    } else {
        Some(s)
    }
}

/// `get_comment_type( $comment )` (`comment` for an empty type).
pub fn get_comment_type(ctx: &Ctx, comment: &Comment) -> String {
    let ty = if comment.comment_type.is_empty() { "comment".to_string() } else { comment.comment_type.clone() };
    let mut cv = comment_to_value(comment);
    cv["comment_type"] = json!(ty);
    apply_filters_str(ctx, "get_comment_type", ty, &[json!(comment.comment_id.to_string()), cv])
}

/// `get_comment_link( $comment, $args )` (`type`, `page`, `per_page`, `max_depth`,
/// `cpage`). The post permalink comes from `posts::get_permalink` (rf-rewrite's provider
/// when installed); comment pagination uses the rewrite / loop bridges.
pub fn get_comment_link(ctx: &Ctx, comment: &Comment, args: &Value) -> RfResult<String> {
    let args = if args.is_object() || args.is_array() { args.clone() } else { json!({"page": args}) };
    let mut a = match rf_core::util::wp_parse_args(
        &args,
        &json!({"type": "all", "page": "", "per_page": "", "max_depth": "", "cpage": null}),
    ) {
        Value::Object(m) => m,
        _ => Default::default(),
    };
    let br = bridges(ctx);
    let mut link = match crate::posts::get_post(ctx, comment.comment_post_id)? {
        Some(p) => crate::posts::get_permalink(ctx, &p)?,
        None => String::new(),
    };
    let cpage: Value = if !a.get("cpage").is_none_or(Value::is_null) {
        a["cpage"].clone()
    } else {
        if a.get("per_page").is_some_and(|v| *v == json!("")) && truthy(&get_option(ctx, "page_comments")) {
            a.insert("per_page".into(), get_option(ctx, "comments_per_page"));
        }
        if !a.get("per_page").is_some_and(truthy) {
            a.insert("per_page".into(), json!(0));
            a.insert("page".into(), json!(0));
        }
        let mut cpage = a.get("page").cloned().unwrap_or(json!(""));
        if cpage == json!("") {
            if br.in_comment_loop.as_ref().is_some_and(|f| f(ctx)) {
                cpage = json!(value_intval(&get_query_var(ctx, "cpage")));
            } else {
                cpage = match get_page_of_comment(ctx, comment.comment_id, &serde_json::Value::Object(a.clone()))? {
                    Some(p) => json!(p),
                    None => json!(false),
                };
            }
        }
        // The first page of comments shows up without a page number when the oldest
        // comments are shown first.
        if rf_core::options::get_option_str(ctx, "default_comments_page") == "oldest" && cpage == json!(1) {
            cpage = json!("");
        }
        cpage
    };
    let using_permalinks = br.using_permalinks.as_ref().is_some_and(|f| f(ctx));
    if truthy(&cpage) && truthy(&get_option(ctx, "page_comments")) {
        if using_permalinks {
            let base = br.comments_pagination_base.as_ref().map(|f| f(ctx)).unwrap_or_else(|| "comment-page".into());
            link = format!("{}{base}-{}", rf_core::util::trailingslashit(&link), to_php_string(&cpage));
        } else {
            link = rf_core::util::add_query_arg(&[("cpage", Some(&to_php_string(&cpage)))], &link);
        }
    }
    if using_permalinks
        && let Some(f) = &br.user_trailingslashit {
            link = f(ctx, &link, "comment");
        }
    let link = format!("{link}#comment-{}", comment.comment_id);
    Ok(apply_filters_str(
        ctx,
        "get_comment_link",
        link,
        &[comment_to_value(comment), serde_json::Value::Object(a), cpage],
    ))
}

/// `get_comment_pages_count( $comments, $per_page, $threaded )` with PHP's `$wp_query`
/// fallbacks (`max_num_comment_pages` when called without arguments, `$wp_query->comments`
/// when `comments` is `None`/empty, the `comments_per_page` query var).
pub fn get_comment_pages_count_full(ctx: &Ctx, comments: Option<&[Comment]>, per_page: Option<i64>, threaded: Option<bool>) -> i64 {
    let br = bridges(ctx);
    if comments.is_none() && per_page.is_none() && threaded.is_none()
        && let Some(n) = br.max_num_comment_pages.as_ref().map(|f| f(ctx)).filter(|n| *n != 0) {
            return n;
        }
    let fallback;
    let comments: &[Comment] = match comments {
        Some(c) if !c.is_empty() => c,
        _ => {
            fallback = br.query_comments.as_ref().map(|f| f(ctx)).unwrap_or_default();
            &fallback
        }
    };
    if comments.is_empty() {
        return 0;
    }
    if !truthy(&get_option(ctx, "page_comments")) {
        return 1;
    }
    let per_page = match per_page {
        Some(p) => p,
        None => value_intval(&get_query_var(ctx, "comments_per_page")),
    };
    super::get_comment_pages_count(ctx, comments, Some(per_page), threaded)
}
