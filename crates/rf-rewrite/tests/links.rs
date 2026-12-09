//! Link functions compared with real WordPress under plain and pretty permalinks, logged
//! out and logged in: permalinks, archive / feed / term / author / search links, edit
//! links, shortlinks, privacy policy links, avatars and `url_to_postid()`.

mod common;

use common::*;
use rf_core::{Ctx, Value, json};
use rf_rewrite::avatar::{AvatarSubject, get_avatar, get_avatar_data, get_avatar_url};
use rf_rewrite::links::{self, PostArg, TermArg};

/// (key, PHP expression)
const CASES: &[(&str, &str)] = &[
    ("perm_1", "get_permalink( 1 )"),
    ("perm_2", "get_permalink( 2 )"),
    ("perm_3", "get_permalink( 3 )"),
    ("perm_10", "get_permalink( 10 )"),
    ("perm_10_leave", "get_permalink( 10, true )"),
    ("perm_11", "get_permalink( 11 )"),
    ("perm_12", "get_permalink( 12 )"),
    ("perm_13", "get_permalink( 13 )"),
    ("perm_13_leave", "get_permalink( 13, true )"),
    ("perm_14", "get_permalink( 14 )"),
    ("perm_14_leave", "get_permalink( 14, true )"),
    ("perm_15", "get_permalink( 15 )"),
    ("perm_16", "get_permalink( 16 )"),
    ("perm_17", "get_permalink( 17 )"),
    ("perm_18", "get_permalink( 18 )"),
    ("perm_19", "get_permalink( 19 )"),
    ("perm_999", "get_permalink( 999 )"),
    ("page_link_12", "get_page_link( 12 )"),
    ("page_link_13_sample", "get_page_link( 13, false, true )"),
    ("_page_link_2", "_get_page_link( 2 )"),
    ("att_14", "get_attachment_link( 14 )"),
    ("att_17", "get_attachment_link( 17 )"),
    ("att_14_leave", "get_attachment_link( 14, true )"),
    ("year", "get_year_link( 2024 )"),
    ("month", "get_month_link( 2024, 3 )"),
    ("month_str", "get_month_link( '2024', '03' )"),
    ("day", "get_day_link( 2024, 3, 5 )"),
    ("feed", "get_feed_link()"),
    ("feed_rss2", "get_feed_link( 'rss2' )"),
    ("feed_atom", "get_feed_link( 'atom' )"),
    ("feed_c_rss2", "get_feed_link( 'comments_rss2' )"),
    ("feed_c_atom", "get_feed_link( 'comments_atom' )"),
    ("pcfeed_1", "get_post_comments_feed_link( 1 )"),
    ("pcfeed_12_atom", "get_post_comments_feed_link( 12, 'atom' )"),
    ("pcfeed_17", "get_post_comments_feed_link( 17 )"),
    ("pcfeed_14", "get_post_comments_feed_link( 14 )"),
    ("pcfeed_2", "get_post_comments_feed_link( 2 )"),
    ("pcfeed_html", "( function() { ob_start(); post_comments_feed_link( '', 1 ); return ob_get_clean(); } )()"),
    ("author_feed_1", "get_author_feed_link( 1 )"),
    ("author_feed_2_atom", "get_author_feed_link( 2, 'atom' )"),
    ("cat_feed_2", "get_category_feed_link( 2 )"),
    ("cat_feed_3_atom", "get_category_feed_link( 3, 'atom' )"),
    ("tag_feed_4", "get_tag_feed_link( 4 )"),
    ("term_feed_missing", "get_term_feed_link( 999 )"),
    ("term_2", "get_term_link( 2, 'category' )"),
    ("term_3", "get_term_link( 3, 'category' )"),
    ("term_4", "get_term_link( 4, 'post_tag' )"),
    ("term_slug", "get_term_link( 'local', 'category' )"),
    ("term_1", "get_term_link( 1 )"),
    ("cat_link_3", "get_category_link( 3 )"),
    ("tag_link_4", "get_tag_link( 4 )"),
    ("author_1", "get_author_posts_url( 1 )"),
    ("author_2", "get_author_posts_url( 2 )"),
    ("author_2_nice", "get_author_posts_url( 2, 'custom' )"),
    ("search", "get_search_link( 'foo bar' )"),
    ("search_slash", "get_search_link( 'a/b&c' )"),
    ("search_feed", "get_search_feed_link( 'x y' )"),
    ("search_feed_atom", "get_search_feed_link( 'x', 'atom' )"),
    ("search_cfeed", "get_search_comments_feed_link( 'x' )"),
    ("pta_post", "get_post_type_archive_link( 'post' )"),
    ("pta_page", "get_post_type_archive_link( 'page' )"),
    ("pta_none", "get_post_type_archive_link( 'nope' )"),
    ("pta_feed_post", "get_post_type_archive_feed_link( 'post' )"),
    ("pta_feed_post_atom", "get_post_type_archive_feed_link( 'post', 'atom' )"),
    ("preview_1", "get_preview_post_link( 1 )"),
    ("preview_16", "get_preview_post_link( 16, array( 'preview_id' => 16 ) )"),
    ("preview_12_custom", "get_preview_post_link( 12, array(), 'http://example.com/x?y=1' )"),
    ("uts", "user_trailingslashit( 'foo', 'single' )"),
    ("uts_slash", "user_trailingslashit( 'foo/', 'category' )"),
    ("edit_1", "get_edit_post_link( 1 )"),
    ("edit_1_raw", "get_edit_post_link( 1, 'raw' )"),
    ("edit_4_nav", "get_edit_post_link( 4 )"),
    ("edit_2", "get_edit_post_link( 2 )"),
    ("edit_link_html", "( function() { ob_start(); edit_post_link( null, '<p>', '</p>', 1 ); return ob_get_clean(); } )()"),
    ("edit_term_2", "get_edit_term_link( 2, 'category' )"),
    ("edit_term_4_obj", "get_edit_term_link( 4, 'post_tag', 'post' )"),
    ("edit_tag_link", "( function() { ob_start(); edit_tag_link( 'Edit', '[', ']', 4 ); return ob_get_clean(); } )()"),
    ("edit_term_link", "edit_term_link( '', '', '', 2, false )"),
    ("edit_comment_1", "get_edit_comment_link( 1 )"),
    ("edit_bookmark", "get_edit_bookmark_link( 1 )"),
    ("edit_bookmark_missing", "get_edit_bookmark_link( 77 )"),
    ("edit_bookmark_html", "( function() { ob_start(); edit_bookmark_link( '', '<b>', '</b>', 1 ); return ob_get_clean(); } )()"),
    ("edit_user_1", "get_edit_user_link( 1 )"),
    ("edit_user_2", "get_edit_user_link( 2 )"),
    ("edit_profile", "get_edit_profile_url( 1 )"),
    ("dashboard", "get_dashboard_url( 1, 'x.php' )"),
    ("self_admin", "self_admin_url( 'users.php' )"),
    ("user_admin", "user_admin_url( 'a.php' )"),
    ("delete_1", "preg_replace( '/_wpnonce=[0-9a-f]+/', '_wpnonce=N', (string) get_delete_post_link( 1 ) )"),
    ("delete_1_force", "preg_replace( '/_wpnonce=[0-9a-f]+/', '_wpnonce=N', (string) get_delete_post_link( 1, '', true ) )"),
    ("shortlink_1", "wp_get_shortlink( 1 )"),
    ("shortlink_2", "wp_get_shortlink( 2 )"),
    ("shortlink_4", "wp_get_shortlink( 4 )"),
    ("shortlink_14", "wp_get_shortlink( 14 )"),
    ("privacy_url", "get_privacy_policy_url()"),
    ("privacy_link", "get_the_privacy_policy_link( '<span>', '</span>' )"),
    ("canonical_1", "wp_get_canonical_url( 1 )"),
    ("canonical_16", "wp_get_canonical_url( 16 )"),
    ("avatar_url_email", "get_avatar_url( 'Jane@Example.com ' )"),
    ("avatar_url_2", "get_avatar_url( 2 )"),
    ("avatar_url_md5", "get_avatar_url( 'abc@md5.gravatar.com' )"),
    ("avatar_url_none", "get_avatar_url( 'nobody' )"),
    ("avatar_url_size", "get_avatar_url( 1, array( 'size' => 'x', 'default' => 'gravatar_default', 'rating' => 'PG', 'force_default' => 1 ) )"),
    ("avatar_url_initials_user", "get_avatar_url( 2, array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_email", "get_avatar_url( 'foo.bar-baz@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_single", "get_avatar_url( 'mono@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_mb", "get_avatar_url( 'josé.ñoño@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_mb2", "get_avatar_url( 'ölaf_über_straße@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_cjk", "get_avatar_url( '山田.太郎@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_initials_kana", "get_avatar_url( 'ab.カタカナ@x.com', array( 'default' => 'initials' ) )"),
    ("avatar_url_comment", "get_avatar_url( get_comment( 1 ) )"),
    ("avatar_url_post", "get_avatar_url( get_post( 10 ) )"),
    ("avatar_found", "get_avatar_data( 'nobody' )['found_avatar']"),
    ("avatar_1", "get_avatar( 1 )"),
    ("avatar_2", "get_avatar( 2, 64, 'identicon', 'Alt \"x\"' )"),
    ("avatar_none", "get_avatar( 'nobody', 32, '', '', array( 'class' => array( 'a', 'b' ), 'extra_attr' => 'data-x=\"1\"', 'loading' => 'eager', 'fetchpriority' => 'high' ) )"),
    ("avatar_force", "get_avatar( 'x@y.z', 48, '', '', array( 'force_display' => true, 'force_default' => true, 'height' => 20 ) )"),
    ("is_avatar_ct", "is_avatar_comment_type( 'pingback' )"),
    ("sitemap_index", "get_sitemap_url( 'index' )"),
    ("sitemap_tax_pf", "get_sitemap_url( 'taxonomies', 'post_format', 1 )"),
    ("sitemap_posts_att", "get_sitemap_url( 'posts', 'attachment' )"),
    ("sitemap_posts_page_3", "get_sitemap_url( 'posts', 'page', 3 )"),
    ("sitemap_users", "get_sitemap_url( 'users', '', -2 )"),
    ("sitemap_nope", "get_sitemap_url( 'nope' )"),
];

fn rust_case(ctx: &Ctx, key: &str) -> Value {
    let s = |v: String| Value::String(v);
    let o = |v: Option<String>| v.map(Value::String).unwrap_or(Value::Bool(false));
    let p = |id: u64| PostArg::Id(id);
    let user = |id: u64| AvatarSubject::Id(id);
    let email = |e: &str| AvatarSubject::Email(e.to_string());
    let strip_nonce = |v: Option<String>| {
        let re = regex::Regex::new("_wpnonce=[0-9a-f]+").unwrap();
        s(re.replace_all(&v.unwrap_or_default(), "_wpnonce=N").into_owned())
    };
    match key {
        "perm_1" => o(links::get_permalink(ctx, p(1), false)),
        "perm_2" => o(links::get_permalink(ctx, p(2), false)),
        "perm_3" => o(links::get_permalink(ctx, p(3), false)),
        "perm_10" => o(links::get_permalink(ctx, p(10), false)),
        "perm_10_leave" => o(links::get_permalink(ctx, p(10), true)),
        "perm_11" => o(links::get_permalink(ctx, p(11), false)),
        "perm_12" => o(links::get_permalink(ctx, p(12), false)),
        "perm_13" => o(links::get_permalink(ctx, p(13), false)),
        "perm_13_leave" => o(links::get_permalink(ctx, p(13), true)),
        "perm_14" => o(links::get_permalink(ctx, p(14), false)),
        "perm_14_leave" => o(links::get_permalink(ctx, p(14), true)),
        "perm_15" => o(links::get_permalink(ctx, p(15), false)),
        "perm_16" => o(links::get_permalink(ctx, p(16), false)),
        "perm_17" => o(links::get_permalink(ctx, p(17), false)),
        "perm_18" => o(links::get_permalink(ctx, p(18), false)),
        "perm_19" => o(links::get_permalink(ctx, p(19), false)),
        "perm_999" => o(links::get_permalink(ctx, p(999), false)),
        "page_link_12" => s(links::get_page_link(ctx, p(12), false, false)),
        "page_link_13_sample" => s(links::get_page_link(ctx, p(13), false, true)),
        "_page_link_2" => s(links::_get_page_link(ctx, p(2), false, false)),
        "att_14" => s(links::get_attachment_link(ctx, p(14), false)),
        "att_17" => s(links::get_attachment_link(ctx, p(17), false)),
        "att_14_leave" => s(links::get_attachment_link(ctx, p(14), true)),
        "year" => s(links::get_year_link(ctx, 2024)),
        "month" | "month_str" => s(links::get_month_link(ctx, 2024, 3)),
        "day" => s(links::get_day_link(ctx, 2024, 3, 5)),
        "feed" => s(links::get_feed_link(ctx, "")),
        "feed_rss2" => s(links::get_feed_link(ctx, "rss2")),
        "feed_atom" => s(links::get_feed_link(ctx, "atom")),
        "feed_c_rss2" => s(links::get_feed_link(ctx, "comments_rss2")),
        "feed_c_atom" => s(links::get_feed_link(ctx, "comments_atom")),
        "pcfeed_1" => s(links::get_post_comments_feed_link(ctx, 1, "")),
        "pcfeed_12_atom" => s(links::get_post_comments_feed_link(ctx, 12, "atom")),
        "pcfeed_17" => s(links::get_post_comments_feed_link(ctx, 17, "")),
        "pcfeed_14" => s(links::get_post_comments_feed_link(ctx, 14, "")),
        "pcfeed_2" => s(links::get_post_comments_feed_link(ctx, 2, "")),
        "pcfeed_html" => s(links::post_comments_feed_link(ctx, "", 1, "")),
        "author_feed_1" => s(links::get_author_feed_link(ctx, 1, "")),
        "author_feed_2_atom" => s(links::get_author_feed_link(ctx, 2, "atom")),
        "cat_feed_2" => o(links::get_category_feed_link(ctx, 2, "")),
        "cat_feed_3_atom" => o(links::get_category_feed_link(ctx, 3, "atom")),
        "tag_feed_4" => o(links::get_tag_feed_link(ctx, 4, "")),
        "term_feed_missing" => o(links::get_term_feed_link(ctx, TermArg::Id(999), "", "")),
        "term_2" => o(links::get_term_link(ctx, TermArg::Id(2), "category")),
        "term_3" => o(links::get_term_link(ctx, TermArg::Id(3), "category")),
        "term_4" => o(links::get_term_link(ctx, TermArg::Id(4), "post_tag")),
        "term_slug" => o(links::get_term_link(ctx, TermArg::Slug("local"), "category")),
        "term_1" => o(links::get_term_link(ctx, TermArg::Id(1), "")),
        "cat_link_3" => s(links::get_category_link(ctx, 3)),
        "tag_link_4" => s(links::get_tag_link(ctx, 4)),
        "author_1" => s(links::get_author_posts_url(ctx, 1, "")),
        "author_2" => s(links::get_author_posts_url(ctx, 2, "")),
        "author_2_nice" => s(links::get_author_posts_url(ctx, 2, "custom")),
        "search" => s(links::get_search_link(ctx, "foo bar")),
        "search_slash" => s(links::get_search_link(ctx, "a/b&c")),
        "search_feed" => s(links::get_search_feed_link(ctx, "x y", "")),
        "search_feed_atom" => s(links::get_search_feed_link(ctx, "x", "atom")),
        "search_cfeed" => s(links::get_search_comments_feed_link(ctx, "x", "")),
        "pta_post" => o(links::get_post_type_archive_link(ctx, "post")),
        "pta_page" => o(links::get_post_type_archive_link(ctx, "page")),
        "pta_none" => o(links::get_post_type_archive_link(ctx, "nope")),
        "pta_feed_post" => o(links::get_post_type_archive_feed_link(ctx, "post", "")),
        "pta_feed_post_atom" => o(links::get_post_type_archive_feed_link(ctx, "post", "atom")),
        "preview_1" => o(links::get_preview_post_link(ctx, p(1), &[], "")),
        "preview_16" => o(links::get_preview_post_link(ctx, p(16), &[("preview_id", "16")], "")),
        "preview_12_custom" => o(links::get_preview_post_link(ctx, p(12), &[], "http://example.com/x?y=1")),
        "uts" => s(links::user_trailingslashit(ctx, "foo", "single")),
        "uts_slash" => s(links::user_trailingslashit(ctx, "foo/", "category")),
        "edit_1" => o(links::get_edit_post_link(ctx, p(1), "display")),
        "edit_1_raw" => o(links::get_edit_post_link(ctx, p(1), "raw")),
        "edit_4_nav" => o(links::get_edit_post_link(ctx, p(4), "display")),
        "edit_2" => o(links::get_edit_post_link(ctx, p(2), "display")),
        "edit_link_html" => s(links::edit_post_link(ctx, None, "<p>", "</p>", p(1), "post-edit-link")),
        "edit_term_2" => o(links::get_edit_term_link(ctx, 2, "category", "")),
        "edit_term_4_obj" => o(links::get_edit_term_link(ctx, 4, "post_tag", "post")),
        "edit_tag_link" => s(links::edit_tag_link(ctx, "Edit", "[", "]", Some(4))),
        "edit_term_link" => o(links::edit_term_link(ctx, "", "", "", Some(2))),
        "edit_comment_1" => o(links::get_edit_comment_link(ctx, 1, "display")),
        "edit_bookmark" => o(links::get_edit_bookmark_link(ctx, 1)),
        "edit_bookmark_missing" => o(links::get_edit_bookmark_link(ctx, 77)),
        "edit_bookmark_html" => s(links::edit_bookmark_link(ctx, "", "<b>", "</b>", 1)),
        "edit_user_1" => s(links::get_edit_user_link(ctx, 1)),
        "edit_user_2" => s(links::get_edit_user_link(ctx, 2)),
        "edit_profile" => s(links::get_edit_profile_url(ctx, 1, "admin")),
        "dashboard" => s(links::get_dashboard_url(ctx, 1, "x.php", "admin")),
        "self_admin" => s(links::self_admin_url(ctx, "users.php", "admin")),
        "user_admin" => s(links::user_admin_url(ctx, "a.php", "admin")),
        "delete_1" => strip_nonce(links::get_delete_post_link(ctx, p(1), false)),
        "delete_1_force" => strip_nonce(links::get_delete_post_link(ctx, p(1), true)),
        "shortlink_1" => s(links::wp_get_shortlink(ctx, 1, "post", true)),
        "shortlink_2" => s(links::wp_get_shortlink(ctx, 2, "post", true)),
        "shortlink_4" => s(links::wp_get_shortlink(ctx, 4, "post", true)),
        "shortlink_14" => s(links::wp_get_shortlink(ctx, 14, "post", true)),
        "privacy_url" => s(links::get_privacy_policy_url(ctx)),
        "privacy_link" => s(links::get_the_privacy_policy_link(ctx, "<span>", "</span>")),
        "canonical_1" => o(links::wp_get_canonical_url(ctx, p(1))),
        "canonical_16" => o(links::wp_get_canonical_url(ctx, p(16))),
        "avatar_url_email" => o(get_avatar_url(ctx, &email("Jane@Example.com "), &Value::Null)),
        "avatar_url_2" => o(get_avatar_url(ctx, &user(2), &Value::Null)),
        "avatar_url_md5" => o(get_avatar_url(ctx, &email("abc@md5.gravatar.com"), &Value::Null)),
        "avatar_url_none" => o(get_avatar_url(ctx, &email("nobody"), &Value::Null)),
        "avatar_url_size" => o(get_avatar_url(
            ctx,
            &user(1),
            &json!({"size": "x", "default": "gravatar_default", "rating": "PG", "force_default": 1}),
        )),
        "avatar_url_initials_user" => o(get_avatar_url(ctx, &user(2), &json!({"default": "initials"}))),
        "avatar_url_initials_email" => o(get_avatar_url(ctx, &email("foo.bar-baz@x.com"), &json!({"default": "initials"}))),
        "avatar_url_initials_mb" => o(get_avatar_url(ctx, &email("josé.ñoño@x.com"), &json!({"default": "initials"}))),
        "avatar_url_initials_mb2" => o(get_avatar_url(ctx, &email("ölaf_über_straße@x.com"), &json!({"default": "initials"}))),
        "avatar_url_initials_cjk" => o(get_avatar_url(ctx, &email("山田.太郎@x.com"), &json!({"default": "initials"}))),
        "avatar_url_initials_kana" => o(get_avatar_url(ctx, &email("ab.カタカナ@x.com"), &json!({"default": "initials"}))),
        "avatar_url_initials_single" => o(get_avatar_url(ctx, &email("mono@x.com"), &json!({"default": "initials"}))),
        "avatar_url_comment" => {
            let c = rf_models::comments::get_comment(ctx, 1).unwrap().unwrap();
            o(get_avatar_url(ctx, &AvatarSubject::Comment(c), &Value::Null))
        }
        "avatar_url_post" => {
            let p = rf_models::posts::get_post(ctx, 10).unwrap().unwrap();
            o(get_avatar_url(ctx, &AvatarSubject::Post(p), &Value::Null))
        }
        "avatar_found" => get_avatar_data(ctx, &email("nobody"), &Value::Null)["found_avatar"].clone(),
        "avatar_1" => o(get_avatar(ctx, &user(1), 96, "", "", &Value::Null)),
        "avatar_2" => o(get_avatar(ctx, &user(2), 64, "identicon", "Alt \"x\"", &Value::Null)),
        "avatar_none" => o(get_avatar(
            ctx,
            &email("nobody"),
            32,
            "",
            "",
            &json!({"class": ["a", "b"], "extra_attr": "data-x=\"1\"", "loading": "eager", "fetchpriority": "high"}),
        )),
        "avatar_force" => o(get_avatar(
            ctx,
            &email("x@y.z"),
            48,
            "",
            "",
            &json!({"force_display": true, "force_default": true, "height": 20}),
        )),
        "is_avatar_ct" => json!(rf_rewrite::avatar::is_avatar_comment_type(ctx, "pingback")),
        "sitemap_index" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "index", "", 1)),
        "sitemap_tax_pf" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "taxonomies", "post_format", 1)),
        "sitemap_posts_att" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "posts", "attachment", 1)),
        "sitemap_posts_page_3" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "posts", "page", 3)),
        "sitemap_users" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "users", "", -2)),
        "sitemap_nope" => o(rf_rewrite::canonical::get_sitemap_url(ctx, "nope", "", 1)),
        other => panic!("no Rust case for {other}"),
    }
}

const URLS_TO_POSTID: &[&str] = &[
    "http://127.0.0.1:8081/hello-world/",
    "http://127.0.0.1:8081/hello-world/2/",
    "http://127.0.0.1:8081/second-post/",
    "http://127.0.0.1:8081/second-post/photo/",
    "http://127.0.0.1:8081/second-post/attachment/photo/",
    "http://127.0.0.1:8081/sample-page/",
    "http://127.0.0.1:8081/parent/child/",
    "http://127.0.0.1:8081/parent/",
    "http://127.0.0.1:8081/2024/03/05/second-post/",
    "http://127.0.0.1:8081/uncategorized/hello-world/",
    "http://127.0.0.1:8081/news/local/second-post/",
    "http://127.0.0.1:8081/archives/10",
    "http://127.0.0.1:8081/index.php/hello-world/",
    "http://127.0.0.1:8081/123/",
    "http://127.0.0.1:8081/secret/",
    "http://127.0.0.1:8081/drafty/",
    "http://127.0.0.1:8081/loose/",
    "http://127.0.0.1:8081/category/news/",
    "http://127.0.0.1:8081/?p=10",
    "http://127.0.0.1:8081/?page_id=12",
    "http://127.0.0.1:8081/?attachment_id=14",
    "http://127.0.0.1:8081/hello-world/#comments",
    "http://127.0.0.1:8081/hello-world/?x=1",
    "http://www.127.0.0.1:8081/hello-world/",
    "https://127.0.0.1:8081/hello-world/",
    "http://127.0.0.1:8081/",
    "http://example.com/hello-world/",
    "/hello-world/",
    "http://127.0.0.1:8081/nonexistent/",
    "http://127.0.0.1:8081/blog/",
];

fn run(db: &str, structure: &str, user: u64, extra: &[String]) {
    if !available() {
        return;
    }
    let mut sql = content_sql();
    sql.push(set_option("permalink_structure", structure));
    sql.push(set_option("rewrite_rules", ""));
    sql.push(set_option("wp_page_for_privacy_policy", "13"));
    sql.extend(extra.iter().cloned());
    let app = app(db, &sql);
    let mut code = String::from("$o = array();\n");
    for (k, e) in CASES {
        code.push_str(&format!("$o['{k}'] = {e};\n"));
    }
    code.push_str(&format!(
        "foreach ( json_decode( '{}', true ) as $u ) {{ $o['url_to_postid ' . $u] = url_to_postid( $u ); }}\n",
        serde_json::to_string(URLS_TO_POSTID).unwrap()
    ));
    code.push_str("echo \"\\n\", json_encode( $o );");
    let expected = php_json_as(db, user, &code);
    let ctx = ctx(&app, "/");
    if user > 0 {
        ctx.set_current_user_id(user);
    }
    let mut failures = Vec::new();
    let mut n = 0;
    for (k, v) in expected.as_object().unwrap() {
        n += 1;
        let got = if let Some(u) = k.strip_prefix("url_to_postid ") {
            json!(rf_rewrite::api::url_to_postid(&ctx, u).unwrap())
        } else {
            rust_case(&ctx, k)
        };
        let same = v == &got || (v.is_null() && got == json!(false)) || (v == &json!("") && got == json!(false));
        if !same {
            failures.push(format!("{structure} user={user} [{k}]\n  php:  {v}\n  rust: {got}"));
        }
    }
    eprintln!("{structure} user={user}: {n} values compared, {} mismatches", failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn links_plain() {
    run("rf_test_rewrite_links_plain", "", 0, &[]);
}

#[test]
fn links_plain_admin() {
    run("rf_test_rewrite_links_plain_admin", "", 1, &[]);
}

#[test]
fn links_postname() {
    run("rf_test_rewrite_links_postname", "/%postname%/", 0, &[]);
}

#[test]
fn links_postname_admin() {
    run("rf_test_rewrite_links_postname_admin", "/%postname%/", 1, &[]);
}

#[test]
fn links_date() {
    run("rf_test_rewrite_links_date", "/%year%/%monthnum%/%day%/%postname%/", 0, &[]);
}

#[test]
fn links_index() {
    run("rf_test_rewrite_links_index", "/index.php/%postname%/", 1, &[]);
}

#[test]
fn links_category_front() {
    run(
        "rf_test_rewrite_links_catfront",
        "/%category%/%postname%/",
        1,
        &[
            set_option("category_base", "topics"),
            set_option("tag_base", "labels"),
            set_option("show_on_front", "page"),
            set_option("page_on_front", "12"),
            set_option("page_for_posts", "19"),
            set_option("avatar_default", "initials"),
        ],
    );
}

#[test]
fn links_archives_noslash() {
    run(
        "rf_test_rewrite_links_archives",
        "/archives/%post_id%",
        0,
        &[set_option("show_avatars", "0"), set_option("avatar_rating", "X")],
    );
}
