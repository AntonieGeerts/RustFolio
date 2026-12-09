//! Comment blocks vs the reference PHP WordPress: threaded comments, pagination, moderation
//! (unapproved comments of the current user), logged-in vs logged-out comment forms.

mod common;
use common::*;

/// Seed: on "Hello world!" (post 1, comment 1 exists) add a thread and a pending comment
/// by the admin, with fixed dates.
const SEED: &str = r#"
$mk = function ( $parent, $author, $content, $date, $approved = 1, $user = 0, $email = 'x@example.org' ) {
	return wp_insert_comment( array(
		'comment_post_ID' => 1, 'comment_parent' => $parent, 'comment_author' => $author,
		'comment_author_email' => $email, 'comment_author_url' => 'https://example.org/' . sanitize_title( $author ),
		'comment_content' => $content, 'comment_date' => $date, 'comment_date_gmt' => $date,
		'comment_approved' => $approved, 'user_id' => $user,
	) );
};
$a = $mk( 1, 'Alice', "First reply\n\nWith <em>two</em> paragraphs & an ampersand.", '2024-01-02 10:00:00' );
$b = $mk( $a, 'Bob', 'Nested reply', '2024-01-03 11:30:00' );
$mk( $b, 'Carol', 'Deeper', '2024-01-04 12:00:00' );
$mk( 0, 'Dave', 'Top level two', '2024-01-05 08:15:00' );
$mk( 0, 'admin', 'Pending by admin', '2024-01-06 09:00:00', 0, 1, 'admin@example.org' );
$mk( 0, 'Eve', 'Pending by Eve', '2024-01-07 09:00:00', 0 );
$mk( 0, 'Spammer', 'Spam', '2024-01-07 10:00:00', 'spam' );
wp_update_comment_count_now( 1 );
"#;

fn comments_markup(extra_attrs: &str) -> String {
    format!(
        r#"<!-- wp:comments {extra_attrs} -->
<div class="wp-block-comments"><!-- wp:comments-title {{"level":3}} /-->

<!-- wp:comment-template -->
<!-- wp:columns -->
<div class="wp-block-columns"><!-- wp:column {{"width":"40px"}} -->
<div class="wp-block-column" style="flex-basis:40px"><!-- wp:avatar {{"size":40,"style":{{"border":{{"radius":"20px"}}}}}} /--></div>
<!-- /wp:column -->

<!-- wp:column -->
<div class="wp-block-column"><!-- wp:comment-author-name {{"isLink":true,"fontSize":"small"}} /-->
<!-- wp:comment-date {{"format":"F j, Y \\a\\t g:i a"}} /-->
<!-- wp:comment-content /-->
<!-- wp:comment-reply-link /-->
<!-- wp:comment-edit-link /--></div>
<!-- /wp:column --></div>
<!-- /wp:columns -->
<!-- /wp:comment-template -->

<!-- wp:comments-pagination -->
<!-- wp:comments-pagination-previous /-->
<!-- wp:comments-pagination-numbers /-->
<!-- wp:comments-pagination-next /-->
<!-- /wp:comments-pagination -->

<!-- wp:post-comments-form /--></div>
<!-- /wp:comments -->"#
    )
}

fn small_cases() -> Vec<String> {
    [
        r#"<!-- wp:comments-title /-->"#,
        r#"<!-- wp:comments-title {"showPostTitle":false,"showCommentsCount":false,"textAlign":"center"} /-->"#,
        r#"<!-- wp:comments-title {"showCommentsCount":false} /-->"#,
        r#"<!-- wp:post-comments-count {"textAlign":"right"} /-->"#,
        r#"<!-- wp:post-comments-link /-->"#,
        r#"<!-- wp:latest-comments /-->"#,
        r#"<!-- wp:latest-comments {"commentsToShow":3,"displayAvatar":false,"displayDate":false,"displayExcerpt":false} /-->"#,
        r#"<!-- wp:latest-comments {"displayExcerpt":true,"className":"is-style-x","align":"wide"} /-->"#,
        r#"<!-- wp:avatar /-->"#,
        r#"<!-- wp:avatar {"size":64,"isLink":true,"linkTarget":"_blank"} /-->"#,
        r#"<!-- wp:post-comments-form {"textAlign":"center"} /-->"#,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[test]
fn comments_block_logged_out_and_in() {
    let db = "rf_test_blc_comments";
    let Some(app) = app(db, SEED) else { return };
    let mut cases = vec![
        comments_markup(""),
        comments_markup(r#"{"tagName":"section"}"#),
    ];
    cases.extend(small_cases());
    for user in [0u64, 1] {
        check(
            &format!("comments user={user}"),
            &app,
            db,
            "/?p=1",
            user,
            &cases,
        );
    }
}

#[test]
fn comments_block_pagination() {
    let db = "rf_test_blc_cpage";
    let seed = format!(
        "{SEED}\nupdate_option( 'page_comments', 1 ); update_option( 'comments_per_page', 1 );"
    );
    let Some(app) = app(db, &seed) else { return };
    let cases = vec![comments_markup("")];
    for uri in ["/?p=1", "/?p=1&cpage=1", "/?p=1&cpage=2", "/?p=1&cpage=3"] {
        check(&format!("comments {uri}"), &app, db, uri, 0, &cases);
    }
    php_eval(
        db,
        "update_option( 'default_comments_page', 'oldest' ); update_option( 'comment_order', 'desc' ); update_option( 'thread_comments', 0 );",
    );
    for uri in ["/?p=1", "/?p=1&cpage=2"] {
        check(
            &format!("comments oldest/desc/unthreaded {uri}"),
            &app,
            db,
            uri,
            1,
            &cases,
        );
    }
}

#[test]
fn comments_closed_and_registration() {
    let db = "rf_test_blc_cclosed";
    let seed = format!(
        "{SEED}\nupdate_option( 'comment_registration', 1 ); update_option( 'show_avatars', 0 );"
    );
    let Some(app) = app(db, &seed) else { return };
    let mut cases = vec![comments_markup("")];
    cases.extend(small_cases());
    check(
        "registration required, logged out",
        &app,
        db,
        "/?p=1",
        0,
        &cases,
    );
    check(
        "registration required, logged in",
        &app,
        db,
        "/?p=1",
        1,
        &cases,
    );
    php_eval(
        db,
        "wp_update_post( array( 'ID' => 1, 'comment_status' => 'closed' ) );",
    );
    check("comments closed", &app, db, "/?p=1", 0, &cases);
    // A page without comments and closed comments.
    check(
        "closed page without comments",
        &app,
        db,
        "/?page_id=2",
        0,
        &cases,
    );
}

#[test]
fn comments_moderation_hash_and_replytocom() {
    let db = "rf_test_blc_cmod";
    // Eve's pending comment (7) is shown to her through the moderation hash link for 10
    // minutes after it was posted: re-date it to now.
    let seed = format!(
        "{SEED}\n$d = gmdate( 'Y-m-d H:i:s', time() - 60 ); wp_update_comment( array( 'comment_ID' => 7, 'comment_date' => $d, 'comment_date_gmt' => $d ) );"
    );
    let Some(app) = app(db, &seed) else { return };
    let cases = vec![
        comments_markup(""),
        r#"<!-- wp:post-comments-form /-->"#.to_string(),
    ];
    let hash = php_eval(db, "echo wp_hash( get_comment( 7 )->comment_date_gmt );");
    let uri = format!("/?p=1&unapproved=7&moderation-hash={}", hash.trim());
    check("moderation hash", &app, db, &uri, 0, &cases);
    check(
        "bad moderation hash",
        &app,
        db,
        "/?p=1&unapproved=7&moderation-hash=nope",
        0,
        &cases,
    );
    check("replytocom", &app, db, "/?p=1&replytocom=2", 0, &cases);
    check(
        "replytocom logged in",
        &app,
        db,
        "/?p=1&replytocom=3",
        1,
        &cases,
    );
    // Unapproved / spam / non-numeric / foreign reply targets are ignored.
    for uri in [
        "/?p=1&replytocom=7",
        "/?p=1&replytocom=8",
        "/?p=1&replytocom=abc",
        "/?p=1&replytocom=-1",
        "/?p=1&replytocom[]=2",
    ] {
        check(&format!("replytocom {uri}"), &app, db, uri, 0, &cases);
    }
}

/// The comments block with non-default attributes on every inner block (links, targets,
/// alignment, link colours, arrows, custom labels, human-diff dates).
fn comments_markup_rich() -> String {
    r##"<!-- wp:comments {"className":"rich","style":{"elements":{"link":{"color":{"text":"#ff0000"}}}}} -->
<div class="wp-block-comments rich has-link-color"><!-- wp:comments-title {"showPostTitle":false,"level":4,"textAlign":"right"} /-->

<!-- wp:comment-template {"className":"tpl"} -->
<!-- wp:avatar {"size":32,"isLink":true,"linkTarget":"_blank","borderColor":"accent-1","style":{"border":{"width":"2px"}}} /-->
<!-- wp:comment-author-name {"isLink":true,"linkTarget":"_blank","textAlign":"center","style":{"elements":{"link":{"color":{"text":"#00ff00"}}}}} /-->
<!-- wp:comment-author-name {"isLink":false} /-->
<!-- wp:comment-date {"isLink":true} /-->
<!-- wp:comment-date {"format":"human-diff","style":{"elements":{"link":{"color":{"text":"#0000ff"}}}}} /-->
<!-- wp:comment-content {"textAlign":"left"} /-->
<!-- wp:comment-reply-link {"textAlign":"right","style":{"elements":{"link":{"color":{"text":"#111111"}}}}} /-->
<!-- wp:comment-edit-link {"linkTarget":"_blank","textAlign":"center"} /-->
<!-- /wp:comment-template -->

<!-- wp:comments-pagination {"paginationArrow":"arrow","style":{"elements":{"link":{"color":{"text":"#222222"}}}}} -->
<!-- wp:comments-pagination-previous {"label":"Back <b>"} /-->
<!-- wp:comments-pagination-numbers /-->
<!-- wp:comments-pagination-next {"label":"Forward"} /-->
<!-- /wp:comments-pagination -->

<!-- wp:comments-pagination {"paginationArrow":"chevron"} -->
<!-- wp:comments-pagination-previous /-->
<!-- wp:comments-pagination-next /-->
<!-- /wp:comments-pagination -->

<!-- wp:post-comments-form {"textAlign":"right","style":{"elements":{"link":{"color":{"text":"#333333"}}}}} /--></div>
<!-- /wp:comments -->"##
        .to_string()
}

#[test]
fn comments_pretty_permalinks_paged() {
    let db = "rf_test_blc_cpretty";
    let seed = format!(
        "{SEED}\nupdate_option( 'permalink_structure', '/%postname%/' ); flush_rewrite_rules(); update_option( 'page_comments', 1 ); update_option( 'comments_per_page', 1 );"
    );
    let Some(app) = app(db, &seed) else { return };
    let mut cases = vec![comments_markup(""), comments_markup_rich()];
    cases.extend(small_cases());
    for uri in [
        "/hello-world/",
        "/hello-world/comment-page-1/",
        "/hello-world/comment-page-2/",
        "/hello-world/?replytocom=4",
    ] {
        for user in [0u64, 1] {
            check(
                &format!("pretty {uri} user={user}"),
                &app,
                db,
                uri,
                user,
                &cases,
            );
        }
    }
    php_eval(
        db,
        "update_option( 'default_comments_page', 'oldest' ); update_option( 'thread_comments_depth', 2 );",
    );
    for uri in ["/hello-world/", "/hello-world/comment-page-2/"] {
        check(
            &format!("pretty oldest depth=2 {uri}"),
            &app,
            db,
            uri,
            0,
            &cases,
        );
    }
}

#[test]
fn comments_rich_attributes_plain() {
    let db = "rf_test_blc_crich";
    let Some(app) = app(db, SEED) else { return };
    let cases = vec![comments_markup_rich()];
    for user in [0u64, 1] {
        check(
            &format!("rich user={user}"),
            &app,
            db,
            "/?p=1",
            user,
            &cases,
        );
    }
    // A registered user's comment without a URL (latest comments link the author archive),
    // a custom date format and an empty comment.
    php_eval(
        db,
        "wp_insert_comment( array( 'comment_post_ID' => 1, 'comment_author' => 'admin', 'comment_author_email' => 'admin@example.org', 'comment_author_url' => '', 'comment_content' => 'By a user', 'comment_date' => '2024-01-08 07:05:00', 'comment_date_gmt' => '2024-01-08 07:05:00', 'comment_approved' => 1, 'user_id' => 1 ) );
        wp_insert_comment( array( 'comment_post_ID' => 1, 'comment_author' => '', 'comment_author_email' => '', 'comment_content' => '0', 'comment_date' => '2024-01-09 07:05:00', 'comment_date_gmt' => '2024-01-09 07:05:00', 'comment_approved' => 1 ) );
        wp_update_comment_count_now( 1 ); update_option( 'date_format', 'd/m/Y \\a\\t H:i' );",
    );
    let mut more = cases.clone();
    more.extend(small_cases());
    for user in [0u64, 1] {
        check(
            &format!("rich + user comment user={user}"),
            &app,
            db,
            "/?p=1",
            user,
            &more,
        );
    }
    php_eval(
        db,
        "update_option( 'page_comments', 1 ); update_option( 'comments_per_page', 1 ); update_option( 'thread_comments', 0 );",
    );
    for uri in ["/?p=1", "/?p=1&cpage=2", "/?p=1&cpage=9"] {
        check(
            &format!("rich paged unthreaded {uri}"),
            &app,
            db,
            uri,
            0,
            &cases,
        );
    }
}

#[test]
fn comments_commenter_cookies() {
    let db = "rf_test_blc_ccookie";
    let seed = format!("{SEED}\nupdate_option( 'require_name_email', 0 );");
    let Some(app) = app(db, &seed) else { return };
    let hash = php_eval(db, "echo COOKIEHASH;");
    let hash = hash.trim();
    let (author, email, url) = (
        format!("comment_author_{hash}"),
        format!("comment_author_email_{hash}"),
        format!("comment_author_url_{hash}"),
    );
    let cookies: Vec<(&str, &str)> = vec![
        (&author, "Eve"),
        (&email, "x@example.org"),
        (&url, "https://example.org/eve"),
    ];
    let mut cases = vec![comments_markup(""), comments_markup_rich()];
    cases.extend(small_cases());
    // Eve sees her pending comment (by email) with links kept; the form is pre-filled and
    // the cookies-consent box checked.
    check_with("commenter cookies", &app, db, "/?p=1", 0, &cookies, &cases);
    // Only the name cookie: pending links shown, but no unapproved comment matched.
    check_with(
        "commenter name only",
        &app,
        db,
        "/?p=1",
        0,
        &cookies[..1],
        &cases,
    );
    php_eval(
        db,
        "update_option( 'show_comments_cookies_opt_in', 0 ); update_option( 'comment_registration', 0 );",
    );
    check_with(
        "commenter cookies, no opt-in",
        &app,
        db,
        "/?p=1",
        0,
        &cookies,
        &cases,
    );
}

#[test]
fn comments_password_protected_post() {
    let db = "rf_test_blc_cpass";
    let seed = format!(
        "{SEED}\nwp_insert_post( array( 'import_id' => 50, 'post_title' => 'Locked', 'post_status' => 'publish', 'post_password' => 'secret', 'post_content' => 'x', 'comment_status' => 'open' ) );
wp_insert_comment( array( 'comment_post_ID' => 50, 'comment_author' => 'Zed', 'comment_author_email' => 'z@example.org', 'comment_content' => 'Locked comment', 'comment_date' => '2024-02-01 10:00:00', 'comment_date_gmt' => '2024-02-01 10:00:00', 'comment_approved' => 1 ) );
wp_update_comment_count_now( 50 );"
    );
    let Some(app) = app(db, &seed) else { return };
    let mut cases = vec![comments_markup(""), comments_markup_rich()];
    cases.extend(small_cases());
    cases.push(
        r#"<!-- wp:latest-comments {"displayContent":"full","commentsToShow":10} /-->"#.into(),
    );
    check(
        "password protected, no cookie",
        &app,
        db,
        "/?p=50",
        0,
        &cases,
    );
    check(
        "latest comments full on another post",
        &app,
        db,
        "/?p=1",
        0,
        &cases[cases.len() - 1..],
    );
    let hash = php_eval(db, "echo COOKIEHASH;");
    let pass = php_eval(
        db,
        "require_once ABSPATH . WPINC . '/class-phpass.php'; $h = new PasswordHash( 8, true ); echo $h->HashPassword( 'secret' );",
    );
    let name = format!("wp-postpass_{}", hash.trim());
    let cookies = [(name.as_str(), pass.trim())];
    check_with(
        "password protected, right cookie",
        &app,
        db,
        "/?p=50",
        0,
        &cookies,
        &cases,
    );
    check_with(
        "password protected, wrong cookie",
        &app,
        db,
        "/?p=50",
        0,
        &[(name.as_str(), "$P$Bnope")],
        &cases,
    );
}

#[test]
fn comments_other_theme() {
    let db = "rf_test_blc_ctheme";
    let seed = format!("{SEED}\nswitch_theme( 'twentytwentyfour' );");
    let Some(app) = app(db, &seed) else { return };
    let mut cases = vec![comments_markup(""), comments_markup_rich()];
    cases.extend(small_cases());
    for user in [0u64, 1] {
        check(
            &format!("twentytwentyfour user={user}"),
            &app,
            db,
            "/?p=1",
            user,
            &cases,
        );
    }
}

/// Legacy rendering (`core/post-comments`, `core/comments` with `legacy`): the body is
/// `comments_template()` (rf-frontend, through `ContentBlockSlots::comments_template`), so
/// only the wrapper element is compared here.
#[test]
fn comments_legacy_wrapper() {
    let db = "rf_test_blc_clegacy";
    let Some(app) = app(db, SEED) else { return };
    let cases: Vec<String> = [
        r#"<!-- wp:post-comments /-->"#,
        r#"<!-- wp:post-comments {"textAlign":"center","className":"x"} /-->"#,
        r#"<!-- wp:comments {"legacy":true,"textAlign":"left"} /-->"#,
        r#"<!-- wp:comments {"legacy":false} --><div class="wp-block-comments">static</div><!-- /wp:comments -->"#,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let php = php_render(db, "/?p=1", 0, "", &cases);
    let rust = rust_render(&app, "/?p=1", 0, |_| {}, &cases);
    let open_tag = |s: &str| {
        s.split_once('>')
            .map(|(a, _)| a.to_string())
            .unwrap_or_default()
    };
    for (i, (r, p)) in rust.cases.iter().zip(&php.cases).enumerate() {
        assert_eq!(open_tag(r), open_tag(p), "legacy case #{i}");
        assert!(
            r.ends_with("</div>") && p.ends_with("</div>"),
            "legacy case #{i}: {r}"
        );
    }
    // Closed comments and no comments: nothing at all.
    php_eval(
        db,
        "wp_update_post( array( 'ID' => 2, 'comment_status' => 'closed' ) );",
    );
    check("legacy closed page", &app, db, "/?page_id=2", 0, &cases);
}
