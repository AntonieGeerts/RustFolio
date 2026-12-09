//! The feed templates (wp-includes/feed-rss2.php, feed-rss2-comments.php, feed-atom.php,
//! feed-atom-comments.php, feed-rdf.php, feed-rss.php) and their loaders from
//! functions.php: `do_feed()`, `do_feed_rdf()`, `do_feed_rss()`, `do_feed_rss2()`,
//! `do_feed_atom()`.
//!
//! Each template echoes into `ctx` byte-for-byte like the PHP file (the literal chunks
//! between the PHP tags are copied verbatim, with PHP's "newline after `?>` is eaten"
//! rule applied) and sets the `Content-Type` header with `header( ..., true )`
//! semantics. They run inside `load_template()` (rf-query), which fires
//! `wp_before_load_template` / `wp_after_load_template`.

use crate::feed::*;
use rf_core::hooks::{apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, RfResult, Value, json};
use rf_formatting::entities::ent2ncr;
use rf_formatting::escape::esc_url;
use rf_l10n::__;
use rf_query::conditionals as cond;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// The absolute path of a core template (`ABSPATH . WPINC . '/feed-rss2.php'`), passed to
/// `load_template()`'s hooks.
pub fn core_template_path(ctx: &Ctx, file: &str) -> String {
    let root = ctx.app.cfg.web_root.to_string_lossy().into_owned();
    format!("{}/wp-includes/{file}", root.trim_end_matches('/'))
}

fn content_type_header(ctx: &Ctx, type_: &str) {
    let charset = rf_core::options::get_option_str(ctx, "blog_charset");
    ctx.header(
        "Content-Type",
        &format!("{}; charset={charset}", feed_content_type(ctx, type_)),
    );
}

fn xml_decl(ctx: &Ctx, space: bool) {
    let charset = rf_core::options::get_option_str(ctx, "blog_charset");
    e(
        ctx,
        &format!(
            "<?xml version=\"1.0\" encoding=\"{charset}\"{}?>",
            if space { " " } else { "" }
        ),
    );
}

fn no_null() -> Value {
    Value::Null
}

/// `get_comments_number() || comments_open()` for the current post.
fn has_comments_or_open(ctx: &Ctx) -> bool {
    truthy(&get_comments_number(ctx, None)) || comments_open(ctx)
}

fn comments_number_str(ctx: &Ctx) -> String {
    to_php_string(&get_comments_number(ctx, None))
}

/// `mysql2date( $format, $date, false )` (`''` for `false`).
fn mysql2date(ctx: &Ctx, format: &str, date: &str) -> String {
    rf_l10n::date::mysql2date(ctx, format, date, false).unwrap_or_default()
}

/// `get_post_time( $format, true )` of the current post (`''` for `false`).
fn post_time_gmt(ctx: &Ctx, format: &str) -> String {
    rf_query::general_template::get_post_time(ctx, format, true, None, false).unwrap_or_default()
}

fn rss_update_period(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "rss_update_period", "hourly".to_string(), &[])
}

fn rss_update_frequency(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "rss_update_frequency", "1".to_string(), &[])
}

fn rss_use_excerpt(ctx: &Ctx) -> bool {
    truthy(&rf_core::options::get_option(ctx, "rss_use_excerpt"))
}

/// `the_author()` (the echo only).
fn the_author(ctx: &Ctx) {
    let a = rf_query::author_template::get_the_author(ctx);
    e(ctx, &a);
}

/// wp-includes/feed-rss2.php.
pub fn feed_rss2(ctx: &Ctx) {
    content_type_header(ctx, "rss2");
    xml_decl(ctx, false);
    do_action(ctx, "rss_tag_pre", &[json!("rss2")]);
    e(
        ctx,
        "<rss version=\"2.0\"\n\txmlns:content=\"http://purl.org/rss/1.0/modules/content/\"\n\txmlns:wfw=\"http://wellformedweb.org/CommentAPI/\"\n\txmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\txmlns:atom=\"http://www.w3.org/2005/Atom\"\n\txmlns:sy=\"http://purl.org/rss/1.0/modules/syndication/\"\n\txmlns:slash=\"http://purl.org/rss/1.0/modules/slash/\"\n\t",
    );
    do_action(ctx, "rss2_ns", &[]);
    e(ctx, ">\n\n<channel>\n\t<title>");
    wp_title_rss(ctx);
    e(ctx, "</title>\n\t<atom:link href=\"");
    self_link(ctx);
    e(
        ctx,
        "\" rel=\"self\" type=\"application/rss+xml\" />\n\t<link>",
    );
    bloginfo_rss(ctx, "url");
    e(ctx, "</link>\n\t<description>");
    bloginfo_rss(ctx, "description");
    e(ctx, "</description>\n\t<lastBuildDate>");
    e(ctx, &get_feed_build_date(ctx, "r").unwrap_or_default());
    e(ctx, "</lastBuildDate>\n\t<language>");
    bloginfo_rss(ctx, "language");
    e(ctx, "</language>\n\t<sy:updatePeriod>\n\t");
    e(ctx, &rss_update_period(ctx));
    e(ctx, "\t</sy:updatePeriod>\n\t<sy:updateFrequency>\n\t");
    e(ctx, &rss_update_frequency(ctx));
    e(ctx, "\t</sy:updateFrequency>\n\t");
    do_action(ctx, "rss2_head", &[]);
    while cond::have_posts(ctx) {
        cond::the_post(ctx);
        e(ctx, "\t<item>\n\t\t<title>");
        the_title_rss(ctx);
        e(ctx, "</title>\n\t\t<link>");
        the_permalink_rss(ctx);
        e(ctx, "</link>\n\t\t");
        if has_comments_or_open(ctx) {
            e(ctx, "\t\t\t<comments>");
            comments_link_feed(ctx);
            e(ctx, "</comments>\n\t\t");
        }
        e(ctx, "\n\t\t<dc:creator><![CDATA[");
        the_author(ctx);
        e(ctx, "]]></dc:creator>\n\t\t<pubDate>");
        let t = post_time_gmt(ctx, "Y-m-d H:i:s");
        e(ctx, &mysql2date(ctx, "D, d M Y H:i:s +0000", &t));
        e(ctx, "</pubDate>\n\t\t");
        the_category_rss(ctx, "rss2");
        e(ctx, "\t\t<guid isPermaLink=\"false\">");
        rf_query::post_template::the_guid(ctx, None);
        e(ctx, "</guid>\n\n\t\t");
        if rss_use_excerpt(ctx) {
            e(ctx, "\t\t\t<description><![CDATA[");
            the_excerpt_rss(ctx);
            e(ctx, "]]></description>\n\t\t");
        } else {
            e(ctx, "\t\t\t<description><![CDATA[");
            the_excerpt_rss(ctx);
            e(ctx, "]]></description>\n\t\t\t");
            let content = get_the_content_feed(ctx, "rss2");
            e(ctx, "\t\t\t");
            if !content.is_empty() {
                e(ctx, "\t\t\t\t<content:encoded><![CDATA[");
                e(ctx, &content);
                e(ctx, "]]></content:encoded>\n\t\t\t");
            } else {
                e(ctx, "\t\t\t\t<content:encoded><![CDATA[");
                the_excerpt_rss(ctx);
                e(ctx, "]]></content:encoded>\n\t\t\t");
            }
            e(ctx, "\t\t");
        }
        e(ctx, "\n\t\t");
        if has_comments_or_open(ctx) {
            e(ctx, "\t\t\t<wfw:commentRss>");
            let l = rf_query::links::get_post_comments_feed_link(ctx, 0, "rss2");
            e(ctx, &esc_url(ctx, &l));
            e(ctx, "</wfw:commentRss>\n\t\t\t<slash:comments>");
            e(ctx, &comments_number_str(ctx));
            e(ctx, "</slash:comments>\n\t\t");
        }
        e(ctx, "\n\t\t");
        rss_enclosure(ctx);
        e(ctx, "\n\t\t");
        do_action(ctx, "rss2_item", &[]);
        e(ctx, "\t</item>\n\t");
    }
    e(ctx, "</channel>\n</rss>\n");
}

/// The comments-feed `<title>` text (`Comments on: %s` / `Comments on %s` for singular
/// feeds, the search variant, or `Comments for %s`).
fn comments_feed_title(ctx: &Ctx, singular_format: &str) -> String {
    if cond::is_singular(ctx, &no_null()) {
        let f = ent2ncr(ctx, &__(ctx, singular_format, "default"));
        rf_core::util::sprintf(&f, &[&get_the_title_rss(ctx, None)])
    } else if cond::is_search(ctx) {
        let f = ent2ncr(
            ctx,
            &__(ctx, "Comments for %1$s searching on %2$s", "default"),
        );
        rf_core::util::sprintf(
            &f,
            &[
                &get_bloginfo_rss(ctx, "name"),
                &rf_query::general_template::get_search_query(ctx, true),
            ],
        )
    } else {
        let f = ent2ncr(ctx, &__(ctx, "Comments for %s", "default"));
        rf_core::util::sprintf(&f, &[&get_wp_title_rss(ctx)])
    }
}

/// Inside the comments loop: `the_comment()`, then `$GLOBALS['post'] = get_post(
/// $comment->comment_post_ID )`. Returns the comment and its post.
fn next_feed_comment(ctx: &Ctx) -> (rf_models::Comment, Option<rf_models::Post>) {
    cond::the_comment(ctx);
    let comment = rf_query::global_comment(ctx).unwrap_or_default();
    let post = rf_models::posts::get_post(ctx, comment.comment_post_id)
        .ok()
        .flatten();
    rf_query::set_global_post(ctx, post.clone());
    (comment, post)
}

/// The per-comment `<title>` text.
fn comment_item_title(ctx: &Ctx, comment_post: Option<&rf_models::Post>) -> String {
    if !cond::is_singular(ctx, &no_null()) {
        let title = match comment_post {
            Some(p) => rf_query::post_template::get_the_title(ctx, Some(p)),
            None => rf_query::post_template::get_the_title(ctx, None),
        };
        let title = apply_filters_str(ctx, "the_title_rss", title, &[]);
        let f = ent2ncr(ctx, &__(ctx, "Comment on %1$s by %2$s", "default"));
        rf_core::util::sprintf(&f, &[&title, &get_comment_author_rss(ctx)])
    } else {
        let f = ent2ncr(ctx, &__(ctx, "By: %s", "default"));
        rf_core::util::sprintf(&f, &[&get_comment_author_rss(ctx)])
    }
}

fn password_required(ctx: &Ctx, post: Option<&rf_models::Post>) -> bool {
    match post {
        Some(p) => rf_query::post_template::post_password_required(ctx, Some(p)),
        // post_password_required( null ) → the global post (which is null here).
        None => rf_query::post_template::post_password_required(ctx, None),
    }
}

fn password_form(ctx: &Ctx, post: Option<&rf_models::Post>) -> String {
    rf_query::post_template::get_the_password_form(ctx, post)
}

/// wp-includes/feed-rss2-comments.php.
pub fn feed_rss2_comments(ctx: &Ctx) {
    content_type_header(ctx, "rss2");
    xml_decl(ctx, false);
    do_action(ctx, "rss_tag_pre", &[json!("rss2-comments")]);
    e(
        ctx,
        "<rss version=\"2.0\"\n\txmlns:content=\"http://purl.org/rss/1.0/modules/content/\"\n\txmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\txmlns:atom=\"http://www.w3.org/2005/Atom\"\n\txmlns:sy=\"http://purl.org/rss/1.0/modules/syndication/\"\n\t",
    );
    do_action(ctx, "rss2_ns", &[]);
    e(ctx, "\n\t");
    do_action(ctx, "rss2_comments_ns", &[]);
    e(ctx, ">\n<channel>\n\t<title>\n\t");
    e(ctx, &comments_feed_title(ctx, "Comments on: %s"));
    e(ctx, "\t</title>\n\t<atom:link href=\"");
    self_link(ctx);
    e(
        ctx,
        "\" rel=\"self\" type=\"application/rss+xml\" />\n\t<link>",
    );
    if cond::is_single(ctx, &no_null()) {
        the_permalink_rss(ctx);
    } else {
        bloginfo_rss(ctx, "url");
    }
    e(ctx, "</link>\n\t<description>");
    bloginfo_rss(ctx, "description");
    e(ctx, "</description>\n\t<lastBuildDate>");
    e(ctx, &get_feed_build_date(ctx, "r").unwrap_or_default());
    e(ctx, "</lastBuildDate>\n\t<sy:updatePeriod>\n\t");
    e(ctx, &rss_update_period(ctx));
    e(ctx, "\t</sy:updatePeriod>\n\t<sy:updateFrequency>\n\t");
    e(ctx, &rss_update_frequency(ctx));
    e(ctx, "\t</sy:updateFrequency>\n\t");
    do_action(ctx, "commentsrss2_head", &[]);
    while cond::have_comments(ctx) {
        let (comment, comment_post) = next_feed_comment(ctx);
        e(ctx, "\t<item>\n\t\t<title>\n\t\t");
        e(ctx, &comment_item_title(ctx, comment_post.as_ref()));
        e(ctx, "\t\t</title>\n\t\t<link>");
        comment_link(ctx, None);
        e(ctx, "</link>\n\n\t\t<dc:creator><![CDATA[");
        e(ctx, &get_comment_author_rss(ctx));
        e(ctx, "]]></dc:creator>\n\t\t<pubDate>");
        let t = get_comment_time(ctx, "Y-m-d H:i:s", true, false, None);
        e(ctx, &mysql2date(ctx, "D, d M Y H:i:s +0000", &t));
        e(ctx, "</pubDate>\n\t\t<guid isPermaLink=\"false\">");
        comment_guid(ctx, None);
        e(ctx, "</guid>\n\n\t\t");
        if password_required(ctx, comment_post.as_ref()) {
            e(ctx, "\t\t\t<description>");
            e(
                ctx,
                &ent2ncr(
                    ctx,
                    &__(
                        ctx,
                        "Protected Comments: Please enter your password to view comments.",
                        "default",
                    ),
                ),
            );
            e(ctx, "</description>\n\t\t\t<content:encoded><![CDATA[");
            e(ctx, &password_form(ctx, None));
            e(ctx, "]]></content:encoded>\n\t\t");
        } else {
            e(ctx, "\t\t\t<description><![CDATA[");
            comment_text_rss(ctx);
            e(ctx, "]]></description>\n\t\t\t<content:encoded><![CDATA[");
            comment_text(ctx, None);
            e(ctx, "]]></content:encoded>\n\t\t");
        }
        e(ctx, "\n\t\t");
        let post_id = comment_post
            .as_ref()
            .map(|p| json!(p.id))
            .unwrap_or(Value::Null);
        do_action(
            ctx,
            "commentrss2_item",
            &[json!(comment.comment_id.to_string()), post_id],
        );
        e(ctx, "\t</item>\n\t");
    }
    e(ctx, "</channel>\n</rss>\n");
}

/// wp-includes/feed-atom.php.
pub fn feed_atom(ctx: &Ctx) {
    content_type_header(ctx, "atom");
    xml_decl(ctx, false);
    do_action(ctx, "rss_tag_pre", &[json!("atom")]);
    e(
        ctx,
        "<feed\n\txmlns=\"http://www.w3.org/2005/Atom\"\n\txmlns:thr=\"http://purl.org/syndication/thread/1.0\"\n\txml:lang=\"",
    );
    bloginfo_rss(ctx, "language");
    e(ctx, "\"\n\t");
    do_action(ctx, "atom_ns", &[]);
    e(ctx, ">\n\t<title type=\"text\">");
    wp_title_rss(ctx);
    e(ctx, "</title>\n\t<subtitle type=\"text\">");
    bloginfo_rss(ctx, "description");
    e(ctx, "</subtitle>\n\n\t<updated>");
    e(
        ctx,
        &get_feed_build_date(ctx, "Y-m-d\\TH:i:s\\Z").unwrap_or_default(),
    );
    e(ctx, "</updated>\n\n\t<link rel=\"alternate\" type=\"");
    bloginfo_rss(ctx, "html_type");
    e(ctx, "\" href=\"");
    bloginfo_rss(ctx, "url");
    e(ctx, "\" />\n\t<id>");
    rf_core::bloginfo::bloginfo(ctx, "atom_url");
    e(
        ctx,
        "</id>\n\t<link rel=\"self\" type=\"application/atom+xml\" href=\"",
    );
    self_link(ctx);
    e(ctx, "\" />\n\n\t");
    do_action(ctx, "atom_head", &[]);
    while cond::have_posts(ctx) {
        cond::the_post(ctx);
        e(ctx, "\t<entry>\n\t\t<author>\n\t\t\t<name>");
        the_author(ctx);
        e(ctx, "</name>\n\t\t\t");
        let author_url = rf_query::author_template::get_the_author_meta(ctx, "url", 0);
        if !author_url.is_empty() && author_url != "0" {
            e(ctx, "\t\t\t\t<uri>");
            rf_query::author_template::the_author_meta(ctx, "url", 0);
            e(ctx, "</uri>\n\t\t\t\t");
        }
        do_action(ctx, "atom_author", &[]);
        e(ctx, "\t\t</author>\n\n\t\t<title type=\"");
        html_type_rss(ctx);
        e(ctx, "\"><![CDATA[");
        the_title_rss(ctx);
        e(ctx, "]]></title>\n\t\t<link rel=\"alternate\" type=\"");
        bloginfo_rss(ctx, "html_type");
        e(ctx, "\" href=\"");
        the_permalink_rss(ctx);
        e(ctx, "\" />\n\n\t\t<id>");
        rf_query::post_template::the_guid(ctx, None);
        e(ctx, "</id>\n\t\t<updated>");
        e(
            ctx,
            &rf_query::general_template::get_post_modified_time(
                ctx,
                "Y-m-d\\TH:i:s\\Z",
                true,
                None,
                false,
            )
            .unwrap_or_default(),
        );
        e(ctx, "</updated>\n\t\t<published>");
        e(ctx, &post_time_gmt(ctx, "Y-m-d\\TH:i:s\\Z"));
        e(ctx, "</published>\n\t\t");
        the_category_rss(ctx, "atom");
        e(ctx, "\n\t\t<summary type=\"");
        html_type_rss(ctx);
        e(ctx, "\"><![CDATA[");
        the_excerpt_rss(ctx);
        e(ctx, "]]></summary>\n\n\t\t");
        if !rss_use_excerpt(ctx) {
            e(ctx, "\t\t\t<content type=\"");
            html_type_rss(ctx);
            e(ctx, "\" xml:base=\"");
            the_permalink_rss(ctx);
            e(ctx, "\"><![CDATA[");
            the_content_feed(ctx, "atom");
            e(ctx, "]]></content>\n\t\t");
        }
        e(ctx, "\n\t\t");
        atom_enclosure(ctx);
        do_action(ctx, "atom_entry", &[]);
        if has_comments_or_open(ctx) {
            e(ctx, "\t\t\t<link rel=\"replies\" type=\"");
            bloginfo_rss(ctx, "html_type");
            e(ctx, "\" href=\"");
            the_permalink_rss(ctx);
            e(ctx, "#comments\" thr:count=\"");
            e(ctx, &comments_number_str(ctx));
            e(
                ctx,
                "\" />\n\t\t\t<link rel=\"replies\" type=\"application/atom+xml\" href=\"",
            );
            let l = rf_query::links::get_post_comments_feed_link(ctx, 0, "atom");
            e(ctx, &esc_url(ctx, &l));
            e(ctx, "\" thr:count=\"");
            e(ctx, &comments_number_str(ctx));
            e(ctx, "\" />\n\t\t\t<thr:total>");
            e(ctx, &comments_number_str(ctx));
            e(ctx, "</thr:total>\n\t\t");
        }
        e(ctx, "\t</entry>\n\t");
    }
    e(ctx, "</feed>\n");
}

/// wp-includes/feed-atom-comments.php.
pub fn feed_atom_comments(ctx: &Ctx) {
    content_type_header(ctx, "atom");
    xml_decl(ctx, true);
    do_action(ctx, "rss_tag_pre", &[json!("atom-comments")]);
    e(
        ctx,
        "<feed\n\txmlns=\"http://www.w3.org/2005/Atom\"\n\txml:lang=\"",
    );
    bloginfo_rss(ctx, "language");
    e(
        ctx,
        "\"\n\txmlns:thr=\"http://purl.org/syndication/thread/1.0\"\n\t",
    );
    do_action(ctx, "atom_ns", &[]);
    do_action(ctx, "atom_comments_ns", &[]);
    e(ctx, ">\n\t<title type=\"text\">\n\t");
    e(ctx, &comments_feed_title(ctx, "Comments on %s"));
    e(ctx, "\t</title>\n\t<subtitle type=\"text\">");
    bloginfo_rss(ctx, "description");
    e(ctx, "</subtitle>\n\n\t<updated>");
    e(
        ctx,
        &get_feed_build_date(ctx, "Y-m-d\\TH:i:s\\Z").unwrap_or_default(),
    );
    e(ctx, "</updated>\n\n");
    if cond::is_singular(ctx, &no_null()) {
        e(ctx, "\t<link rel=\"alternate\" type=\"");
        bloginfo_rss(ctx, "html_type");
        e(ctx, "\" href=\"");
        comments_link_feed(ctx);
        e(
            ctx,
            "\" />\n\t<link rel=\"self\" type=\"application/atom+xml\" href=\"",
        );
        let l = esc_url(
            ctx,
            &rf_query::links::get_post_comments_feed_link(ctx, 0, "atom"),
        );
        e(ctx, &l);
        e(ctx, "\" />\n\t<id>");
        e(ctx, &l);
        e(ctx, "</id>\n");
    } else if cond::is_search(ctx) {
        e(ctx, "\t<link rel=\"alternate\" type=\"");
        bloginfo_rss(ctx, "html_type");
        e(ctx, "\" href=\"");
        e(
            ctx,
            &format!(
                "{}?s={}",
                rf_core::links::home_url(ctx, ""),
                rf_query::general_template::get_search_query(ctx, true)
            ),
        );
        e(
            ctx,
            "\" />\n\t<link rel=\"self\" type=\"application/atom+xml\" href=\"",
        );
        let l = rf_query::links::get_search_comments_feed_link(ctx, "", "atom");
        e(ctx, &l);
        e(ctx, "\" />\n\t<id>");
        e(ctx, &l);
        e(ctx, "</id>\n");
    } else {
        e(ctx, "\t<link rel=\"alternate\" type=\"");
        bloginfo_rss(ctx, "html_type");
        e(ctx, "\" href=\"");
        bloginfo_rss(ctx, "url");
        e(
            ctx,
            "\" />\n\t<link rel=\"self\" type=\"application/atom+xml\" href=\"",
        );
        bloginfo_rss(ctx, "comments_atom_url");
        e(ctx, "\" />\n\t<id>");
        bloginfo_rss(ctx, "comments_atom_url");
        e(ctx, "</id>\n");
    }
    do_action(ctx, "comments_atom_head", &[]);
    while cond::have_comments(ctx) {
        let (comment, comment_post) = next_feed_comment(ctx);
        e(ctx, "\t<entry>\n\t\t<title>\n\t\t");
        e(ctx, &comment_item_title(ctx, comment_post.as_ref()));
        e(ctx, "\t\t</title>\n\t\t<link rel=\"alternate\" href=\"");
        comment_link(ctx, None);
        e(ctx, "\" type=\"");
        bloginfo_rss(ctx, "html_type");
        e(ctx, "\" />\n\n\t\t<author>\n\t\t\t<name>");
        comment_author_rss(ctx);
        e(ctx, "</name>\n\t\t\t");
        let author_url = rf_models::comments::template::get_comment_author_url(ctx, &comment);
        if !author_url.is_empty() && author_url != "0" {
            e(ctx, &format!("<uri>{author_url}</uri>"));
        }
        e(ctx, "\n\t\t</author>\n\n\t\t<id>");
        comment_guid(ctx, None);
        e(ctx, "</id>\n\t\t<updated>");
        let t = get_comment_time(ctx, "Y-m-d H:i:s", true, false, None);
        e(ctx, &mysql2date(ctx, "Y-m-d\\TH:i:s\\Z", &t));
        e(ctx, "</updated>\n\t\t<published>");
        let t = get_comment_time(ctx, "Y-m-d H:i:s", true, false, None);
        e(ctx, &mysql2date(ctx, "Y-m-d\\TH:i:s\\Z", &t));
        e(ctx, "</published>\n\n\t\t");
        if password_required(ctx, comment_post.as_ref()) {
            e(ctx, "\t\t\t<content type=\"html\" xml:base=\"");
            comment_link(ctx, None);
            e(ctx, "\"><![CDATA[");
            e(ctx, &password_form(ctx, None));
            e(ctx, "]]></content>\n\t\t");
        } else {
            e(ctx, "\t\t\t<content type=\"html\" xml:base=\"");
            comment_link(ctx, None);
            e(ctx, "\"><![CDATA[");
            comment_text(ctx, None);
            e(ctx, "]]></content>\n\t\t");
        }
        e(ctx, "\n\t\t");
        if comment.comment_parent == 0 {
            e(ctx, "\t\t\t<thr:in-reply-to ref=\"");
            rf_query::post_template::the_guid(ctx, None);
            e(ctx, "\" href=\"");
            the_permalink_rss(ctx);
            e(ctx, "\" type=\"");
            bloginfo_rss(ctx, "html_type");
            e(ctx, "\" />\n\t\t\t");
        } else {
            let parent = rf_models::comments::get_comment(ctx, comment.comment_parent)
                .ok()
                .flatten();
            e(ctx, "\t\t\t<thr:in-reply-to ref=\"");
            match &parent {
                Some(p) => comment_guid(ctx, Some(p)),
                // comment_guid( null ) → the global comment.
                None => comment_guid(ctx, None),
            }
            e(ctx, "\" href=\"");
            e(ctx, &get_comment_link(ctx, parent.as_ref()));
            e(ctx, "\" type=\"");
            bloginfo_rss(ctx, "html_type");
            e(ctx, "\" />\n\t\t\t");
        }
        let post_id = comment_post
            .as_ref()
            .map(|p| json!(p.id))
            .unwrap_or(Value::Null);
        do_action(
            ctx,
            "comment_atom_entry",
            &[json!(comment.comment_id.to_string()), post_id],
        );
        e(ctx, "\t</entry>\n\t");
    }
    e(ctx, "</feed>\n");
}

/// wp-includes/feed-rdf.php.
pub fn feed_rdf(ctx: &Ctx) {
    content_type_header(ctx, "rdf");
    xml_decl(ctx, false);
    do_action(ctx, "rss_tag_pre", &[json!("rdf")]);
    e(
        ctx,
        "<rdf:RDF\n\txmlns=\"http://purl.org/rss/1.0/\"\n\txmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n\txmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\txmlns:sy=\"http://purl.org/rss/1.0/modules/syndication/\"\n\txmlns:admin=\"http://webns.net/mvcb/\"\n\txmlns:content=\"http://purl.org/rss/1.0/modules/content/\"\n\t",
    );
    do_action(ctx, "rdf_ns", &[]);
    e(ctx, ">\n<channel rdf:about=\"");
    bloginfo_rss(ctx, "url");
    e(ctx, "\">\n\t<title>");
    wp_title_rss(ctx);
    e(ctx, "</title>\n\t<link>");
    bloginfo_rss(ctx, "url");
    e(ctx, "</link>\n\t<description>");
    bloginfo_rss(ctx, "description");
    e(ctx, "</description>\n\t<dc:date>");
    e(
        ctx,
        &get_feed_build_date(ctx, "Y-m-d\\TH:i:s\\Z").unwrap_or_default(),
    );
    e(ctx, "\t</dc:date>\n\t<sy:updatePeriod>\n\t");
    e(ctx, &rss_update_period(ctx));
    e(ctx, "\t</sy:updatePeriod>\n\t<sy:updateFrequency>\n\t");
    e(ctx, &rss_update_frequency(ctx));
    e(
        ctx,
        "\t</sy:updateFrequency>\n\t<sy:updateBase>2000-01-01T12:00+00:00</sy:updateBase>\n\t",
    );
    do_action(ctx, "rdf_header", &[]);
    e(ctx, "\t<items>\n\t\t<rdf:Seq>\n\t\t");
    while cond::have_posts(ctx) {
        cond::the_post(ctx);
        e(ctx, "\t\t\t<rdf:li rdf:resource=\"");
        the_permalink_rss(ctx);
        e(ctx, "\"/>\n\t\t");
    }
    e(ctx, "\t\t</rdf:Seq>\n\t</items>\n</channel>\n");
    cond::rewind_posts(ctx);
    while cond::have_posts(ctx) {
        cond::the_post(ctx);
        e(ctx, "<item rdf:about=\"");
        the_permalink_rss(ctx);
        e(ctx, "\">\n\t<title>");
        the_title_rss(ctx);
        e(ctx, "</title>\n\t<link>");
        the_permalink_rss(ctx);
        e(ctx, "</link>\n\n\t<dc:creator><![CDATA[");
        the_author(ctx);
        e(ctx, "]]></dc:creator>\n\t<dc:date>");
        let gmt = rf_query::global_post(ctx)
            .map(|p| p.post_date_gmt)
            .unwrap_or_default();
        e(ctx, &mysql2date(ctx, "Y-m-d\\TH:i:s\\Z", &gmt));
        e(ctx, "</dc:date>\n\t");
        the_category_rss(ctx, "rdf");
        e(ctx, "\n\t");
        if rss_use_excerpt(ctx) {
            e(ctx, "\t\t<description><![CDATA[");
            the_excerpt_rss(ctx);
            e(ctx, "]]></description>\n\t");
        } else {
            e(ctx, "\t\t<description><![CDATA[");
            the_excerpt_rss(ctx);
            e(ctx, "]]></description>\n\t\t<content:encoded><![CDATA[");
            the_content_feed(ctx, "rdf");
            e(ctx, "]]></content:encoded>\n\t");
        }
        e(ctx, "\n\t");
        do_action(ctx, "rdf_item", &[]);
        e(ctx, "</item>\n");
    }
    e(ctx, "</rdf:RDF>\n");
}

/// wp-includes/feed-rss.php (RSS 0.92).
pub fn feed_rss(ctx: &Ctx) {
    content_type_header(ctx, "rss");
    xml_decl(ctx, false);
    e(ctx, "<rss version=\"0.92\">\n<channel>\n\t<title>");
    wp_title_rss(ctx);
    e(ctx, "</title>\n\t<link>");
    bloginfo_rss(ctx, "url");
    e(ctx, "</link>\n\t<description>");
    bloginfo_rss(ctx, "description");
    e(ctx, "</description>\n\t<lastBuildDate>");
    e(
        ctx,
        &get_feed_build_date(ctx, "D, d M Y H:i:s +0000").unwrap_or_default(),
    );
    e(
        ctx,
        "</lastBuildDate>\n\t<docs>http://backend.userland.com/rss092</docs>\n\t<language>",
    );
    bloginfo_rss(ctx, "language");
    e(ctx, "</language>\n\t");
    do_action(ctx, "rss_head", &[]);
    e(ctx, "\n");
    while cond::have_posts(ctx) {
        cond::the_post(ctx);
        e(ctx, "\t<item>\n\t\t<title>");
        the_title_rss(ctx);
        e(ctx, "</title>\n\t\t<description><![CDATA[");
        the_excerpt_rss(ctx);
        e(ctx, "]]></description>\n\t\t<link>");
        the_permalink_rss(ctx);
        e(ctx, "</link>\n\t\t");
        do_action(ctx, "rss_item", &[]);
        e(ctx, "\t</item>\n");
    }
    e(ctx, "</channel>\n</rss>\n");
}

/// The core feed template renderer for a file name (`feed-rss2.php` ...).
pub fn render_core_template(ctx: &Ctx, file: &str) -> bool {
    let f: fn(&Ctx) = match file {
        "feed-rss2.php" => feed_rss2,
        "feed-rss2-comments.php" => feed_rss2_comments,
        "feed-atom.php" => feed_atom,
        "feed-atom-comments.php" => feed_atom_comments,
        "feed-rdf.php" => feed_rdf,
        "feed-rss.php" => feed_rss,
        _ => return false,
    };
    f(ctx);
    true
}

/// `load_template( ABSPATH . WPINC . '/' . $file )` for a core feed template.
pub fn load_feed_template(ctx: &Ctx, file: &str) {
    let path = core_template_path(ctx, file);
    rf_query::template::load_template(ctx, &path, true, &json!([]), |ctx| {
        render_core_template(ctx, file);
    });
}

/// `do_feed_rdf()`.
pub fn do_feed_rdf(ctx: &Ctx) {
    load_feed_template(ctx, "feed-rdf.php");
}

/// `do_feed_rss()`.
pub fn do_feed_rss(ctx: &Ctx) {
    load_feed_template(ctx, "feed-rss.php");
}

/// `do_feed_rss2( $for_comments )`.
pub fn do_feed_rss2(ctx: &Ctx, for_comments: bool) {
    load_feed_template(
        ctx,
        if for_comments {
            "feed-rss2-comments.php"
        } else {
            "feed-rss2.php"
        },
    );
}

/// `do_feed_atom( $for_comments )`.
pub fn do_feed_atom(ctx: &Ctx, for_comments: bool) {
    load_feed_template(
        ctx,
        if for_comments {
            "feed-atom-comments.php"
        } else {
            "feed-atom.php"
        },
    );
}

/// The feed name `do_feed()` dispatches on: `get_query_var( 'feed' )` without leading
/// underscores, `feed` / `''` → `get_default_feed()`.
pub fn requested_feed(ctx: &Ctx) -> String {
    let feed = cond::get_query_var_str(ctx, "feed");
    let feed = feed.trim_start_matches('_').to_string();
    if feed.is_empty() || feed == "feed" {
        get_default_feed(ctx)
    } else {
        feed
    }
}

/// `do_feed()`: fires `do_feed_{$feed}` with `( $wp_query->is_comment_feed, $feed )`, or
/// `wp_die()`s with a 404 when no callback handles that feed.
pub fn do_feed(ctx: &Ctx) -> RfResult<()> {
    let feed = requested_feed(ctx);
    let hook = format!("do_feed_{feed}");
    if !has_filter(ctx, &hook) {
        return Err(rf_auth::die::wp_die(
            ctx,
            __(
                ctx,
                "<strong>Error:</strong> This is not a valid feed template.",
                "default",
            ),
            "",
            rf_auth::die::DieArgs::status(404),
        ));
    }
    let is_comment_feed = rf_query::main_query(ctx).is_comment_feed();
    do_action(ctx, &hook, &[json!(is_comment_feed), json!(feed)]);
    ctx.check_exit()
}

/// The front controller's feed branch (`is_feed() → do_feed(); return;` in
/// template-loader.php) as a response: the echoed feed with the headers set so far
/// (`Content-Type` from the template wins over `text/html`). `wp_die()` / `exit` inside
/// a callback end the request like in PHP.
pub fn feed_response(ctx: &Ctx) -> RfResult<rf_core::Response> {
    do_feed(ctx)?;
    let mut r = rf_core::Response::new(200);
    r.body = ctx.take_output().into_bytes();
    Ok(r)
}
