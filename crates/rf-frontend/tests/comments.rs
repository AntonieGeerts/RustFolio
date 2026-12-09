//! comment-template.php against PHP: `comments_template()` (theme-compat/comments.php,
//! `wp_list_comments()`, `Walker_Comment`, comment pagination), `comment_form()` and the
//! template tags, printed instead of the page through `?rf_test_comments=MODE` (a
//! `template_redirect`@1000 hook installed on both sides by the test harness).

mod common;
use common::*;

fn check(site: &Site, urls: &[&str], cookies: &indexmap::IndexMap<String, String>) {
    for url in urls {
        let r = Req::get(url).with_cookies(cookies);
        let rs = site.rust(&r);
        let ph = site.php(&r);
        assert!(
            ph.body.starts_with("<!--rf-test-comments-->"),
            "{url}: PHP did not run the test hook: {}",
            &ph.body[..ph.body.len().min(300)]
        );
        assert_eq!(rs.status, ph.status, "{url}: status");
        assert_same(url, &normalize(&rs.body), &normalize(&ph.body));
    }
}

#[test]
fn comments_template_and_form_match_php() {
    let Some(site) = site("rf_test_frontend_comments", TT5_PRETTY) else {
        return;
    };
    let anon = indexmap::IndexMap::new();
    check(
        &site,
        &[
            // 26 threaded comments, a pingback and a trackback, 5 per page, newest first page.
            "/busy-discussion/?rf_test_comments=template",
            "/busy-discussion/comment-page-1/?rf_test_comments=template",
            "/busy-discussion/comment-page-2/?rf_test_comments=template",
            "/busy-discussion/?rf_test_comments=xhtml",
            "/busy-discussion/comment-page-3/?rf_test_comments=xhtml",
            "/busy-discussion/?rf_test_comments=tags",
            "/busy-discussion/?replytocom=3&rf_test_comments=tags",
            "/busy-discussion/?replytocom=3&rf_test_comments=template",
            // One comment; no comments (open); comments closed; password protected.
            "/hello-world/?rf_test_comments=template",
            "/hello-world/?rf_test_comments=tags",
            "/filler-post-02/?rf_test_comments=template",
            "/filler-post-02/?rf_test_comments=tags",
            "/comments-closed/?rf_test_comments=template",
            "/protected-post/?rf_test_comments=template",
            "/long-read/?rf_test_comments=xhtml",
            "/about/?rf_test_comments=template",
        ],
        &anon,
    );
    // Logged in (administrator): pending comments with edit links, the logged-in form and
    // the unfiltered-HTML nonce.
    let admin = site.login_cookies(1);
    check(
        &site,
        &[
            "/busy-discussion/?rf_test_comments=template",
            "/busy-discussion/comment-page-2/?rf_test_comments=xhtml",
            "/long-read/?rf_test_comments=template",
            "/hello-world/?rf_test_comments=tags",
        ],
        &admin,
    );
}
